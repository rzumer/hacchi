//! The commands that read and write tracks, in their execution phase.

use super::{delay, msr, st0, st1, st2, Command, DriveSet, Phase, Upd765a};
use crate::disk::{crc, mark, Density, TrackByte, BYTE_CELLS};

/// The longest a data address mark can come after an ID field, in bytes: Gap 2 and the sync bytes, with a margin for
/// the jitter of a write splice. No document gives it.
const DATA_MARK_WINDOW: usize = 43;

/// What a command that reads or writes a track is doing.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub(super) enum Stage {
    /// Waiting for the head to load, for the given number of cycles of the timer and then clock periods.
    HeadLoad { periods: u32, clocks: u32 },
    /// Waiting for the index hole, before a format or a track read.
    Index,
    /// Looking for an ID address mark, after the given number of A1 bytes with a missing clock.
    IdMark(u8),
    /// Reading an ID field and its CRC.
    IdField(Vec<u8>),
    /// Looking for a data address mark, for the given number of bytes so far, after the given number of A1 bytes.
    DataMark { bytes: usize, syncs: u8 },
    /// Transferring a data field and its CRC, of which the given number of bytes is left, and of which the given
    /// number goes to the processor.
    Data { left: usize, transferred: usize },
    /// Writing bytes, from the given list, of which the given number is done.
    Writing { bytes: Vec<Output>, done: usize },
    /// Waiting for the end of the execution phase, for the given number of clock periods.
    Ending(u32),
}

/// A byte that a write records, or takes from the processor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub(super) enum Output {
    Byte(TrackByte),
    /// A byte from the processor, which the field that is being written goes on with.
    Processor,
    /// The time of a byte, in which the track is left as it is.
    Skip,
    /// The beginning of the bytes that the CRC covers.
    CrcStart,
    /// The first and the second byte of the CRC.
    Crc(u8),
}

/// A command that reads or writes a track, in its execution phase.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub(super) struct Execution {
    pub(super) command: Command,
    pub(super) unit: u8,
    pub(super) head: u8,
    pub(super) density: Density,
    pub(super) is_multitrack: bool,
    pub(super) is_skipping: bool,
    /// The ID register, which holds the sector to look for: C, H, R and N.
    pub(super) id: [u8; 4],
    /// The last parameters: EOT, GPL and DTL, or SC, GPL and D for Format, or EOT, GPL and STP for Scan.
    pub(super) parameters: [u8; 3],
    st0: u8,
    st1: u8,
    st2: u8,
    pub(super) stage: Stage,
    /// The index pulses seen since the format or the search for the current sector began, and the last level of the
    /// pulse.
    pub(super) index_pulses: u8,
    pub(super) was_index: bool,
    /// The position of the last cell that was processed on the track, and within a byte. The latter gives the alignment
    /// of the bytes.
    pub(super) position: Option<usize>,
    pub(super) cell: usize,
    /// The bytes of the field that is being read or written, for its CRC.
    pub(super) field: Vec<u8>,
    /// Whether the last byte that the controller gave or asked for is still waiting for the processor.
    pub(super) is_waiting: bool,
    /// Whether the transfer has ended, with TC or an overrun.
    pub(super) has_ended: bool,
    /// Whether an ID address mark was found since the search for the current sector began.
    pub(super) has_found_id: bool,
    /// Whether the data address mark of the current sector is not the one that the command reads, which ends it after
    /// the sector (control mark).
    pub(super) is_control_mark: bool,
    /// Whether the data of the last sector that a scan compared meets its condition so far, and whether it is equal.
    pub(super) scan: (bool, bool),
}

impl Execution {
    /// Returns the size of the data field of a sector, which goes up to 32768 bytes (roudoudou, episode 5). NEC does
    /// not allow N = 0 in MFM (1984, p. 6-11). The controller then reads 80 bytes (roudoudou, episode 5; Kevin Thacker,
    /// `fdctest3`, read_track_dtl), and is taken to write as many.
    fn sector_size(&self) -> usize {
        match (self.id[3], self.density) {
            (0, Density::Mfm) => 80,
            (n, _) => 128 << n.min(8),
        }
    }

