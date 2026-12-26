//! The commands that read and write tracks, in their execution phase.

use super::{delay, msr, st0, st1, st2, Command, DriveSet, Phase, Upd765a};
use crate::disk::{crc, mark, Density, TrackByte};

/// What a command that reads or writes a track is doing.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub(super) enum Stage {
    /// Waiting for the head to load, for the given number of cycles of the timer and then clock periods.
    HeadLoad { cycles: u32, clocks: u32 },
    /// Waiting for the index hole, before a format or a track read.
    Index,
    /// Looking for an ID address mark, after the given number of A1 bytes with a missing clock.
    IdMark(u8),
    /// Reading an ID field and its CRC, of which the given number of bytes is left.
    IdField(usize),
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

/// A byte that a write records.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub(super) enum Output {
    Byte(u8),
    /// A byte with missing clock bits.
    Mark(u8),
    /// The first byte that the CRC of a field covers, which has missing clock bits too.
    FieldStart(u8),
    /// A byte from the processor.
    Processor,
    /// The next byte of the CRC of the field.
    Crc,
    /// The time of a byte, in which the track is left as it is.
    Skip,
}

/// A command that reads or writes a track, in its execution phase.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub(super) struct Execution {
    command: Command,
    unit: u8,
    head: u8,
    density: Density,
    is_multitrack: bool,
    is_skipping: bool,
    /// The ID register, which holds the sector to look for: C, H, R and N.
    id: [u8; 4],
    /// The last parameters: EOT, GPL and DTL, or SC, GPL and D for Format, or EOT, GPL and STP for Scan.
    parameters: [u8; 3],
    st0: u8,
    st1: u8,
    st2: u8,
    pub(super) stage: Stage,
    /// The index pulses seen since the format or the search for the current sector began, and the last level of the
    /// pulse.
    index_pulses: u8,
    was_index: bool,
    /// The position of the last cell that was processed on the track, and within a byte. The latter gives the alignment
    /// of the bytes.
    position: Option<usize>,
    cell: usize,
    /// The bytes of the field that is being read or written, for its CRC.
    field: Vec<u8>,
    /// Whether the last byte that the controller gave or asked for is still waiting for the processor.
    pub(super) is_waiting: bool,
    /// Whether the transfer has ended, with TC or an overrun.
    pub(super) has_ended: bool,
    /// Whether an ID address mark was found since the search for the current sector began.
    has_found_id: bool,
    /// Whether the data address mark of the current sector is not the one that the command reads, which ends it after
    /// the sector (control mark).
    is_control_mark: bool,
    /// Whether the data of the last sector that a scan compared meets its condition so far, and whether it is equal.
    is_scan_met: bool,
    is_scan_equal: bool,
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

    /// Returns the bytes that Write Data records after an ID field: the rest of Gap 2 is left as it is, then the data
    /// field follows from its sync bytes (roudoudou, episode 4), with a byte of Gap 3 after its CRC (Application Note
    /// 8, fig. 8).
    fn data_field_outputs(&self) -> Vec<Output> {
        let is_deleted = self.command == Command::WriteDeletedData;
        let mark = if is_deleted { mark::DELETED_DATA } else { mark::DATA };
        let size = self.transfer_size();
        let gap2 = if self.density == Density::Mfm { 22 } else { 11 };
        let mut outputs = vec![Output::Skip; gap2];
        outputs.extend(address_mark(self.density, mark));
        outputs.extend(vec![Output::Processor; size]);
        // Zeros fill the rest of the sector (Intel, 82077 data sheet, 1988, p. 7-51).
        outputs.extend(vec![Output::Byte(0); self.sector_size() - size]);
        outputs.extend([Output::Crc, Output::Crc, Output::Byte(gap_byte(self.density))]);
        outputs
    }

    /// Returns the bytes of a track that Format records from the index (1984, p. 6-13). An SC or a GPL of 0 stands for
    /// 256 (Kevin Thacker, `fdctest3`, format_sc_all and format_GPL_all).
    fn format_outputs(&self) -> Vec<Output> {
        let [sectors, gap3, filler] = self.parameters;
        let sectors = if sectors == 0 { 256 } else { usize::from(sectors) };
        let gap3 = if gap3 == 0 { 256 } else { usize::from(gap3) };
        let gap = |count| vec![Output::Byte(gap_byte(self.density)); count];
        let (gap4a, gap1, gap2) =
            if self.density == Density::Mfm { (80, 50, 22) } else { (40, 26, 11) };

        let mut outputs = gap(gap4a);
        outputs.extend(address_mark(self.density, mark::INDEX));
        outputs.extend(gap(gap1));
        for _ in 0..sectors {
            outputs.extend(address_mark(self.density, mark::ID));
            outputs.extend([Output::Processor; 4]);
            outputs.extend([Output::Crc; 2]);
            outputs.extend(gap(gap2));
            outputs.extend(address_mark(self.density, mark::DATA));
            outputs.extend(vec![Output::Byte(filler); self.sector_size()]);
            outputs.extend([Output::Crc; 2]);
            outputs.extend(gap(gap3));
        }
        outputs
    }
}

