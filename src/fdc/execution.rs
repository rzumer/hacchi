//! The commands that read and write tracks, in their execution phase.

use super::{delay, msr, st0, st1, st2, Command, DriveSet, Phase, Upd765a};
use crate::disk::{crc, mark, Density, TrackByte};
use std::mem;

/// What a command that reads or writes a track is doing.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub(super) enum Stage {
    /// Waiting for the head to load, for the given number of cycles of the timer and then clock periods.
    HeadLoad { cycles: u32, clocks: u32 },
    /// Waiting for the index hole, before a format or a track read.
    Index,
    /// Looking for an ID address mark, or a data address mark, once the given number of cells has passed. The last byte
    /// of zeros, if any, began the given number of cells ago.
    Search { is_data: bool, skip: usize, zeros: Option<usize> },
    /// Reading an address mark, with the bytes A1 before it in MFM.
    AddressMark { is_data: bool },
    /// Reading an ID field and its CRC, of which the given number of bytes is left.
    IdField(usize),
    /// Transferring a data field and its CRC, of which the given number of bytes is left, and of which the given
    /// number goes to the processor.
    Data { left: usize, transferred: usize },
    /// Writing bytes, from the given list, of which the given number is prepared.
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
    /// A byte from the processor, which is taken from the data register the given number of instructions of the
    /// microprogram after the beginning of the byte before it.
    Processor(usize),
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
    head: u8,
    density: Density,
    is_multitrack: bool,
    is_skipping: bool,
    st0: u8,
    st1: u8,
    st2: u8,
    pub(super) stage: Stage,
    /// Whether an index hole came that the controller has not reacted to yet, and the last level of the index pulse.
    is_index_due: bool,
    was_index: bool,
    /// Whether the index hole has passed since the search for the current sector began.
    has_passed_index: bool,
    /// The position of the last cell that was processed on the track, and within a byte. The latter gives the alignment
    /// of the bytes.
    position: Option<usize>,
    cell: usize,
    /// The byte that passes under the head. While the controller looks for zeros, it is read in MFM, from each cell.
    byte: u8,
    /// The byte that a write has prepared, to be recorded after the one that passes under the head, and whether it
    /// records that one.
    next: Option<TrackByte>,
    pub(super) is_writing: bool,
    /// The bytes of the field that is being read or written, for its CRC.
    field: Vec<u8>,
    /// Whether the last byte that the controller gave or asked for is still waiting for the processor.
    pub(super) is_waiting: bool,
    /// Whether TC has ended the transfer.
    pub(super) has_ended: bool,
    /// Whether the processor has not served a request before the next one.
    has_overrun: bool,
    /// Whether the command has found an ID address mark.
    has_found_id: bool,
    /// Whether the data address mark of the current sector is not the one that the command reads, which ends it after
    /// the sector (control mark).
    is_control_mark: bool,
    /// Whether the data of the last sector that a scan compared meets its condition so far, and whether it is equal.
    is_scan_met: bool,
    is_scan_equal: bool,
}

impl Execution {
    /// Looks for an ID address mark, or a data address mark, after a number of bytes, whose first cell is the one under
    /// the head.
    fn search(&mut self, is_data: bool, bytes: usize) {
        let skip = (bytes * self.density.byte_cells()).saturating_sub(1);
        self.stage = Stage::Search { is_data, skip, zeros: None };
    }

    /// Looks for an ID field after the index hole. The controller skips about 1.2 ms at 4 MHz (NEC, 1987 Microcomputer
    /// Products Data Book, Vol. 2, p. 6-54; トランジスタ技術 SPECIAL No.11, 1988, p. 66), of which its VCO Sync output
    /// is inactive for 1.05 ms in MFM and 1.12 ms in FM (Intel, 8272A, 1983, p. 6-226, fig. 4A). The microcode makes
    /// this 35 and 20 bytes, or 1 to 2 less for Read A Track, which is left out. The earliest address mark in 83
    /// recordings of disks comes 38 bytes after the hole.
    fn search_after_index(&mut self) {
        self.is_index_due = false;
        self.search(false, if self.density == Density::Mfm { 35 } else { 20 });
    }
}

impl Upd765a {
    /// Returns the size of the data field of a sector, which goes up to 32768 bytes (roudoudou, episode 5). N = 0 makes
    /// 128 bytes in MFM too (microcode).
    fn sector_size(&self) -> usize {
        128 << self.id[3].min(8)
    }