    /// Returns the number of bytes of a sector that the processor reads or writes. If N is 0, DTL can make it smaller
    /// (1984, p. 6-9), except in MFM (roudoudou, episode 5).
    fn transfer_size(&self) -> usize {
        match (self.id[3], self.density) {
            (0, Density::Fm) => self.sector_size().min(self.parameters[2].into()),
            _ => self.sector_size(),
        }
    }
}

/// Returns the number of cycles of the timer that a value of Specify gives for one of its units, in which 0 counts as
/// the largest value, as it does for the step rate. No source says what 0 does for the head load and unload times.
fn periods(value: u8, unit: u32, largest: u32) -> u32 {
    if value == 0 {
        largest * unit
    } else {
        u32::from(value) * unit
    }
}

impl Upd765a {
    /// Starts a command that reads or writes a track.
    pub(super) fn start_execution(
        &mut self,
        command: Command,
        bytes: &[u8],
        drives: &mut impl DriveSet,
    ) {
        let unit = bytes[1] & 0b11;
        let head = bytes[1] >> 2 & 1;
        let mut execution = Execution {
            command,
            unit,
            head,
            density: if bytes[0] & 0x40 != 0 { Density::Mfm } else { Density::Fm },
            is_multitrack: bytes[0] & 0x80 != 0 && command != Command::ReadTrack,
            is_skipping: bytes[0] & 0x20 != 0,
            id: self.last_id,
            parameters: [0; 3],
            st0: head << 2 | unit,
            st1: 0,
            st2: 0,
            stage: Stage::IdMark(0),
            index_pulses: 0,
            was_index: drives.index(unit),
            position: None,
            cell: 0,
            field: Vec::new(),
            is_waiting: false,
            has_ended: false,
            has_found_id: false,
            is_control_mark: false,
            scan: (false, false),
        };
        match command {
            Command::ReadId => {}
            // The IDs that the processor gives do not enter the ID register. C stays as the last command left it, H is
            // the number of blocks of 128 bytes in a sector, and R the number of sectors (Kevin Thacker, `fdctest3`,
            // format_sc_all, format_filler_all and format_norm_8k).
            Command::Format => {
                let (n, sectors) = (bytes[2], bytes[3]);
                execution.id = [self.last_id[0], (1 << n.min(8)) as u8, sectors, n];
                execution.parameters.copy_from_slice(&bytes[3..6]);
            }
            _ => {
                execution.id.copy_from_slice(&bytes[2..6]);
                execution.parameters.copy_from_slice(&bytes[6..9]);
            }
        }

        // A drive that is not ready ends the command at once with NR, and is not reported by the polling afterwards
        // (Kevin Thacker, `fdc_gen`, rc_command). NEC's controller ends Read ID with a missing address mark and the
        // last ID register instead (read_id_nr).
        self.ready[usize::from(unit)] = drives.is_ready(unit);
        if !drives.is_ready(unit) {
            if command == Command::ReadId {
                execution.st0 |= st0::ABNORMAL;
                execution.st1 |= st1::MA;
            } else {
                execution.st0 |= st0::ABNORMAL | st0::NR;
            }
            self.finish(execution, 0);
            return;
        }
        if (command.is_write() || command == Command::Format) && drives.is_write_protected(unit) {
            execution.st0 |= st0::ABNORMAL;
            execution.st1 |= st1::NW;
            self.finish(execution, 0);
            return;
        }

        // The head loads, unless it still is from the last command (roudoudou, episode 3). The controller does not seem
        // to compare the units of both commands, since NEC finds this particularly valuable to copy a disk from one
        // drive to another (1982, p. 470). The head load time counts periods of 2 ms at 8 MHz.
        let is_loaded = self.loaded_unit.replace(unit).is_some();
        let periods = if is_loaded { 0 } else { periods(self.head_load, 2, 128) };
        execution.stage =
            Stage::HeadLoad { periods, clocks: delay::LOADED_HEAD + delay::TRANSITION };
        self.phase = Phase::Execution(Box::new(execution));
    }