/// Returns the number of cycles of the timer that a value of Specify gives for one of its units, in which 0 counts as
/// the largest value: 16 units for the head unload time and 128 for the head load time (Intel, 82077 data sheet, 1988,
/// p. 7-57, table 5-9).
fn cycles(value: u8, unit: u32, largest: u32) -> u32 {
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
            was_index: false,
            position: None,
            cell: 0,
            field: Vec::new(),
            is_waiting: false,
            has_ended: false,
            has_found_id: false,
            is_control_mark: false,
            is_scan_met: false,
            is_scan_equal: false,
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

        // The command takes the place of an interrupt that the drive had pending (Kevin Thacker, `fdc_gen`,
        // ready_change). That of a seek comes back once the drives have been polled 16 more times (microcode). A drive
        // that is not ready ends the command at once with NR, and the polling does not report it again (rc_command).
        // NEC's controller ends Read ID with a missing address mark and the last ID register instead (read_id_nr). NEC
        // says that side 1 of a single-sided drive sets NR too (1982, p. 475), but the PC-8031-2W uses this side
        // although its two-sided input is inactive (山内, PC-8801ディスクN88-BASIC解析マニュアル, 1983, p. 267).
        let drive = &mut self.drive_states[usize::from(unit)];
        drive.has_interrupt = false;
        drive.is_ready = drives.is_ready(unit);
        if !drive.is_ready {
            execution.st0 |= st0::ABNORMAL;
            if command == Command::ReadId {
                execution.st1 |= st1::MA;
            } else {
                execution.st0 |= st0::NR;
            }
            return self.end(&execution);
        }
        // The write protection is checked with READY, before the head loads (Application Note 8, fig. 8).
        if command.is_write() && drives.is_write_protected(unit) {
            execution.st0 |= st0::ABNORMAL;
            execution.st1 |= st1::NW;
            return self.end(&execution);
        }

        // The head loads, unless it still is from the last command (roudoudou, episode 3). The controller does not seem
        // to compare the units of both commands, since NEC finds this particularly valuable to copy a disk from one
        // drive to another (1982, p. 470). The unit of the head load time is 2 ms at 8 MHz.
        let is_loaded = self.loaded_unit.replace(unit).is_some();
        execution.stage = Stage::HeadLoad {
            cycles: if is_loaded { 0 } else { cycles(self.head_load, 2, 128) },
            clocks: delay::LOADED_HEAD + delay::TRANSITION,
        };
        self.phase = Phase::Execution(Box::new(execution));
    }

    /// Advances the execution phase by a clock period.
    pub(super) fn execute(&mut self, drives: &mut impl DriveSet) {
        let Phase::Execution(mut execution) =
            std::mem::replace(&mut self.phase, Phase::Command(Vec::new()))
        else {
            return;
        };

        match &mut execution.stage {
            Stage::HeadLoad { cycles, clocks } => {
                if *cycles > 0 {
                    *cycles -= u32::from(std::mem::take(&mut self.is_cycle_due));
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
                    if !command.is_write() && !command.is_scan() {
                        self.status |= msr::DIO;
                    }
                    execution.stage = match command {
                        Command::Format | Command::ReadTrack => Stage::Index,
                        _ => Stage::IdMark(0),
                    };
                    execution.was_index = drives.index(execution.unit);
                    execution.position = drives.position(execution.unit, execution.head);
                }
            }
            Stage::Ending(clocks) => *clocks -= 1,
            _ => self.follow_drive(&mut execution, drives),
        }
        if execution.stage == Stage::Ending(0) {
            self.end(&execution);
        } else {
            self.phase = Phase::Execution(execution);
        }
    }

    /// Handles the READY and INDEX signals of the drive, and the cells that pass under the head.
    fn follow_drive(&mut self, execution: &mut Execution, drives: &mut impl DriveSet) {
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
            self.drive_states[usize::from(execution.unit)].is_ready = false;
            execution.st0 |= st0::ABNORMAL | st0::NR;
            return self.finish(execution, 0);
        }

        let index = drives.index(execution.unit);
        if index && !execution.was_index {
            self.on_index(execution, drives);
        }
        execution.was_index = index;

        let position = drives.position(execution.unit, execution.head);
        if position.is_some() && position != execution.position {
            execution.position = position;
            self.on_cell(execution, drives);
        }
    }

    /// Handles the beginning of an index pulse.
    fn on_index(&mut self, execution: &mut Execution, drives: &impl DriveSet) {
        match execution.stage {
            Stage::Index if execution.command == Command::Format => {
                execution.stage = Stage::Writing { bytes: execution.format_outputs(), done: 0 };
                // The first byte starts at the next cell.
                execution.cell = execution.density.byte_cells() - 1;
            }
            // A track read counts its sectors in R up to EOT, from 1 whatever R the command gives. An EOT of 0 stands
            // for 256 sectors (Kevin Thacker, `fdctest3`, read_track_eot).
            Stage::Index => {
                execution.id[2] = 1;
                execution.stage = Stage::IdMark(0);
            }
            Stage::Writing { .. } if execution.command == Command::Format => {
                // INDEX also becomes active when the disk is removed. No cell passes under the head afterwards, so the
                // command is taken to end at once rather than after its last sector.
                if drives.position(execution.unit, execution.head).is_none() {
                    return self.finish(execution, delay::RESULT);
                }
                execution.index_pulses = 1;
            }
            // Index pulses only count while a sector is looked for (okuyam2y, pull request 243). The search fails at
            // the second one (1984, p. 6-9).
            Stage::IdMark(_) | Stage::IdField(_) | Stage::DataMark { .. } => {
                execution.index_pulses += 1;
                if execution.index_pulses < 2 {
                    return;
                }
                execution.st0 |= st0::ABNORMAL;
                execution.st1 |= if execution.has_found_id { st1::ND } else { st1::MA };
                // Read ID adds ND to MA (1984, p. 6-10) if it only finds ID fields with errors (1982, p. 475).
                if execution.command == Command::ReadId && execution.has_found_id {
                    execution.st1 |= st1::MA;
                }
                self.finish(execution, 0);
            }
            _ => {}
        }
    }

    /// Handles a cell that passes under the head.
    fn on_cell(&mut self, execution: &mut Execution, drives: &mut impl DriveSet) {
        execution.cell = (execution.cell + 1) % execution.density.byte_cells();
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
        if execution.cell == 0 {
            match execution.stage {
                Stage::Writing { .. } => self.write_byte(execution, drives),
                _ => self.read_byte(execution, drives),
            }
        }
    }

    /// Records the next byte of the list from the cell under the head on, and requests the one after it from the
    /// processor in time.
    fn write_byte(&mut self, execution: &mut Execution, drives: &mut impl DriveSet) {
        let Stage::Writing { bytes, done } = &mut execution.stage else { return };
        let output = match bytes.get(*done) {
            Some(&output) => output,
            // Format fills the rest of the track until the index pulse. If its sectors go past it, they are still all
            // written (Kevin Thacker, `fdctest3`, format_mfm_sc_all), and the command is taken to end after the last
            // one, since this only overwrites a little of the gap at the beginning of the track (roudoudou, episode 4).
            None if execution.command == Command::Format => {
                if execution.index_pulses > 0 {
                    return self.finish(execution, delay::RESULT);
                }
                Output::Byte(gap_byte(execution.density))
            }
            None => return self.next_sector(execution),
        };
        *done += 1;
        let next = bytes.get(*done).copied();

        let (value, is_mark) = match output {
            Output::Byte(value) => (value, false),
            Output::Mark(value) => (value, true),
            Output::FieldStart(value) => {
                execution.field.clear();
                (value, true)
            }
            Output::Processor => {
                // Zeros fill the rest of the sector after an overrun, as Intel says of the 82077 (data sheet, 1988,
                // p. 7-40). If only the last byte is missing, which the controller does not notice, it is taken to
                // record the last value of the register.
                if execution.is_waiting && next == Some(Output::Processor) {
                    self.overrun(execution);
                    self.data = 0;
                }
                (self.data, false)
            }
            // The upper byte of the CRC comes first. The CRC that also covers this byte has the lower byte in its
            // place.
            Output::Crc => ((crc(execution.field.iter().copied()) >> 8) as u8, false),
            Output::Skip => return,
        };
        execution.field.push(value);
        let byte = TrackByte { value, is_mark };
        drives.write(execution.unit, execution.head, execution.density, byte);

        if next == Some(Output::Processor) {
            if execution.has_ended {
                // Zeros fill the rest of a data field (1982, p. 471), and are taken to fill the ID fields that a format
                // still has to write.
                self.data = 0;
            } else {
                self.request(execution, false);
            }
        }
    }

    /// Handles a byte whose first cell passes under the head. A real controller only has it after its last cell, so that
    /// the requests and the end of a read come about a byte early here, but with the right times between them.
    fn read_byte(&mut self, execution: &mut Execution, drives: &impl DriveSet) {
        let density = execution.density;
        let byte = drives.read(execution.unit, execution.head, density);
        let value = byte.map_or(0, |byte| byte.value);
        let is_mark = byte.is_some_and(|byte| byte.is_mark);
        // Returns the byte if it is an address mark, and counts the bytes A1 with a missing clock bit that precede one
        // in MFM, of which all three are taken to be needed.
        let find_address_mark = |syncs: &mut u8| {
            let is_sync = is_mark && value == mark::MFM_SYNC;
            let is_address_mark = match density {
                Density::Mfm => *syncs >= 3 && !is_sync,
                Density::Fm => is_mark,
            };
            *syncs = if is_sync { syncs.saturating_add(1) } else { 0 };
            is_address_mark.then_some(value)
        };
        match &mut execution.stage {
            Stage::IdMark(syncs) => {
                if find_address_mark(syncs) == Some(mark::ID) {
                    execution.field = field_start(density, mark::ID);
                    execution.stage = Stage::IdField(6);
                }
            }
            Stage::IdField(left) => {
                execution.field.push(value);
                *left -= 1;
                if *left == 0 {
                    self.on_id(execution);
                }
            }
            Stage::DataMark { bytes, syncs } => {
                *bytes += 1;
                // The controller looks for the mark for a fixed time after the ID field, 1 ms at 8 MHz
                // (PC-9800シリーズ テクニカルデータブック BIOS編, 1992, p. 232), which is 62 bytes in MFM and 31 in FM.
                // This time is taken to begin after the CRC and to include the mark. In the standard format, the mark
                // ends after 38 bytes in MFM and 18 in FM, and on 54 recorded disks after 35 to 40 and 18 or 19.
                let window = if density == Density::Mfm { 62 } else { 31 };
                match find_address_mark(syncs) {
                    Some(mark @ (mark::DATA | mark::DELETED_DATA)) => {
                        self.on_data_mark(execution, mark);
                    }
                    None if *bytes < window => {}
                    // Another ID field, or no mark in time, means that the sector has no data field (1984, p. 6-5).
                    _ => {
                        execution.st0 |= st0::ABNORMAL;
                        execution.st1 |= st1::MA;
                        execution.st2 |= st2::MD;
                        self.finish(execution, 0);
                    }
                }
            }
            Stage::Data { left, transferred } => {
                execution.field.push(value);
                *left -= 1;
                let left = *left;
                // The last two bytes are the CRC.
                let is_data = left >= 2;
                if is_data && execution.command.is_scan() {
                    self.compare(execution, value);
                } else if is_data && *transferred > 0 && !execution.has_ended {
                    *transferred -= 1;
                    if execution.is_waiting {
                        // The processor did not take the last byte in time.
                        self.overrun(execution);
                    } else {
                        self.data = value;
                        self.request(execution, true);
                    }
                }
                if left == 0 {
                    self.end_of_sector(execution);
                }
            }
            _ => {}
        }
    }

    /// Compares a byte of the disk with the one that the processor gave for a scan.
    ///
    /// TC ends a scan after the comparison of the byte in process, not after the sector (1982, p. 473). An overrun acts
    /// like TC, so it is taken to end the scan at once too.
    ///
    /// The controller asks for another byte after the last comparison of a sector, 513 in all for 512 bytes (Kevin
    /// Thacker, `fdctest3`, scan_equal_stp). Whether the processor gives it is taken to make no difference.
    fn compare(&mut self, execution: &mut Execution, value: u8) {
        if execution.is_waiting && !execution.has_ended {
            self.overrun(execution);
            return self.finish(execution, delay::RESULT);
        }
        // FF from the processor matches any byte. NEC says the same of FF from the disk (1982, p. 472), but it is
        // compared like other values (Kevin Thacker, `fdctest3`, scan_equal_fdd_ff and scan_hequal_fdd_ff). The first
        // byte that differs decides whether the data is lower or higher, as in numbers whose most significant byte
        // comes first (トランジスタ技術 SPECIAL No.11, 1988, p. 50, table 10).
        let other = self.data;
        if !execution.is_waiting && other != 0xFF && execution.is_scan_equal && value != other {
            execution.is_scan_equal = false;
            execution.is_scan_met = match execution.command {
                Command::ScanEqual => false,
                Command::ScanLowOrEqual => value < other,
                _ => value > other,
            };
        }
        if execution.has_ended {
            self.end_of_scan(execution);
        } else {
            self.request(execution, false);
        }
    }

    /// Ends a scan, with SH if the data is equal, or SN if it does not meet the condition (1982, p. 473, table 4).
    fn end_of_scan(&mut self, execution: &mut Execution) {
        if execution.is_scan_equal {
            execution.st2 |= st2::SH;
        } else if !execution.is_scan_met {
            execution.st2 |= st2::SN;
        }
        self.finish(execution, delay::RESULT);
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
    fn on_id(&mut self, execution: &mut Execution) {
        execution.has_found_id = true;
        let is_valid = crc(execution.field.iter().copied()) == 0;
        let [.., c, h, r, n, _, _] = execution.field[..] else { return };
        let id = [c, h, r, n];
        let is_match = id == execution.id;

        execution.stage = match execution.command {
            // Read ID reports the first ID field without error (1982, p. 472).
            Command::ReadId if is_valid => {
                execution.id = id;
                return self.finish(execution, delay::RESULT);
            }
            Command::ReadId => Stage::IdMark(0),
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
                Stage::DataMark { bytes: 0, syncs: 0 }
            }
            _ if !is_match => {
                // A sector of another cylinder sets WC, or BC if this cylinder is FF (1982, p. 476). NEC gives no
                // condition on its number, and real machines were only measured with the one that is looked for (Kevin
                // Thacker, `fdc_write`, d_wc and d_bc).
                if id[0] != execution.id[0] {
                    execution.st2 |= if id[0] == 0xFF { st2::BC } else { st2::WC };
                }
                Stage::IdMark(0)
            }
            // NEC says that a CRC error in one of the ID fields ends the command (1982, p. 471), which is taken to mean
            // only that of the sector that is looked for.
            _ if !is_valid => {
                execution.st0 |= st0::ABNORMAL;
                execution.st1 |= st1::DE;
                return self.finish(execution, 0);
            }
            command => {
                execution.st2 &= !(st2::WC | st2::BC);
                if command.is_write() {
                    Stage::Writing { bytes: execution.data_field_outputs(), done: 0 }
                } else {
                    Stage::DataMark { bytes: 0, syncs: 0 }
                }
            }
        };
    }

    /// Handles a data address mark that follows the ID field of the sector that is looked for.
    fn on_data_mark(&mut self, execution: &mut Execution, mark: u8) {
        // The other mark sets CM (1982, p. 476), even if the sector is then skipped (Intel, 82077 data sheet, 1988,
        // p. 7-52) or overruns (Kevin Thacker, `fdc_read`, d_ov_dd).
        let is_deleted = mark == mark::DELETED_DATA;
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
        execution.field = field_start(execution.density, mark);
        execution.stage = Stage::Data {
            left: execution.sector_size() + 2,
            transferred: execution.transfer_size(),
        };
        // An overrun on the last byte of a sector is only reported by scans (NEC, µPD765A/B data sheet, p. 5-7; Kevin
        // Thacker, `fdc_read` and `fdc_write`, d_data_rc).
        execution.is_waiting = false;
        if execution.command.is_scan() && !execution.has_ended {
            execution.is_scan_met = true;
            execution.is_scan_equal = true;
            self.request(execution, false);
        }
    }

    /// Goes on after the last byte of a sector, with its CRC.
    fn end_of_sector(&mut self, execution: &mut Execution) {
        if crc(execution.field.iter().copied()) != 0 {
            // A CRC error takes the place of an overrun (Kevin Thacker, `fdc_read`, d_ov_de).
            execution.st1 = execution.st1 & !st1::OR | st1::DE;
            execution.st2 |= st2::DD;
            // A track read goes on after an error (1984, p. 6-10; okuyam2y, pull request 243).
            if execution.command != Command::ReadTrack {
                execution.st0 |= st0::ABNORMAL;
                return self.finish(execution, delay::RESULT);
            }
        }
        // A scan ends with the first sector that meets its condition, and with a deleted one (1982, p. 473).
        let is_last = execution.is_control_mark || execution.has_ended;
        if execution.command.is_scan() && (execution.is_scan_met || is_last) {
            self.end_of_scan(execution);
        } else if execution.is_control_mark {
            self.finish(execution, delay::RESULT);
        } else {
            self.next_sector(execution);
        }
    }

    /// Goes on to the next sector, or ends the command after the last one.
    fn next_sector(&mut self, execution: &mut Execution) {
        // An overrun leaves the ID register on its sector (Kevin Thacker, `fdc_read`, d_ov_d).
        if execution.st1 & st1::OR != 0 {
            return self.finish(execution, delay::RESULT);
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
            return self.finish(execution, delay::RESULT);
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
                return self.finish(execution, delay::RESULT);
            }
        } else {
            execution.id[2] = execution.id[2].wrapping_add(step);
        }
        execution.index_pulses = 0;
        execution.has_found_id = false;
        execution.stage = Stage::IdMark(0);
    }

    /// Ends the execution phase after the given number of clock periods.
    fn finish(&mut self, execution: &mut Execution, delay: u32) {
        execution.stage = Stage::Ending(delay);
        self.status &= !msr::RQM;
    }

    /// Begins the result phase of a command that read or wrote a track, with an interrupt.
    fn end(&mut self, execution: &Execution) {
        let [c, h, r, n] = execution.id;
        self.last_id = execution.id;
        // If the command loaded the head, it unloads after the head unload time, whose unit is 16 ms at 8 MHz.
        self.head_unload_countdown = cycles(self.head_unload, 16, 16);
        self.result(vec![execution.st0, execution.st1, execution.st2, c, h, r, n]);
        // EXM and DIO fall before DIO announces the result.
        self.status = msr::CB;
    }
}