    /// Returns the number of bytes of a sector that the processor reads or writes. If N is 0, DTL can make it smaller
    /// (1984, p. 6-9). NEC does not allow N = 0 in MFM (1984, p. 6-11), where a read transfers 80 bytes whatever DTL is
    /// (roudoudou, episode 5; Kevin Thacker, `fdctest3`, read_track_dtl), since the count of the bytes still holds the
    /// clock bits of the address mark (microcode).
    fn transfer_size(&self, execution: &Execution) -> usize {
        match (self.id[3], execution.density) {
            // The last parameter of a scan is STP, not DTL (1982, p. 466).
            (0, _) if execution.command.is_scan() => self.sector_size(),
            (0, Density::Mfm) if !execution.command.is_write() => 80,
            (0, _) => self.sector_size().min(self.parameters[2].into()),
            _ => self.sector_size(),
        }
    }

    /// Returns the bytes that Write Data records after an ID field: the rest of Gap 2 is left as it is, then the data
    /// field follows from its sync bytes (roudoudou, episode 4), with a byte of Gap 3 after its CRC (Application Note
    /// 8, fig. 8).
    fn data_field_outputs(&self, execution: &Execution) -> Vec<Output> {
        let density = execution.density;
        let is_deleted = execution.command == Command::WriteDeletedData;
        let mark = if is_deleted { mark::DELETED_DATA } else { mark::DATA };
        let size = self.transfer_size(execution);
        // 2 bytes of Gap 2 have passed when the first one of the list begins.
        let gap2 = if density == Density::Mfm { 20 } else { 9 };
        let mut outputs = vec![Output::Skip; gap2];
        outputs.extend(address_mark(density, mark));
        // The microprogram counts the bytes in blocks of 128, and takes 3 instructions longer at the end of each one.
        outputs.extend(
            (1..=size).map(|count| Output::Processor(if count % 128 == 0 { 7 } else { 4 })),
        );
        // Zeros fill the rest of the sector (Intel, 82077 data sheet, 1988, p. 7-51).
        outputs.extend(vec![Output::Byte(0); self.sector_size() - size]);
        outputs.extend([Output::Crc, Output::Crc, gap_byte(density), Output::Skip]);
        outputs
    }

    /// Returns the bytes that Format records from the index hole to the end of the first sector (1984, p. 6-13).
    fn track_start_outputs(&self, density: Density) -> Vec<Output> {
        let (gap4a, gap1) = if density == Density::Mfm { (80, 50) } else { (40, 26) };
        let mut outputs = vec![gap_byte(density); gap4a];
        outputs.extend(address_mark(density, mark::INDEX));
        outputs.extend(self.sector_outputs(density, gap1));
        outputs
    }

    /// Returns the bytes of a sector that Format records, after the given number of bytes of a gap, up to the first
    /// byte of the next gap (1984, p. 6-13).
    fn sector_outputs(&self, density: Density, gap: usize) -> Vec<Output> {
        let gap2 = if density == Density::Mfm { 22 } else { 11 };
        let mut outputs = vec![gap_byte(density); gap];
        outputs.extend(address_mark(density, mark::ID));
        outputs.extend([Output::Processor(4); 4]);
        outputs.extend([Output::Crc; 2]);
        outputs.extend(vec![gap_byte(density); gap2]);
        outputs.extend(address_mark(density, mark::DATA));
        outputs.extend(vec![Output::Byte(self.parameters[2]); self.sector_size()]);
        outputs.extend([Output::Crc, Output::Crc, gap_byte(density)]);
        outputs
    }