    /// Advances the execution phase by a clock period.
    pub(super) fn execute(&mut self, drives: &mut impl DriveSet) {
        let Phase::Execution(execution) =
            std::mem::replace(&mut self.phase, Phase::Command(Vec::new()))
        else {
            return;
        };
        let mut execution = *execution;

        match &mut execution.stage {
            Stage::HeadLoad { periods, clocks } => {
                if *periods > 0 {
                    *periods -= u32::from(std::mem::take(&mut self.is_cycle_due));
                } else if *clocks > 0 {
                    *clocks -= 1;
                    // The status only shows the execution phase once the head is loaded (roudoudou, episodes 2 and
                    // 3). With DMA, EXM stays clear, except for Read ID (Kevin Thacker, `fdc_read`, d_dma_exec, and
                    // `fdc_gen`, read_id_dma_exec).
                    if *clocks == delay::TRANSITION
                        && (self.is_non_dma || execution.command == Command::ReadId)
                    {
                        self.status |= msr::EXM;
                    }
                } else {
                    let command = execution.command;
                    if !command.is_write() && command != Command::Format && !command.is_scan() {
                        self.status |= msr::DIO;
                    }
                    execution.stage = match command {
                        Command::Format | Command::ReadTrack => Stage::Index,
                        _ => Stage::IdMark(0),
                    };
                    execution.was_index = drives.index(execution.unit);
                    execution.position =
                        drives.position(execution.unit, execution.head, execution.density);
                }
                self.phase = Phase::Execution(Box::new(execution));
                return;
            }
            Stage::Ending(clocks) => {
                *clocks = clocks.saturating_sub(1);
                if *clocks == 0 {
                    self.end(execution);
                } else {
                    self.phase = Phase::Execution(Box::new(execution));
                }
                return;
            }
            _ => {}
        }

        // A drive that stops being ready ends the command with NR while the controller looks for a sector, but not
        // within a data field (Kevin Thacker, `fdc_read`, d_rc and d_data_rc), and Read ID goes on without an end
        // (`fdc_gen`, read_id_rc). A command that waits for the index hole is taken to end too.
        let is_searching = match &execution.stage {
            Stage::Data { .. } => false,
            // Format waits for the index hole after its last sector.
            Stage::Writing { bytes, done } => {
                execution.command == Command::Format && *done >= bytes.len()
            }
            _ => execution.command != Command::ReadId,
        };
        if is_searching && !drives.is_ready(execution.unit) {
            self.ready[usize::from(execution.unit)] = false;
            execution.st0 |= st0::ABNORMAL | st0::NR;
            self.finish(execution, 0);
            return;
        }

        let index = drives.index(execution.unit);
        if index && !execution.was_index && !self.on_index(&mut execution, drives) {
            return;
        }
        execution.was_index = index;

        let position = drives.position(execution.unit, execution.head, execution.density);
        if position.is_some() && position != execution.position {
            execution.position = position;
            if !self.on_cell(&mut execution, drives) {
                return;
            }
        }
        self.phase = Phase::Execution(Box::new(execution));
    }

    /// Handles the beginning of an index pulse. Returns whether the command goes on.
    fn on_index(&mut self, execution: &mut Execution, drives: &impl DriveSet) -> bool {
        match execution.stage {
            Stage::Index if execution.command == Command::Format => {
                execution.stage = Stage::Writing { bytes: self.format_outputs(execution), done: 0 };
                // The first byte starts at the next cell.
                execution.cell = BYTE_CELLS - 1;
                true
            }
            // A track read counts its sectors in R up to EOT, from 1 whatever R the command gives. An EOT of 0 stands
            // for 256 sectors (Kevin Thacker, `fdctest3`, read_track_eot).
            Stage::Index => {
                execution.id[2] = 1;
                execution.stage = Stage::IdMark(0);
                true
            }
            Stage::Writing { .. } if execution.command == Command::Format => {
                // INDEX also becomes active when the disk is removed. No cell passes under the head afterwards, so the
                // command is taken to end at once rather than after its last sector.
                if drives.position(execution.unit, execution.head, execution.density).is_none() {
                    self.finish(execution.clone(), delay::RESULT);
                    return false;
                }
                execution.index_pulses = 1;
                true
            }
            // Index pulses only count while a sector is looked for (okuyam2y, pull request 243). The search fails at
            // the second one (1984, p. 6-9).
            Stage::IdMark(_) | Stage::IdField(_) | Stage::DataMark { .. } => {
                execution.index_pulses += 1;
                if execution.index_pulses < 2 {
                    return true;
                }
                execution.st0 |= st0::ABNORMAL;
                execution.st1 |= if execution.has_found_id { st1::ND } else { st1::MA };
                if execution.command == Command::ReadId && execution.has_found_id {
                    execution.st1 |= st1::MA;
                }
                self.finish(execution.clone(), 0);
                false
            }
            _ => true,
        }
    }