/// Returns the byte that fills the gaps (1984, p. 6-13).
fn gap_byte(density: Density) -> u8 {
    match density {
        Density::Mfm => 0x4E,
        Density::Fm => 0xFF,
    }
}

/// Returns the first bytes that the CRC of a field covers: the address mark, after three bytes A1 in MFM.
fn field_start(density: Density, mark: u8) -> Vec<u8> {
    match density {
        Density::Mfm => vec![mark::MFM_SYNC, mark::MFM_SYNC, mark::MFM_SYNC, mark],
        Density::Fm => vec![mark],
    }
}

/// Returns the bytes of an address mark, after the zeros that let the data separator synchronize.
fn address_mark(density: Density, mark: u8) -> Vec<Output> {
    match density {
        Density::Mfm => {
            let is_index = mark == mark::INDEX;
            let sync = if is_index { mark::MFM_INDEX_SYNC } else { mark::MFM_SYNC };
            let mut outputs = vec![Output::Byte(0); 12];
            outputs.extend([Output::FieldStart(sync), Output::Mark(sync), Output::Mark(sync)]);
            outputs.push(Output::Byte(mark));
            outputs
        }
        Density::Fm => {
            let mut outputs = vec![Output::Byte(0); 6];
            outputs.push(Output::FieldStart(mark));
            outputs
        }
    }
}