    /// Starts a command that reads or writes a track.
    pub(super) fn start_execution(
        &mut self,
        command: Command,
        bytes: &[u8],
        drives: &mut impl DriveSet,
    ) {
        let mut execution = Execution {
            command,
            head: bytes[1] >> 2 & 1,
            density: if bytes[0] & 0x40 != 0 { Density::Mfm } else { Density::Fm },
            is_multitrack: bytes[0] & 0x80 != 0,
            is_skipping: bytes[0] & 0x20 != 0,
            st0: 0,
            st1: 0,
            st2: 0,
            stage: Stage::Index,
            is_index_due: false,
            was_index: false,
            has_passed_index: false,
            position: None,
            cell: 0,
            byte: 0,
            next: None,
            is_writing: false,
            field: Vec::new(),
            is_waiting: false,
            has_ended: false,
            has_overrun: false,
            has_found_id: false,
            is_control_mark: false,
            is_scan_met: false,
            is_scan_equal: false,
        };
        match command {
            Command::ReadId => {}
            // Format has no C and H, and R holds the byte that selects the drive and the head (microcode).
            Command::Format => {
                self.id[2..].copy_from_slice(&bytes[1..3]);
                self.parameters.copy_from_slice(&bytes[3..]);
            }
            _ => {
                self.id.copy_from_slice(&bytes[2..6]);
                self.parameters.copy_from_slice(&bytes[6..]);
            }
        }

        // The command takes the place of an interrupt that the drive had pending (Kevin Thacker, `fdc_gen`,
        // ready_change). That of a seek comes back once the drives have been polled 16 more times (microcode). A drive
        // that is not ready ends the command at once with NR, and the polling does not report it again (rc_command).
        // NEC says that side 1 of a single-sided drive sets NR too (1982, p. 475), but no command that reads or writes
        // looks at the two-sided input (microcode), and the PC-8031-2W uses this side although the input is inactive
        // (山内, PC-8801ディスクN88-BASIC解析マニュアル, 1983, p. 267).
        let drive = &mut self.drive_states[usize::from(self.unit)];
        drive.has_interrupt = false;
        drive.is_ready = drives.is_ready(self.unit);
        if !drive.is_ready {
            execution.st0 |= st0::ABNORMAL | st0::NR;
            self.end(&execution);
            // The head unloads at once, as for a seek (microcode).
            self.is_head_loaded = false;
            self.unload_cycles = 0;
            return;
        }
        // The write protection is checked with READY, before the head loads (Application Note 8, fig. 8).
        if command.is_write() && drives.is_write_protected(self.unit) {
            execution.st0 |= st0::ABNORMAL;
            execution.st1 |= st1::NW;
            return self.end(&execution);
        }

        // The head loads, unless it still is from the last command (roudoudou, episode 3). The unit of the head load
        // time is 2 ms at 8 MHz, and 0 stands for 128 units (Intel, 82077 data sheet, 1988, p. 7-57, table 5-9;
        // microcode).
        let cycles = match self.head_load {
            _ if self.is_head_loaded => 0,
            0 => 256,
            units => 2 * u32::from(units),
        };
        self.is_head_loaded = true;
        execution.stage =
            Stage::HeadLoad { cycles, clocks: delay::LOADED_HEAD + delay::TRANSITION };
        self.phase = Phase::Execution(Box::new(execution));
    }