    /// Handles a cell that passes under the head. Returns whether the command goes on.
    fn on_cell(&mut self, execution: &mut Execution, drives: &mut impl DriveSet) -> bool {
        execution.cell = (execution.cell + 1) % BYTE_CELLS;
        // An address mark can start at any cell, and the bytes that follow keep its alignment. The cells of the bytes
        // C2 of the index address mark do not count, as they also occur across two bytes of data.
        if let Stage::IdMark(syncs) | Stage::DataMark { syncs, .. } = &mut execution.stage {
            let byte = drives.read(execution.unit, execution.head, execution.density);
            let is_mark =
                byte.is_some_and(|byte| byte.is_mark && byte.value != mark::MFM_INDEX_SYNC);
            if is_mark && execution.cell != 0 {
                execution.cell = 0;
                *syncs = 0;
            }
        }
        execution.cell != 0 || self.on_byte(execution, drives)
    }

    /// Handles a byte whose first cell passes under the head. Returns whether the command goes on.
    fn on_byte(&mut self, execution: &mut Execution, drives: &mut impl DriveSet) -> bool {
        let (unit, head, density) = (execution.unit, execution.head, execution.density);
        if let Stage::Writing { bytes, done } = &mut execution.stage {
            let output = match bytes.get(*done) {
                Some(&output) => output,
                // Format fills the rest of the track until the index pulse. If its sectors go past it, they are still
                // all written (Kevin Thacker, `fdctest3`, format_mfm_sc_all), and the command is taken to end after the
                // last one, since this only overwrites a little of the gap at the beginning of the track (roudoudou,
                // episode 4).
                None if execution.command == Command::Format => {
                    if execution.index_pulses > 0 {
                        self.finish(execution.clone(), delay::RESULT);
                        return false;
                    }
                    Output::Byte(gap_byte(density))
                }
                None => return self.next_sector(execution),
            };
            *done += 1;
            let next = bytes.get(*done).copied();
            match output {
                Output::Byte(byte) => {
                    execution.field.push(byte.value);
                    drives.write(unit, head, density, byte);
                }
                Output::Processor => {
                    // Zeros fill the rest of the sector after an overrun, as Intel says of the 82077 (data sheet, 1988,
                    // p. 7-40). If only the last byte is missing, which the controller does not notice, it is taken to
                    // record the last value of the register.
                    if execution.is_waiting && next == Some(Output::Processor) {
                        self.overrun(execution);
                        self.data = 0;
                    }
                    let value = self.data;
                    execution.field.push(value);
                    drives.write(unit, head, density, TrackByte { value, is_mark: false });
                }
                Output::Skip => {}
                Output::CrcStart => {
                    execution.field.clear();
                    return self.on_byte(execution, drives);
                }
                Output::Crc(index) => {
                    let value =
                        crc(execution.field.iter().copied()).to_be_bytes()[usize::from(index)];
                    drives.write(unit, head, density, TrackByte { value, is_mark: false });
                }
            }
            if next == Some(Output::Processor) {
                if execution.has_ended {
                    // Zeros fill the rest of the field (1982, p. 471).
                    self.data = 0;
                } else {
                    self.request(execution, false);
                }
            }
            return true;
        }

        let byte = drives.read(unit, head, density);
        let value = byte.map_or(0, |byte| byte.value);
        let is_sync = byte.is_some_and(|byte| byte.is_mark && byte.value == mark::MFM_SYNC);
        let is_fm_mark = density == Density::Fm && byte.is_some_and(|byte| byte.is_mark);
        match &mut execution.stage {
            Stage::IdMark(syncs) => {
                let is_id_mark = if density == Density::Mfm {
                    *syncs >= 3 && !is_sync && value == mark::ID
                } else {
                    is_fm_mark && value == mark::ID
                };
                *syncs = if is_sync { syncs.saturating_add(1) } else { 0 };
                if is_id_mark {
                    execution.stage = Stage::IdField(Vec::with_capacity(6));
                }
                true
            }
            Stage::IdField(field) => {
                field.push(value);
                if field.len() < 6 {
                    return true;
                }
                let field = field.clone();
                self.on_id(execution, &field)
            }
            Stage::DataMark { bytes, syncs } => {
                *bytes += 1;
                let mark = if density == Density::Mfm {
                    (*syncs >= 3 && !is_sync).then_some(value)
                } else {
                    is_fm_mark.then_some(value)
                };
                *syncs = if is_sync { syncs.saturating_add(1) } else { 0 };
                match mark {
                    Some(mark::DATA | mark::DELETED_DATA) => {
                        self.on_data_mark(execution, value == mark::DELETED_DATA)
                    }
                    // Another ID field, or none in time, means that the sector has no data field (1984, p. 6-5).
                    _ if mark.is_some() || *bytes > DATA_MARK_WINDOW => {
                        execution.st0 |= st0::ABNORMAL;
                        execution.st1 |= st1::MA;
                        execution.st2 |= st2::MD;
                        self.finish(execution.clone(), 0);
                        false
                    }
                    _ => true,
                }
            }
            Stage::Data { left, transferred } => {
                execution.field.push(value);
                *left -= 1;
                let is_data = *left >= 2;
                if is_data && execution.command.is_scan() {
                    return self.compare(execution, value);
                }
                if is_data && *transferred > 0 && !execution.has_ended {
                    *transferred -= 1;
                    if execution.is_waiting {
                        // The processor did not take the last byte in time.
                        self.overrun(execution);
                    } else {
                        self.data = value;
                        self.request(execution, true);
                    }
                }
                if let Stage::Data { left: 0, .. } = execution.stage {
                    return self.end_of_sector(execution);
                }
                true
            }
            _ => true,
        }
    }

    /// Compares a byte of the disk with the one that the processor gave for a scan. Returns whether the command goes
    /// on.
    ///
    /// TC ends a scan after the comparison of the byte in process, not after the sector (1982, p. 473). An overrun acts
    /// like TC, so it is taken to end the scan at once too.
    ///
    /// The controller asks for another byte after the last comparison of a sector, 513 in all for 512 bytes (Kevin
    /// Thacker, `fdctest3`, scan_equal_stp). Whether the processor gives it is taken to make no difference.
    fn compare(&mut self, execution: &mut Execution, value: u8) -> bool {
        if execution.is_waiting && !execution.has_ended {
            self.overrun(execution);
            self.finish(execution.clone(), delay::RESULT);
            return false;
        }
        // FF from the processor matches any byte. NEC says the same of FF from the disk (1982, p. 472), but it is
        // compared like other values (Kevin Thacker, `fdctest3`, scan_equal_fdd_ff and scan_hequal_fdd_ff).
        let other = self.data;
        if !execution.is_waiting && other != 0xFF {
            let (meets, is_equal) = &mut execution.scan;
            *is_equal &= value == other;
            *meets &= match execution.command {
                Command::ScanEqual => value == other,
                Command::ScanLowOrEqual => value <= other,
                _ => value >= other,
            };
        }
        if execution.has_ended {
            return self.end_of_scan(execution);
        }
        self.request(execution, false);
        true
    }

    /// Ends a scan, with SH if the data is equal, or SN if it does not meet the condition (1982, p. 473, table 4).
    fn end_of_scan(&mut self, execution: &mut Execution) -> bool {
        let (meets, is_equal) = execution.scan;
        if is_equal {
            execution.st2 |= st2::SH;
        } else if !meets {
            execution.st2 |= st2::SN;
        }
        self.finish(execution.clone(), delay::RESULT);
        false
    }

    /// Ends the transfer of a sector that the processor did not serve in time. Like after TC, the command only ends
    /// with the sector, as it still reports a CRC error (Kevin Thacker, `fdc_read`, d_ov_de; Intel, 82077 data sheet,
    /// 1988, p. 7-51).
    fn overrun(&mut self, execution: &mut Execution) {
        execution.st0 |= st0::ABNORMAL;
        execution.st1 |= st1::OR;
        execution.has_ended = true;
        self.status &= !msr::RQM;
    }