    /// Advances the execution phase by a clock period.
    pub(super) fn execute(&mut self, drives: &mut impl DriveSet) {
        let Phase::Execution(mut execution) =
            mem::replace(&mut self.phase, Phase::Command(Vec::new()))
        else {
            return;
        };

        match &mut execution.stage {
            Stage::HeadLoad { cycles, clocks } => {
                if *cycles > 0 {
                    *cycles -= u32::from(mem::take(&mut self.is_cycle_due));
                } else if *clocks > 0 {
                    *clocks -= 1;
                    // The status only shows the execution phase once the head is loaded (roudoudou, episodes 2 and
                    // 3). With DMA, EXM (Kevin Thacker, `fdc_read`, d_dma_exec) and DIO (microcode) stay clear.
                    if *clocks == delay::TRANSITION && self.is_non_dma {
                        self.status |= msr::EXM;
                    }
                } else {
                    let command = execution.command;
                    if self.is_non_dma && !command.is_write() && !command.is_scan() {
                        self.status |= msr::DIO;
                    }
                    execution.was_index = drives.index(self.unit);
                    execution.position = drives.position(self.unit, execution.head);
                    match command {
                        // The IDs that the processor gives do not enter the ID register. H is the number of blocks of
                        // 128 bytes in a sector, and R counts the sectors up to SC, of which 0 stands for 256 (Kevin
                        // Thacker, `fdctest3`, format_sc_all, format_filler_all and format_norm_8k).
                        Command::Format => {
                            self.id[1] = (self.sector_size() / 128) as u8;
                            self.id[2] = 1;
                            execution.stage = Stage::Index;
                        }
                        // A track read counts its sectors in R up to EOT, from 1 whatever R the command gives. An EOT
                        // of 0 stands for 256 sectors (Kevin Thacker, `fdctest3`, read_track_eot).
                        Command::ReadTrack => {
                            self.id[2] = 1;
                            execution.stage = Stage::Index;
                        }
                        // The controller skips 3 bytes before each search for a sector (microcode).
                        _ => execution.search(false, 3),
                    }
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
        // A drive that stops being ready ends the command with NR, but not within a data field (Kevin Thacker,
        // `fdc_read`, d_rc and d_data_rc). The controller only looks at READY while it waits for the zeros before an
        // address mark (microcode). Thacker notes that Read ID hangs instead (`fdc_gen`, read_id_rc), which the
        // microcode does if the disk stops while zeros pass under the head. This is left out.
        let is_searching = matches!(execution.stage, Stage::Search { skip: 0, zeros: None, .. });
        if is_searching && !drives.is_ready(self.unit) {
            self.drive_states[usize::from(self.unit)].is_ready = false;
            execution.st0 |= st0::ABNORMAL | st0::NR;
            return self.finish(execution);
        }

        let index = drives.index(self.unit);
        execution.is_index_due |= index && !execution.was_index;
        execution.was_index = index;
        if execution.stage == Stage::Index && execution.is_index_due {
            if execution.command == Command::Format {
                let bytes = self.track_start_outputs(execution.density);
                execution.stage = Stage::Writing { bytes, done: 0 };
                // The first byte starts at the next cell.
                execution.cell = execution.density.byte_cells() - 1;
                self.prepare_byte(execution);
            } else {
                execution.search_after_index();
            }
        }

        // If the disk stops or is removed, bytes still come at 8 clock periods per cell. For a write, this is the clock
        // of the controller, and for a read, that of the data separator, which gets no pulses.
        let position = drives.position(self.unit, execution.head);
        if position != execution.position || position.is_none() && self.timer % 8 == 0 {
            execution.position = position;
            self.on_cell(execution, drives);
        }
    }

    /// Handles a cell that passes under the head.
    fn on_cell(&mut self, execution: &mut Execution, drives: &mut impl DriveSet) {
        execution.cell = (execution.cell + 1) % execution.density.byte_cells();
        match &execution.stage {
            Stage::Search { .. } => self.look_for_mark(execution, drives),
            Stage::Writing { .. } if execution.cell == 0 => {
                execution.is_writing = execution.next.is_some();
                if let Some(byte) = execution.next.take() {
                    drives.write(self.unit, execution.head, execution.density, byte);
                }
            }
            // The microprogram prepares a byte while the one before it is recorded. An instruction takes as long as a
            // cell.
            Stage::Writing { bytes, done } if execution.next.is_none() => {
                let instructions = match bytes.get(*done) {
                    Some(&Output::Processor(instructions)) => instructions,
                    _ => 4,
                };
                if execution.cell == instructions {
                    self.prepare_byte(execution);
                }
            }
            _ if execution.cell == 0 => {
                let byte = drives.read(self.unit, execution.head, execution.density);
                let last = mem::replace(&mut execution.byte, byte.unwrap_or_default().value);
                self.read_byte(execution, last);
            }
            _ => {}
        }
    }

    /// Looks for zeros and the first byte of an address mark after them (microcode), which can start at any cell and
    /// gives the alignment of the bytes that follow.
    fn look_for_mark(&mut self, execution: &mut Execution, drives: &impl DriveSet) {
        let density = execution.density;
        let Stage::Search { is_data, skip, zeros } = &mut execution.stage else { return };
        let is_data = *is_data;
        let read = |density| drives.read(self.unit, execution.head, density).unwrap_or_default();
        let value = read(Density::Mfm).value;
        let last = mem::replace(&mut execution.byte, value);
        if *skip > 0 {
            *skip -= 1;
            // The index hole does not count in the bytes that are skipped before a data field (microcode).
            execution.is_index_due &= !is_data;
            return;
        }
        if zeros.is_none() && execution.is_index_due {
            // The command fails at the second index hole after the search for its sector began (1984, p. 6-9).
            if execution.has_passed_index {
                execution.st0 |= st0::ABNORMAL;
                execution.st1 |= if execution.has_found_id { st1::ND } else { st1::MA };
                return self.finish(execution);
            }
            execution.has_passed_index = true;
            return execution.search_after_index();
        }

        // Zeros only have clock pulses, every 2 cells in MFM and every 4 in FM. The microcode looks for a byte of them,
        // in one byte after the other. They count from any cell here.
        let is_zero = match density {
            // The clock bits are the data bits of the byte that began a cell earlier.
            Density::Mfm => value == 0x00 && last == 0xFF,
            // Read in MFM, the bits in FM are clock and data bits in turn.
            Density::Fm => value == 0xAA && read(Density::Fm).value == 0x00,
        };
        if is_zero {
            // The timer restarts at the first zeros of a data field, whose mark has to come within a cycle
            // (microcode). This is the time of 1 ms at 8 MHz that NEC gives (PC-9800シリーズ テクニカルデータブック
            // BIOS編, 1992, p. 232), and 64 bytes in MFM or 32 in FM.
            if is_data && zeros.is_none() {
                self.timer = 0;
                self.is_cycle_due = false;
            }
            *zeros = Some(0);
        } else {
            // An ID address mark has to begin within about 16 cells after the zeros in MFM, or 4 in FM (microcode).
            let end = density.byte_cells() + if density == Density::Mfm { 16 } else { 4 };
            *zeros = zeros.map(|cells| cells + 1).filter(|&cells| is_data || cells <= end);
        }

        // The cells of the bytes C2 of the index address mark do not count, as they also occur across two bytes of
        // data.
        if zeros.is_some() {
            let byte = read(density);
            if byte.is_mark && byte.value != mark::MFM_INDEX_SYNC {
                execution.cell = 0;
                execution.byte = byte.value;
                execution.field.clear();
                execution.stage = Stage::AddressMark { is_data };
            } else if is_data && mem::take(&mut self.is_cycle_due) {
                self.miss_data_mark(execution);
            }
        }
    }

    /// Ends a command that does not find the data field of its sector (1984, p. 6-5).
    fn miss_data_mark(&mut self, execution: &mut Execution) {
        execution.st0 |= st0::ABNORMAL;
        execution.st1 |= st1::MA;
        execution.st2 |= st2::MD;
        self.finish(execution);
    }

    /// Prepares the next byte of the list, which is recorded once the one that passes under the head has ended, and
    /// asks the processor for the one after it.
    fn prepare_byte(&mut self, execution: &mut Execution) {
        let density = execution.density;
        let Stage::Writing { bytes, done } = &mut execution.stage else { return };
        if *done == bytes.len() {
            // The controller goes on a byte after the last one that it records (microcode).
            if !execution.is_writing {
                return self.end_of_sector(execution);
            }
            // Format records all its sectors even if they go past the index hole (Kevin Thacker, `fdctest3`,
            // format_mfm_sc_all), unless TC ends it with an earlier one. After the last sector, it fills the track up
            // to the index hole. If the hole came before the last ID field, this takes another revolution and erases
            // sectors (microcode).
            let is_last = execution.has_ended || self.id[2] == self.parameters[0];
            *done = 0;
            *bytes = if is_last && execution.is_index_due {
                vec![Output::Skip]
            } else if is_last {
                vec![gap_byte(density)]
            } else {
                self.id[2] = self.id[2].wrapping_add(1);
                // The first byte of Gap 3 is already recorded. A GPL of 0 stands for 256 (Kevin Thacker, `fdctest3`,
                // format_GPL_all).
                self.sector_outputs(density, self.parameters[1].wrapping_sub(1).into())
            };
        }
        let output = bytes[*done];
        *done += 1;
        let next = bytes.get(*done).copied();

        let (value, is_mark) = match output {
            Output::Byte(value) => (value, false),
            Output::Mark(value) => (value, true),
            Output::FieldStart(value) => {
                execution.field.clear();
                (value, true)
            }
            // After an overrun, the last value of the register fills the rest of the sector (microcode), as Kevin
            // Thacker notes of a UM8272 (`fdc_write`, dd_ov_fill). After TC, zeros fill a data field (1982, p. 471).
            Output::Processor(_) => {
                let value = self.data;
                if execution.has_ended && execution.command != Command::Format {
                    self.data = 0;
                }
                (value, false)
            }
            // The upper byte of the CRC comes first. The CRC that also covers this byte has the lower byte in its
            // place.
            Output::Crc => ((crc(execution.field.iter().copied()) >> 8) as u8, false),
            Output::Skip => return,
        };
        execution.field.push(value);
        execution.next = Some(TrackByte { value, is_mark });

        if matches!(next, Some(Output::Processor(_))) {
            // The index hole only ends a format after its last ID field.
            execution.is_index_due = false;
            self.request(execution);
        }
    }

    /// Handles a byte that has passed under the head. The controller checks the CRC of a field a byte after its end
    /// (microcode).
    fn read_byte(&mut self, execution: &mut Execution, value: u8) {
        match &mut execution.stage {
            // Three bytes A1 precede the address mark in MFM. Only the first one, with which the search ends, needs its
            // missing clock bit here. The microcode also checks that of the second one before an ID address mark.
            &mut Stage::AddressMark { is_data } => {
                execution.field.push(value);
                let is_complete = execution.density == Density::Fm || execution.field.len() == 4;
                match (is_data, value) {
                    (_, mark::MFM_SYNC) if !is_complete => {}
                    (false, mark::ID) if is_complete => {
                        execution.has_found_id = true;
                        execution.stage = Stage::IdField(6);
                    }
                    (true, mark::DATA | mark::DELETED_DATA) if is_complete => {
                        self.on_data_mark(execution, value);
                    }
                    (true, _) => self.miss_data_mark(execution),
                    (false, _) => execution.search(false, 0),
                }
            }
            Stage::IdField(0) => self.on_id(execution),
            Stage::IdField(left) => {
                execution.field.push(value);
                *left -= 1;
            }
            Stage::Data { left: 0, .. } => self.check_sector(execution),
            Stage::Data { left, transferred } => {
                execution.field.push(value);
                *left -= 1;
                if *transferred > 0 {
                    *transferred -= 1;
                    if execution.command.is_scan() {
                        self.compare(execution, value);
                    } else {
                        self.data = value;
                        self.request(execution);
                    }
                }
            }
            _ => {}
        }
    }

    /// Compares a byte of the disk with the one that the processor gave for a scan, and asks for another one, also
    /// after the last comparison of a sector. This makes 513 requests for 512 bytes (Kevin Thacker, `fdctest3`,
    /// scan_equal_stp).
    ///
    /// NEC says that TC ends a scan after the comparison of the byte in process (1982, p. 473). In the microcode, the
    /// scan goes on to the end of the sector with FF from the processor.
    fn compare(&mut self, execution: &mut Execution, value: u8) {
        let other = self.data;
        if execution.has_ended {
            self.data = 0xFF;
        }
        self.request(execution);
        // FF from the processor matches any byte. NEC says the same of FF from the disk (1982, p. 472), but it is
        // compared like other values (Kevin Thacker, `fdctest3`, scan_equal_fdd_ff and scan_hequal_fdd_ff). The first
        // byte that differs decides whether the data is lower or higher, as in numbers whose most significant byte
        // comes first (トランジスタ技術 SPECIAL No.11, 1988, p. 50, table 10).
        if other != 0xFF && execution.is_scan_equal && value != other {
            execution.is_scan_equal = false;
            execution.is_scan_met = match execution.command {
                Command::ScanEqual => false,
                Command::ScanLowOrEqual => value < other,
                _ => value > other,
            };
        }
    }

    /// Asks the processor for a byte, or tells it that one is ready to be read, unless the transfer has ended. Without
    /// DMA, this raises RQM and INT together (NEC, Application Note 8, figure 3). With DMA, the request goes
    /// unanswered.
    ///
    /// The processor has until the next request to answer, 32 µs at 4 MHz in MFM. In a write, this is only 26 µs once
    /// in every 128 bytes (microcode), the time that NEC guarantees (1982, p. 470 and 471; Application Note 8, p. 1)
    /// and that roudoudou confirmed with a test (episode 2). The slowest loop of the same episode answers some requests
    /// after almost 32 µs, which is in time for a read.
    fn request(&mut self, execution: &mut Execution) {
        if execution.has_ended || execution.has_overrun {
            return;
        }
        // The controller only notices an overrun at its next request, so that the last byte of a read or a write does
        // not count (NEC, µPD765A/B data sheet, p. 5-7; Kevin Thacker, `fdc_read` and `fdc_write`, d_data_rc).
        if execution.is_waiting {
            execution.has_overrun = true;
            self.status &= !msr::RQM;
            return;
        }
        execution.is_waiting = true;
        if self.is_non_dma {
            self.status |= msr::RQM;
            self.int = true;
        }
    }

    /// Handles an ID field that was just read, with its CRC.
    fn on_id(&mut self, execution: &mut Execution) {
        let is_valid = crc(execution.field.iter().copied()) == 0;
        let [.., c, h, r, n, _, _] = execution.field[..] else { return };
        let id = [c, h, r, n];
        let is_match = id == self.id;

        match execution.command {
            // Read ID ends with the first ID field without error (1982, p. 472). If there is none, it reports the last
            // one with ND (microcode), to which NEC adds MA (1984, p. 6-10).
            Command::ReadId => {
                self.id = id;
                if is_valid {
                    return self.finish(execution);
                }
                return execution.search(false, 0);
            }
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
            }
            _ if !is_match => {
                // A sector of another cylinder sets WC, or BC if this cylinder is FF (1982, p. 476; Kevin Thacker,
                // `fdc_write`, d_wc and d_bc), whatever its number is (microcode).
                if id[0] != self.id[0] {
                    execution.st2 |= if id[0] == 0xFF { st2::BC } else { st2::WC };
                }
                return execution.search(false, 0);
            }
            // NEC says that a CRC error in one of the ID fields ends the command (1982, p. 471). Only that of the
            // sector that is looked for does (microcode).
            _ if !is_valid => {
                execution.st0 |= st0::ABNORMAL;
                execution.st1 |= st1::DE;
                return self.finish(execution);
            }
            command => {
                execution.st2 &= !(st2::WC | st2::BC);
                if command.is_write() {
                    let bytes = self.data_field_outputs(execution);
                    execution.stage = Stage::Writing { bytes, done: 0 };
                    // The microprogram starts to write 9 instructions after the end of a byte in MFM, and 11 in FM
                    // (microcode). The next bytes are taken to count from there: on recorded disks of the PC-8801, the
                    // data fields that were written after the format begin 9.6 cells late on average.
                    let instructions = if execution.density == Density::Mfm { 9 } else { 11 };
                    execution.cell = execution.density.byte_cells() - instructions;
                    return;
                }
                if command.is_scan() {
                    execution.is_scan_met = true;
                    execution.is_scan_equal = true;
                    // The scan asks for the first byte at once. If SK skipped the last sector, the byte for it is still
                    // there (microcode).
                    if !execution.is_control_mark {
                        self.request(execution);
                    }
                }
            }
        }
        // The data separator gets no cells for 24 bytes after an ID field in MFM and 12 in FM, where the write splice
        // of the data field is (Application Note 8, fig. 7 and p. 16). The search begins 28 and 14 bytes after the
        // field, whose check takes the first one (microcode). This is within the zeros of the standard format.
        execution.search(true, if execution.density == Density::Mfm { 27 } else { 13 });
    }

    /// Handles a data address mark that follows the ID field of the sector that is looked for.
    fn on_data_mark(&mut self, execution: &mut Execution, mark: u8) {
        // The other mark sets CM (1982, p. 476), even if the sector is then skipped (Intel, 82077 data sheet, 1988,
        // p. 7-52) or overruns (Kevin Thacker, `fdc_read`, d_ov_dd).
        let is_deleted = mark == mark::DELETED_DATA;
        execution.is_control_mark = is_deleted != (execution.command == Command::ReadDeletedData);
        if execution.is_control_mark {
            execution.st2 |= st2::CM;
        }
        // SK skips such a sector, but the next one is only looked for after all of its bytes (microcode).
        let is_skipped = execution.is_control_mark && execution.is_skipping;
        let transferred = if is_skipped { 0 } else { self.transfer_size(execution) };
        execution.stage = Stage::Data { left: self.sector_size() + 2, transferred };
    }

    /// Checks a sector that was read, with its CRC.
    fn check_sector(&mut self, execution: &mut Execution) {
        // Neither the CRC, TC nor an overrun counts for a sector that SK skips (microcode).
        if execution.is_control_mark && execution.is_skipping {
            return self.next_sector(execution);
        }
        if crc(execution.field.iter().copied()) != 0 {
            execution.st1 |= st1::DE;
            execution.st2 |= st2::DD;
            // A CRC error ends the command, which then does not report an overrun (Kevin Thacker, `fdc_read`,
            // d_ov_de). A track read goes on after it (1984, p. 6-10; okuyam2y, pull request 243).
            if execution.command != Command::ReadTrack {
                execution.st0 |= st0::ABNORMAL;
                return self.finish(execution);
            }
        }
        // A scan ends with the first sector that meets its condition, and with a deleted one (1982, p. 473). SH says
        // that the data is equal, and SN that it does not meet the condition (table 4). Otherwise, the scan goes on
        // even after TC, as an instruction of the microcode is taken to clear it before the next sector.
        if execution.command.is_scan() && !execution.has_overrun {
            if execution.is_scan_equal {
                execution.st2 |= st2::SH;
            } else if !execution.is_scan_met && execution.is_control_mark {
                execution.st2 |= st2::SN;
            } else if !execution.is_scan_met {
                execution.has_ended = false;
                execution.is_waiting = false;
                return self.next_sector(execution);
            }
            return self.finish(execution);
        }
        self.end_of_sector(execution);
    }

    /// Goes on after a sector that was read or written, or after a format.
    fn end_of_sector(&mut self, execution: &mut Execution) {
        // A sector with the other data address mark ends the command, except for a track read (okuyam2y, pull request
        // 201).
        let is_last = execution.is_control_mark && execution.command != Command::ReadTrack;
        if execution.has_overrun {
            // The ID register stays on the sector (Kevin Thacker, `fdc_read`, d_ov_d).
            execution.st0 |= st0::ABNORMAL;
            execution.st1 |= st1::OR;
        } else if execution.command != Command::Format && !is_last {
            if !execution.has_ended {
                return self.next_sector(execution);
            }
            // After TC, the ID register points at the next sector (1984, p. 6-9).
            if self.id[2] != self.parameters[0] {
                self.id[2] = self.id[2].wrapping_add(1);
            } else {
                self.id[2] = 1;
                self.id[1] ^= u8::from(execution.is_multitrack);
                if !execution.is_multitrack || self.id[1] & 1 == 0 {
                    self.id[0] = self.id[0].wrapping_add(1);
                }
            }
        }
        self.finish(execution);
    }

    /// Goes on to the next sector, or ends the command after the last one.
    fn next_sector(&mut self, execution: &mut Execution) {
        let [eot, _, stp] = self.parameters;
        let is_scan = execution.command.is_scan();
        if self.id[2] != eot {
            // A scan advances by STP. It fails if this steps over EOT, as it then looks for a sector that the track
            // does not have (1982, p. 473), and never ends if STP is 0 (Kevin Thacker, `fdctest3`, scan_equal_stp).
            self.id[2] = self.id[2].wrapping_add(if is_scan { stp } else { 1 });
        } else if execution.is_multitrack && self.id[1] & 1 == 0 {
            // MT goes on with the other side if H is that of side 0, whatever the head is (microcode). A track read
            // does so too, although NEC gives a 0 for MT in its code (1984, p. 6-6). A scan that came to an even EOT
            // goes on with STP, which is the first even sector if only these are compared (microcode).
            execution.head ^= 1;
            self.id[1] ^= 1;
            self.id[2] = if is_scan && self.id[2] & 1 == 0 { stp } else { 1 };
        } else {
            if is_scan {
                execution.st2 |= st2::SN;
            } else {
                // Without TC, the last sector ends the command with EN, and the ID register stays on it (okuyam2y,
                // pull request 201; Kevin Thacker, `fdc_read`, d_norm).
                execution.st0 |= st0::ABNORMAL;
                execution.st1 |= st1::EN;
            }
            return self.finish(execution);
        }
        // The index hole does not count while a sector passes by (okuyam2y, pull request 243).
        execution.is_index_due = false;
        execution.has_passed_index = false;
        execution.search(false, 3);
    }

    /// Ends the execution phase once another byte has passed (microcode).
    fn finish(&mut self, execution: &mut Execution) {
        let byte = 8 * execution.density.byte_cells() as u32;
        execution.stage = Stage::Ending(byte + delay::RESULT);
        self.status &= !msr::RQM;
    }

    /// Begins the result phase of a command that read or wrote a track, with an interrupt.
    fn end(&mut self, execution: &Execution) {
        let [c, h, r, n] = self.id;
        let st0 = execution.st0 | execution.head << 2 | self.unit;
        // The unit of the head unload time is 16 ms at 8 MHz. With 0, a cycle that began during the command makes the
        // count go on from 255, so that the head stays loaded for 256 cycles (microcode). Without one, the polling
        // begins and selects other units, so that the head loads again for the next command.
        self.unload_cycles = self.head_unload << 4;
        self.result(vec![st0, execution.st1, execution.st2, c, h, r, n]);
        // EXM and DIO fall before DIO announces the result.
        self.status = msr::CB;
    }
}

/// Returns the byte that fills the gaps (1984, p. 6-13).
fn gap_byte(density: Density) -> Output {
    Output::Byte(if density == Density::Mfm { 0x4E } else { 0xFF })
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