    /// Asks the processor for a byte, or tells it that one is ready to be read. Without DMA, this raises RQM and INT
    /// together (NEC, Application Note 8, figure 3). With DMA, the request goes unanswered.
    ///
    /// The processor has until the next byte to answer, 32 µs at 4 MHz in MFM. NEC only guarantees 26 µs (1982, p.
    /// 470), since the interval between two requests varies (Application Note 8, p. 1), but the slowest loop that works
    /// for roudoudou answers some requests after almost 32 µs (episode 2).
    fn request(&mut self, execution: &mut Execution, is_read: bool) {
        execution.is_waiting = true;
        if self.is_non_dma {
            self.status = msr::RQM | msr::EXM | msr::CB | if is_read { msr::DIO } else { 0 };
            self.int = true;
        }
    }

    /// Handles an ID field that was just read, with its CRC.
    fn on_id(&mut self, execution: &mut Execution, field: &[u8]) -> bool {
        execution.has_found_id = true;
        let prefix: &[u8] = if execution.density == Density::Mfm {
            &[0xA1, 0xA1, 0xA1, mark::ID]
        } else {
            &[mark::ID]
        };
        let is_valid = crc(prefix.iter().chain(field).copied()) == 0;
        let id = [field[0], field[1], field[2], field[3]];
        let is_match = id == execution.id;

        match execution.command {
            // Read ID reports the first ID field without error (1982, p. 472).
            Command::ReadId if is_valid => {
                execution.id = id;
                self.finish(execution.clone(), delay::RESULT);
                return false;
            }
            Command::ReadId => {}
            // A track read takes every sector as it comes, and sets ND for those that are not the one of its ID
            // register (1984, p. 6-10). This is always so on a CPC, whose sector numbers begin at C1 (roudoudou,
            // episode 5).
            Command::ReadTrack => {
                if !is_match {
                    execution.st1 |= st1::ND;
                }
                if !is_valid {
                    execution.st1 |= st1::DE;
                }
                execution.stage = Stage::DataMark { bytes: 0, syncs: 0 };
                return true;
            }
            _ if !is_match => {
                // A sector of another cylinder sets WC, or BC if this cylinder is FF (1982, p. 476). NEC gives no
                // condition on its number, and real machines were only measured with the one that is looked for (Kevin
                // Thacker, `fdc_write`, d_wc and d_bc).
                if id[0] != execution.id[0] {
                    execution.st2 |= if id[0] == 0xFF { st2::BC } else { st2::WC };
                }
            }
            _ if !is_valid => {
                execution.st0 |= st0::ABNORMAL;
                execution.st1 |= st1::DE;
                self.finish(execution.clone(), 0);
                return false;
            }
            command if command.is_write() => {
                execution.st2 &= !(st2::WC | st2::BC);
                execution.stage =
                    Stage::Writing { bytes: self.data_field_outputs(execution), done: 0 };
                return true;
            }
            _ => {
                execution.st2 &= !(st2::WC | st2::BC);
                execution.stage = Stage::DataMark { bytes: 0, syncs: 0 };
                return true;
            }
        }
        execution.stage = Stage::IdMark(0);
        true
    }

    /// Handles a data address mark that follows the ID field of the sector that is looked for.
    fn on_data_mark(&mut self, execution: &mut Execution, is_deleted: bool) -> bool {
        // The other mark sets CM (1982, p. 476), even if the sector is then skipped (Intel, 82077 data sheet, 1988,
        // p. 7-52) or overruns (Kevin Thacker, `fdc_read`, d_ov_dd).
        let is_other = is_deleted != (execution.command == Command::ReadDeletedData);
        if is_other {
            execution.st2 |= st2::CM;
        }
        // SK skips such a sector. Without it, the sector is read whole and ends the command, except for a track read
        // (okuyam2y, pull request 201).
        if is_other && execution.is_skipping {
            return self.next_sector(execution);
        }
        execution.is_control_mark = is_other && execution.command != Command::ReadTrack;
        let mark = if is_deleted { mark::DELETED_DATA } else { mark::DATA };
        execution.field = if execution.density == Density::Mfm {
            vec![0xA1, 0xA1, 0xA1, mark]
        } else {
            vec![mark]
        };

        execution.stage = Stage::Data {
            left: execution.sector_size() + 2,
            transferred: execution.transfer_size(),
        };
        // An overrun on the last byte of a sector is only reported by scans (NEC, µPD765A/B data sheet, p. 5-7; Kevin
        // Thacker, `fdc_read` and `fdc_write`, d_data_rc).
        execution.is_waiting = false;
        if execution.command.is_scan() && !execution.has_ended {
            execution.scan = (true, true);
            self.request(execution, false);
        }
        true
    }

    /// Goes on after the last byte of a sector, with its CRC.
    fn end_of_sector(&mut self, execution: &mut Execution) -> bool {
        if crc(execution.field.iter().copied()) != 0 {
            // A CRC error takes the place of an overrun (Kevin Thacker, `fdc_read`, d_ov_de).
            execution.st1 = execution.st1 & !st1::OR | st1::DE;
            execution.st2 |= st2::DD;
            if execution.command != Command::ReadTrack {
                execution.st0 |= st0::ABNORMAL;
                self.finish(execution.clone(), delay::RESULT);
                return false;
            }
        }
        // A scan ends with the first sector that meets its condition, and with a deleted one (1982, p. 473).
        let (meets, _) = execution.scan;
        let is_last = execution.is_control_mark || execution.has_ended;
        if execution.command.is_scan() && (meets || is_last) {
            return self.end_of_scan(execution);
        }
        if execution.is_control_mark {
            self.finish(execution.clone(), delay::RESULT);
            return false;
        }
        self.next_sector(execution)
    }

    /// Goes on to the next sector, or ends the command after the last one.
    fn next_sector(&mut self, execution: &mut Execution) -> bool {
        // An overrun leaves the ID register on its sector (Kevin Thacker, `fdc_read`, d_ov_d).
        if execution.st1 & st1::OR != 0 {
            self.finish(execution.clone(), delay::RESULT);
            return false;
        }

        let is_last = execution.id[2] == execution.parameters[0];
        // A scan advances by STP. It fails if this steps over EOT, as it then looks for a sector that the track does
        // not have (1982, p. 473), and never ends if STP is 0 (Kevin Thacker, `fdctest3`, scan_equal_stp).
        let step = if execution.command.is_scan() { execution.parameters[2] } else { 1 };

        if execution.has_ended {
            // After TC, the ID register points at the next sector (1984, p. 6-9).
            if is_last {
                execution.id[2] = 1;
                if execution.is_multitrack {
                    execution.id[1] ^= 1;
                }
                if !execution.is_multitrack || execution.head == 1 {
                    execution.id[0] = execution.id[0].wrapping_add(1);
                }
            } else {
                execution.id[2] = execution.id[2].wrapping_add(step);
            }
            self.finish(execution.clone(), delay::RESULT);
            return false;
        }
        if is_last {
            if execution.is_multitrack && execution.head == 0 {
                execution.head = 1;
                execution.st0 |= st0::HD;
                execution.id[1] ^= 1;
                execution.id[2] = 1;
            } else if execution.command.is_scan() {
                return self.end_of_scan(execution);
            } else {
                // Without TC, the last sector ends the command with EN, and the ID register stays on it (okuyam2y,
                // pull request 201; Kevin Thacker, `fdc_read`, d_norm).
                execution.st0 |= st0::ABNORMAL;
                execution.st1 |= st1::EN;
                self.finish(execution.clone(), delay::RESULT);
                return false;
            }
        } else {
            execution.id[2] = execution.id[2].wrapping_add(step);
        }
        execution.index_pulses = 0;
        execution.has_found_id = false;
        execution.stage = Stage::IdMark(0);
        true
    }

    /// Returns the bytes that Write Data records after an ID field: the rest of Gap 2 is left as it is, then the data
    /// field follows from its sync bytes (roudoudou, episode 4), with a byte of Gap 3 after its CRC (Application Note
    /// 8, fig. 8).
    fn data_field_outputs(&self, execution: &Execution) -> Vec<Output> {
        let density = execution.density;
        let mark = if execution.command == Command::WriteDeletedData {
            mark::DELETED_DATA
        } else {
            mark::DATA
        };
        let size = execution.transfer_size();
        let gap = if density == Density::Mfm { 22 } else { 11 };
        let mut outputs = Vec::new();
        outputs.extend(std::iter::repeat_n(Output::Skip, gap));
        outputs.extend(sync_and_mark(density, mark));
        outputs.extend(std::iter::repeat_n(Output::Processor, size));
        // Zeros fill the rest of the sector (Intel, 82077 data sheet, 1988, p. 7-51).
        let zero = Output::Byte(TrackByte { value: 0, is_mark: false });
        outputs.extend(std::iter::repeat_n(zero, execution.sector_size() - size));
        outputs.extend([Output::Crc(0), Output::Crc(1), Output::Byte(gap_byte(density))]);
        outputs
    }

    /// Returns the bytes of a track that Format records from the index (1984, p. 6-13).
    fn format_outputs(&self, execution: &Execution) -> Vec<Output> {
        let density = execution.density;
        let [sectors, gap3, filler] = execution.parameters;
        let sectors = if sectors == 0 { 256 } else { usize::from(sectors) };
        let gap3 = if gap3 == 0 { 256 } else { usize::from(gap3) };
        let size = execution.sector_size();
        let gap = |count: usize| std::iter::repeat_n(Output::Byte(gap_byte(density)), count);
        let (gap4a, gap1, gap2) = if density == Density::Mfm { (80, 50, 22) } else { (40, 26, 11) };

        let mut outputs: Vec<Output> = gap(gap4a).collect();
        let sync = if density == Density::Mfm { 12 } else { 6 };
        outputs.extend(std::iter::repeat_n(
            Output::Byte(TrackByte { value: 0, is_mark: false }),
            sync,
        ));
        if density == Density::Mfm {
            outputs.extend(
                [Output::Byte(TrackByte { value: mark::MFM_INDEX_SYNC, is_mark: true }); 3],
            );
            outputs.push(Output::Byte(TrackByte { value: mark::INDEX, is_mark: false }));
        } else {
            outputs.push(Output::Byte(TrackByte { value: mark::INDEX, is_mark: true }));
        }
        outputs.extend(gap(gap1));
        for _ in 0..sectors {
            outputs.extend(sync_and_mark(density, mark::ID));
            outputs.extend([Output::Processor; 4]);
            outputs.extend([Output::Crc(0), Output::Crc(1)]);
            outputs.extend(gap(gap2));
            outputs.extend(sync_and_mark(density, mark::DATA));
            outputs.extend(std::iter::repeat_n(
                Output::Byte(TrackByte { value: filler, is_mark: false }),
                size,
            ));
            outputs.extend([Output::Crc(0), Output::Crc(1)]);
            outputs.extend(gap(gap3));
        }
        outputs
    }

    /// Ends the execution phase with the given status after the given number of clock periods.
    fn finish(&mut self, mut execution: Execution, delay: u32) {
        execution.stage = Stage::Ending(delay);
        if delay == 0 {
            self.end(execution);
        } else {
            self.status = msr::CB | (self.status & (msr::EXM | msr::DIO));
            self.phase = Phase::Execution(Box::new(execution));
        }
    }

    /// Begins the result phase of a command that read or wrote a track, with an interrupt.
    fn end(&mut self, execution: Execution) {
        let [c, h, r, n] = execution.id;
        self.last_id = execution.id;
        // If the command loaded the head, it unloads after the head unload time, in periods of 16 ms at 8 MHz.
        self.head_unload_countdown = periods(self.head_unload, 16, 16);
        self.result(vec![execution.st0, execution.st1, execution.st2, c, h, r, n]);
        // EXM and DIO fall before DIO announces the result.
        self.status = msr::CB;
    }
}

/// Returns the byte that fills the gaps: 4E in MFM, FF in FM (1984, p. 6-13).
fn gap_byte(density: Density) -> TrackByte {
    TrackByte { value: if density == Density::Mfm { 0x4E } else { 0xFF }, is_mark: false }
}

/// Returns the sync bytes and an address mark, with the beginning of the bytes that its CRC covers.
fn sync_and_mark(density: Density, address_mark: u8) -> Vec<Output> {
    let zero = Output::Byte(TrackByte { value: 0, is_mark: false });
    match density {
        Density::Mfm => {
            let mut outputs = vec![zero; 12];
            outputs.push(Output::CrcStart);
            outputs.extend([Output::Byte(TrackByte { value: mark::MFM_SYNC, is_mark: true }); 3]);
            outputs.push(Output::Byte(TrackByte { value: address_mark, is_mark: false }));
            outputs
        }
        Density::Fm => {
            let mut outputs = vec![zero; 6];
            outputs.push(Output::CrcStart);
            outputs.push(Output::Byte(TrackByte { value: address_mark, is_mark: true }));
            outputs
        }
    }
}
