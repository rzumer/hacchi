//! An emulator of the NEC µPD765A floppy disk controller, and of its Intel equivalent the 8272A.
//!
//! Comments refer to the following documents:
//! - NEC, "µPD765A/7265", 1984 Microcomputer Catalog, p. 6-1 to 6-14, and "µPD765A", 1982 Microcomputer Catalog,
//!   p. 459 to 477. They describe the commands, the status registers and the format of tracks.
//! - NEC, Application Notes 8, "µPD765 Single/Double Density Floppy Disk Controller" (1979), and 10, "Considerations
//!   for Interfacing the NEC765 to the CDC 9404 and 9406-2, -3 Flexible Disk Drives" (1980), for the timing of the
//!   signals.
//! - Intel, "8272A", 1983 Microprocessors and Peripherals Handbook, p. 6-224 to 6-242, and its application note AP-116
//!   in the 1981 Peripheral Design Handbook, p. 2-132 and following.
//! - The microcode of the µPD765AC, the controller of the PC-8031-2W, read from photographs of the chip by GloriousCow
//!   (<https://forum.vcfed.org/index.php?threads/the-upd765-microcode.1259162/>) and InfoSecDJ.
//! - Measurements on real machines, which the data sheets do not replace: Kevin Thacker's test suite for the Amstrad
//!   CPC (Arnold "acid" tests, whose expected results come from CPCs with NEC, Zilog and UMC controllers), roudoudou's
//!   logs of the main status register on a CPC ("A la découverte du FDC", 64nops, 2021), and okuyam2y's measurements of
//!   the disk subsystem of the PC-8801FH and MA, a descendant of the PC-8031, in pull requests 154 to 243 of
//!   MiSTer-devel/PC88_MiSTer. All three run the controller at 4 MHz with drives of 250 kbit/s, like the PC-8031-2W.
//!
//! The controller is driven by a microprogram (roudoudou, episode 1), whose timing is only documented as a few
//! maximums. The delays here are in periods of its clock, from the measurements at 4 MHz, and listed with the constants
//! that hold them.
//!
//! The step rate and the head load and unload times are counted in cycles of a free-running timer, of 1.024 ms at 8 MHz
//! and 2.048 ms at 4 MHz. The microprogram only looks at this timer between commands, when it also polls the drives,
//! while it waits for the head to load, and while the result of a command that reads or writes waits for the processor.
//! A cycle that begins during the rest of a command thus counts late, which fits the following facts:
//! - The interval between the first two step pulses can be up to a cycle too short if the processor takes long to write
//!   the bytes of Seek (1984, p. 6-12).
//! - A head load time of 4 ms ends 2.0 to 3.9 ms after the last byte of Read ID, and 1.8 to 3.8 ms after the last byte
//!   of Read Data, whose command phase is longer (roudoudou, episodes 2 and 3).
//! - A head unload time of 32 ms lasts between 28.3 and 30.3 ms (roudoudou, episode 3).
//! - The controller does not report that a drive stops being ready during the command phase or the result phase (Kevin
//!   Thacker, `fdc_gen`, rc_command and rc_result).
//!
//! The drives are seen through [`DriveSet`], which delivers the bytes that pass under the head, from any cell
//! ([`crate::disk`]). The controller aligns them with an address mark, then takes a byte every 16 cells in MFM, or 32
//! in FM, until the end of the field, as NEC's earlier µPD372 does (µPD372 User's Manual, p. 28). A read that runs past
//! the end of a sector thus gets the next ones out of phase if they were recorded by other writes. Flux images of two
//! protected disks of the PC-8801 give the same bytes in this way as older D88 images of these disks.
//!
//! Transfers go through the processor. NEC's disk subsystems leave the DRQ output of the controller unconnected and
//! hold its DACK input inactive (PC-Techknow 8801mkII, p. 324), so that in DMA mode, which the controller starts in,
//! its requests go unanswered and every transfer overruns, as Kevin Thacker measured on a CPC without a Specify
//! command (`fdc_poweron`, dma_po).
//!
//! The following parts are left out:
//! - The low current and precompensation outputs, which make no difference to the tracks of [`crate::disk`].
//! - The VCO Sync output, which blanks out the write splices for the data separator, for 24 bytes after an ID field in
//!   MFM and 12 in FM, and after a data field for as many bytes as GPL gives (Application Note 8, fig. 7 and p. 16). A
//!   real controller misses the address marks in these bytes, so that a track read with a GPL of C0 skips sectors
//!   (roudoudou, episode 5). Only Format uses GPL here, because images in the D88 and IMD formats do not have the
//!   length of Gap 3. The one that [`crate::disk::Track::new`] lays out can be shorter than on the original disk, so
//!   that reads would miss sectors that they find there.
//! - The time that the controller skips after an index pulse, with VCO Sync inactive, about 1.2 ms at 4 MHz (NEC, 1987
//!   Microcomputer Products Data Book, Vol. 2, p. 6-54; トランジスタ技術 SPECIAL No.11, 1988, p. 66). It misses the
//!   sectors that begin in the first 37 bytes or so of a track in MFM, in which Format records a gap. On 75 of the 80
//!   tracks of a recorded disk, the first ID address mark comes 37 to 39 bytes after the index hole, so that the exact
//!   time would decide whether their first sector is found.
//! - The extra bit 1 that a write records before the data address mark if N is 0 in MFM, which NEC does not allow
//!   (1984, p. 6-11). The mark comes 3 instructions later than for the other sizes (microcode), and the sector cannot
//!   be read afterwards. Three sectors that were written in this way on two disks have the bit, and a CRC that covers
//!   it.
//! - The FAULT input, which Sense Drive Status reports and which ends a write with EC (1984, p. 6-10), and the output
//!   that resets the fault.
//! - The bytes that a real controller goes on reading if the disk stops in the middle of a field, since a
//!   [`crate::disk::Drive`] stops at once. The command then has no end.

use crate::disk::{Density, TrackByte};
use execution::{Execution, Output, Stage};

mod execution;

/// The signals of up to four drives, as the controller sees them through its unit select and head select outputs.
pub trait DriveSet {
    fn is_ready(&self, unit: u8) -> bool;
    fn index(&self, unit: u8) -> bool;
    fn is_track_0(&self, unit: u8) -> bool;
    fn is_write_protected(&self, unit: u8) -> bool;
    fn is_two_sided(&self, unit: u8) -> bool;
    /// Sends a step pulse to a drive, towards the center of the disk if `is_inward`.
    fn step(&mut self, unit: u8, is_inward: bool);
    /// Returns the position of the cell under a head, while the disk turns.
    fn position(&self, unit: u8, head: u8) -> Option<usize>;
    /// Returns the byte whose first cell is under a head, with the given density, if its track is formatted.
    fn read(&self, unit: u8, head: u8, density: Density) -> Option<TrackByte>;
    /// Records a byte from the cell under a head on.
    fn write(&mut self, unit: u8, head: u8, density: Density, byte: TrackByte);
}

/// The bits of the main status register (1984, p. 6-4). Its lower 4 bits are those of the drives that seek.
mod msr {
    /// Request for Master: the data register is ready for the processor.
    pub const RQM: u8 = 1 << 7;
    /// Data Input/Output: the processor reads the data register when set, and writes it otherwise.
    pub const DIO: u8 = 1 << 6;
    /// Execution Mode: the execution phase of a command without DMA.
    pub const EXM: u8 = 1 << 5;
    /// FDC Busy: a command is in progress.
    pub const CB: u8 = 1 << 4;
}

/// The bits of status register 0 (1984, p. 6-5), after the unit number in bits 0 and 1.
mod st0 {
    /// The interrupt code in bits 6 and 7, which is 0 for a command that ended normally: a command that ended
    /// abnormally, an invalid command, and a change of the READY signal of a drive.
    pub const ABNORMAL: u8 = 0b01 << 6;
    pub const INVALID: u8 = 0b10 << 6;
    pub const READY_CHANGE: u8 = 0b11 << 6;
    /// Seek End.
    pub const SE: u8 = 1 << 5;
    /// Equipment Check: a fault, or a recalibration that did not reach track 0.
    pub const EC: u8 = 1 << 4;
    /// Not Ready.
    pub const NR: u8 = 1 << 3;
    /// Head Address: the head at the time of the interrupt.
    pub const HD: u8 = 1 << 2;
}

/// The bits of status register 1 (1984, p. 6-5).
mod st1 {
    /// End of Cylinder: the command went past the last sector of the track.
    pub const EN: u8 = 1 << 7;
    /// Data Error: a CRC error in an ID field or a data field.
    pub const DE: u8 = 1 << 5;
    /// Overrun: the processor did not serve the controller in time.
    pub const OR: u8 = 1 << 4;
    /// No Data: the sector was not found.
    pub const ND: u8 = 1 << 2;
    /// Not Writable: the disk is protected from writes.
    pub const NW: u8 = 1 << 1;
    /// Missing Address Mark: the command has found no ID address mark, or no data address mark after an ID field, with
    /// MD.
    pub const MA: u8 = 1 << 0;
}

/// The bits of status register 2 (1984, p. 6-5).
mod st2 {
    /// Control Mark: a data address mark of the other kind than the command reads, deleted for Read Data and normal for
    /// Read Deleted Data.
    pub const CM: u8 = 1 << 6;
    /// Data Error in Data Field: a CRC error in the data field.
    pub const DD: u8 = 1 << 5;
    /// Wrong Cylinder: the cylinder of the ID field differs from the one asked for.
    pub const WC: u8 = 1 << 4;
    /// Scan Equal Hit.
    pub const SH: u8 = 1 << 3;
    /// Scan Not Satisfied.
    pub const SN: u8 = 1 << 2;
    /// Bad Cylinder: the cylinder of the ID field differs from the one asked for, and is FF.
    pub const BC: u8 = 1 << 1;
    /// Missing Address Mark in Data Field.
    pub const MD: u8 = 1 << 0;
}

/// The bits of status register 3 (1984, p. 6-5), which Sense Drive Status gives: the signals of a drive.
mod st3 {
    /// Write Protected.
    pub const WP: u8 = 1 << 6;
    /// Ready.
    pub const RY: u8 = 1 << 5;
    /// Track 0.
    pub const T0: u8 = 1 << 4;
    /// Two Side.
    pub const TS: u8 = 1 << 3;
}

/// The number of clock periods in a cycle of the timer, and thus from one polling of the drives to the next: 1.024 ms
/// at 8 MHz (1984, p. 6-8). The data sheets round it to 1 ms for the step rate and the head load and unload times, but
/// the step pulse of each drive comes in its window of the polling (Application Note 10, fig. 12).
const CYCLE: u32 = 8192;
/// The number of clock periods for which the polling selects each of the units 0 to 2, from the beginning of a cycle:
/// 15 µs at 8 MHz (1984, p. 6-9, fig. 1; Application Note 10, fig. 12). Unit 3 is selected for the rest of the cycle.
/// The figure of the catalog gives it 760 µs, but the windows then only add up to 805 µs, while the text gives 1.024
/// ms.
///
/// Intel's data sheet of the 8272A gives about 220 µs for each of the units 0 to 2 and 440 µs for unit 3 instead (1983,
/// table 6), without a clock, and they add up to 1.1 ms. The windows of NEC, who designed the controller, are taken.
/// One of 15 µs also holds what the controller does in it, a step pulse of 6 to 8 µs and the 5 µs for which the unit
/// stays selected after it (Zilog, Z765A product specification, 1988, #36 and #37).
///
/// The controller checks READY as soon as it selects a unit, before the step pulse (Application Note 8, fig. 10),
/// although a Japanese book draws the check right after the pulse (トランジスタ技術 SPECIAL No.11, 1988, p. 54, fig. 11).
/// Both happen at the beginning of the window here. The rest of the window of unit 3 is taken to be the wait for the
/// next cycle, in which the controller takes commands.
const POLL_WINDOW: u32 = 120;

/// The delays after which the controller can take the next byte of a command or give the next byte of a result, in
/// clock periods at 4 MHz, from roudoudou's logs of the main status register at intervals of 11 µs (episodes 1 to 3).
/// Within an interval, the middle is taken.
mod delay {
    /// After the first byte of Specify: 11 to 22 µs.
    pub const SPECIFY: u32 = 66;
    /// After the first byte of Recalibrate, Seek and Sense Drive Status: 33 to 44 µs.
    pub const SHORT_COMMAND: u32 = 154;
    /// After the first byte of Sense Interrupt Status, until DIO announces its result: 55 to 66 µs.
    pub const SENSE_INTERRUPT: u32 = 242;
    /// After an invalid command, until DIO announces its result: 110 to 121 µs.
    pub const INVALID: u32 = 462;
    /// After the first byte of the commands that read or write sectors: 55 to 66 µs for Read Data. The others were not
    /// measured, and are taken to be the same.
    pub const DATA_COMMAND: u32 = 242;
    /// After the first byte of Read ID: 99 to 110 µs.
    pub const READ_ID: u32 = 418;
    /// After the byte that selects the drive and the head: 22 to 33 µs, or 44 to 55 µs until DIO announces the result
    /// of Sense Drive Status.
    pub const UNIT: u32 = 110;
    pub const DRIVE_STATUS: u32 = 198;
    /// After the other bytes of a command, and the bytes of a result: less than 11 µs.
    pub const BYTE: u32 = 22;
    /// From RQM after the last byte of Recalibrate or Seek to the end of CB, which the log of Recalibrate still shows:
    /// 42 to 46 µs in the microcode.
    pub const SEEK: u32 = 176;
    /// From EXM to DIO at the beginning of the execution phase of a read, from the end of both to DIO at the end of an
    /// execution phase, and from DIO to RQM before the first byte of a result: about 10 µs, since the logs show nearly
    /// all of these states once.
    pub const TRANSITION: u32 = 40;
    /// From the last byte that a command reads or writes to the end of EXM. The interrupt that begins the result phase
    /// comes two transitions later, which makes about 90 µs, as on the PC-8801FH (pull request 228) and on a CPC (Kevin
    /// Thacker, `fdc_time`, rd_after_sector_timing). Only reads were measured, and the same is assumed of the other
    /// commands.
    pub const RESULT: u32 = 280;
    /// From the start of a command that reads or writes to EXM when the head is still loaded: 90 to 100 µs after the
    /// last byte of Read ID. The same delay is taken to follow the head load time.
    pub const LOADED_HEAD: u32 = 270;
}

/// The number of step pulses after which Recalibrate gives up (1984, p. 6-12).
const RECALIBRATE_STEPS: u8 = 77;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
enum Command {
    ReadData,
    ReadDeletedData,
    WriteData,
    WriteDeletedData,
    ReadTrack,
    ReadId,
    Format,
    ScanEqual,
    ScanLowOrEqual,
    ScanHighOrEqual,
    Recalibrate,
    SenseInterruptStatus,
    Specify,
    SenseDriveStatus,
    Seek,
    Invalid,
}

impl Command {
    /// Decodes the first byte of a command (1984, p. 6-6 and 6-7). The upper 3 bits of the commands that read or write
    /// are options: multitrack (MT), MFM (MF) and skip (SK). The other commands are invalid with any of them (Kevin
    /// Thacker, `fdc_gen`, sense_cmd_status and drive_cmd_status, and `fdc_seek`, recal_cmd and seek_cmd).
    fn decode(byte: u8) -> Self {
        match (byte >> 5, byte & 0x1F) {
            (_, 0x06) => Command::ReadData,
            (_, 0x0C) => Command::ReadDeletedData,
            (_, 0x05) => Command::WriteData,
            (_, 0x09) => Command::WriteDeletedData,
            (_, 0x02) => Command::ReadTrack,
            (_, 0x0A) => Command::ReadId,
            (_, 0x0D) => Command::Format,
            (_, 0x11) => Command::ScanEqual,
            (_, 0x19) => Command::ScanLowOrEqual,
            (_, 0x1D) => Command::ScanHighOrEqual,
            (0, 0x07) => Command::Recalibrate,
            (0, 0x08) => Command::SenseInterruptStatus,
            (0, 0x03) => Command::Specify,
            (0, 0x04) => Command::SenseDriveStatus,
            (0, 0x0F) => Command::Seek,
            _ => Command::Invalid,
        }
    }

    /// Returns the number of bytes of the command, including the first one.
    fn length(self) -> usize {
        match self {
            Command::ReadData
            | Command::ReadDeletedData
            | Command::WriteData
            | Command::WriteDeletedData
            | Command::ReadTrack
            | Command::ScanEqual
            | Command::ScanLowOrEqual
            | Command::ScanHighOrEqual => 9,
            Command::Format => 6,
            Command::Specify | Command::Seek => 3,
            Command::ReadId | Command::Recalibrate | Command::SenseDriveStatus => 2,
            Command::SenseInterruptStatus | Command::Invalid => 1,
        }
    }

    fn is_scan(self) -> bool {
        matches!(self, Command::ScanEqual | Command::ScanLowOrEqual | Command::ScanHighOrEqual)
    }

    fn is_write(self) -> bool {
        matches!(self, Command::WriteData | Command::WriteDeletedData | Command::Format)
    }

    /// Returns the delay after the first byte of the command.
    fn first_delay(self) -> u32 {
        match self {
            Command::Specify => delay::SPECIFY,
            Command::Recalibrate | Command::Seek | Command::SenseDriveStatus => {
                delay::SHORT_COMMAND
            }
            Command::SenseInterruptStatus => delay::SENSE_INTERRUPT,
            Command::ReadId => delay::READ_ID,
            Command::Invalid => delay::INVALID,
            _ => delay::DATA_COMMAND,
        }
    }
}

/// The phase of the controller, as the processor sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
enum Phase {
    /// Waiting for the bytes of a command, of which some were received.
    Command(Vec<u8>),
    Execution(Box<Execution>),
    /// Giving the bytes of a result, from the given one.
    Result(Vec<u8>, usize),
}

/// What the controller keeps of each drive.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
struct DriveState {
    /// The present cylinder number.
    cylinder: u8,
    /// The state of the READY signal when it was last sampled, which is not ready after a reset (AP-116, p. 2-148).
    is_ready: bool,
    /// Whether an interrupt waits for Sense Interrupt Status to report it.
    has_interrupt: bool,
    /// Whether the drive seeks, until Sense Interrupt Status has reported the end of the seek.
    is_seeking: bool,
    /// Whether the drive recalibrates, and has not reached track 0 yet.
    is_recalibrating: bool,
    /// The number of cycles until the next step pulse, or until the end of the seek after the last one.
    countdown: u8,
}

/// A µPD765A, which advances on the edges of its clock (CLK).
#[derive(Clone, Debug)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Upd765a {
    phase: Phase,
    /// RQM, DIO, EXM and CB, without the bits of the drives that seek.
    status: u8,
    /// The number of clock periods until the controller is ready for the next byte of a command or a result.
    busy: u32,
    /// The data register.
    data: u8,
    /// The INT output, which every interrupt sets and every access to the data register clears.
    int: bool,
    /// The values of Specify: the step rate (SRT), head unload time (HUT), head load time (HLT), and whether the
    /// controller works without DMA (ND).
    step_rate: u8,
    head_unload: u8,
    head_load: u8,
    is_non_dma: bool,
    /// The ID register: C, H, R and N of the sector that a command looks for. Read ID and Format do not set all of
    /// it, and can report what earlier commands have left there, seeks included (see [`Self::target`]).
    id: [u8; 4],
    /// The last parameters of a command: EOT, GPL and DTL, or SC, GPL and D for Format, or EOT, GPL and STP for Scan.
    parameters: [u8; 3],
    drive_states: [DriveState; 4],
    /// The clock period within the cycle of the timer.
    timer: u32,
    /// Whether a cycle began that the microprogram has not counted yet.
    is_cycle_due: bool,
    /// The clock period within the polling, up to the window of unit 3, which lasts until the next polling.
    polling: u32,
    /// The unit that the last command or the polling selected.
    unit: u8,
    is_head_loaded: bool,
    /// The number of cycles until the head unloads. The controller polls the drives while it is 0.
    unload_cycles: u8,
}

impl Default for Upd765a {
    fn default() -> Self {
        Self {
            phase: Phase::Command(Vec::new()),
            status: msr::RQM,
            busy: 0,
            data: 0,
            int: false,
            step_rate: 0,
            head_unload: 0,
            head_load: 0,
            is_non_dma: false,
            id: [0; 4],
            parameters: [0; 3],
            drive_states: [DriveState::default(); 4],
            // The timer restarts after a reset (microcode), so that a drive that is ready interrupts a cycle later. NEC
            // says that it does within 1.024 ms (µPD765A/B data sheet, RESET pin).
            timer: 0,
            is_cycle_due: false,
            polling: 3 * POLL_WINDOW,
            unit: 0,
            is_head_loaded: false,
            unload_cycles: 0,
        }
    }
}

impl Upd765a {
    /// Resets the controller. The values of Specify stay (1982, p. 461), and so do the ID register and the parameters
    /// of the last command (microcode). The state of each drive is cleared (microcode): its cylinder number, which only
    /// Recalibrate clears according to NEC (1984, p. 6-11), and its last READY signal, so that the drives that are
    /// ready interrupt in the first polling.
    pub fn reset(&mut self) {
        *self = Self {
            step_rate: self.step_rate,
            head_unload: self.head_unload,
            head_load: self.head_load,
            is_non_dma: self.is_non_dma,
            id: self.id,
            parameters: self.parameters,
            ..Self::default()
        };
    }

    /// Returns the main status register (A0 low).
    pub fn status(&self) -> u8 {
        let drives = self.drive_states.iter().zip(0..);
        let seeking =
            drives.fold(0, |bits, (drive, unit)| bits | u8::from(drive.is_seeking) << unit);
        // The controller only takes the first byte of a command, which sets CB, at the end of a polling in progress
        // (roudoudou, episode 1).
        let status = if self.is_polling() { self.status & !msr::CB } else { self.status };
        status | seeking
    }

    /// Returns the INT output.
    ///
    /// It is a single flip-flop: every cause of interrupt sets it, and every read or write of the data register clears
    /// it, as NEC says of the interrupts of transfers (1982, p. 469). The firmware of the PC-8031-2W relies on this for
    /// the other ones too: it writes Recalibrate while a change of READY of the drive is pending, then waits for the
    /// end of the seek with HALT (01CC), which only works if writing the command clears the interrupt.
    ///
    /// The results of seeks and changes of READY stay pending until Sense Interrupt Status reads them, one at a time.
    /// The end of a seek sets the output again in each polling until then (microcode), so that the interrupt comes back
    /// if that of another drive is left (トランジスタ技術 SPECIAL No.11, 1988, p. 54). A change of READY only sets it
    /// once (same page; Intel, 82077 data sheet, 1988, p. 7-66), so that the processor has to repeat Sense Interrupt
    /// Status until it is refused as an invalid command to find them all (Intel, AP-116, 1981 Peripheral Design
    /// Handbook, p. 2-150).
    pub fn int(&self) -> bool {
        self.int
    }

    /// Returns whether the head load output (HL) is active: while a command that reads or writes loads the head and
    /// uses it, and afterwards until the head unload time runs out, a seek begins, or a command is invalid or selects
    /// another unit or a drive that is not ready.
    pub fn head_load(&self) -> bool {
        self.is_head_loaded
    }

    /// Returns the unit that the unit select outputs (US0 and US1) select: that of the last command, until the polling
    /// goes on (NEC, Application Note 8, fig. 7 to 9), and then the one that the polling selects (Application Note 10,
    /// fig. 12).
    pub fn unit_select(&self) -> u8 {
        self.unit
    }

    /// Returns whether the write enable output (WE) is active, while the controller writes to the disk.
    pub fn write_enable(&self) -> bool {
        let Phase::Execution(execution) = &self.phase else { return false };
        matches!(&execution.stage, Stage::Writing { bytes, done }
            if bytes.get(done.saturating_sub(1)) != Some(&Output::Skip))
    }

    /// Activates the TC input, which ends a transfer. It has no effect outside of the execution phase (okuyam2y,
    /// pull request 201). Between two sectors, it is taken to end the command only after the next one, which a write
    /// then fills with zeros.
    pub fn terminal_count(&mut self) {
        if let Phase::Execution(execution) = &mut self.phase {
            execution.has_ended = true;
        }
    }

    /// Reads the data register (A0 high).
    pub fn read_data(&mut self) -> u8 {
        let value = self.data;
        self.serve_request();
        value
    }

    /// Writes the data register (A0 high), which only takes the value while the controller waits for a byte.
    pub fn write_data(&mut self, value: u8) {
        if self.status & (msr::RQM | msr::DIO) == msr::RQM {
            self.data = value;
        }
        self.serve_request();
    }

    /// Goes on after an access to the data register if RQM asked for it. The direction of the access does not matter: a
    /// read while the controller waits for a byte gives it the last value of the register, and a write while it holds a
    /// byte of a result drops this byte (roudoudou, episode 1).
    fn serve_request(&mut self) {
        self.int = false;
        if self.status & msr::RQM == 0 {
            return;
        }
        match &mut self.phase {
            Phase::Command(bytes) => {
                bytes.push(self.data);
                let command = Command::decode(bytes[0]);
                self.busy = match bytes.len() {
                    1 => command.first_delay(),
                    2 if command == Command::SenseDriveStatus => delay::DRIVE_STATUS,
                    2 if command != Command::Specify => delay::UNIT,
                    _ => delay::BYTE,
                };
                self.status = msr::CB;
            }
            Phase::Execution(execution) => {
                execution.is_waiting = false;
                self.status &= !msr::RQM;
            }
            Phase::Result(bytes, index) => {
                // The first byte of Sense Interrupt Status reports its drive, whose bit in the main status register
                // only falls then (roudoudou, episode 1).
                if bytes.len() == 2 && *index == 0 {
                    let drive = &mut self.drive_states[usize::from(bytes[0] & 0b11)];
                    drive.has_interrupt = false;
                    drive.is_seeking = false;
                }
                *index += 1;
                if *index == bytes.len() {
                    self.phase = Phase::Command(Vec::new());
                    self.status = 0;
                } else {
                    self.status = msr::CB | msr::DIO;
                }
                self.busy = delay::BYTE;
            }
        }
    }

    /// Advances the controller by a period of its clock.
    pub fn tick(&mut self, drives: &mut impl DriveSet) {
        self.timer = (self.timer + 1) % CYCLE;
        self.is_cycle_due |= self.timer == 0;

        if self.is_polling() {
            self.polling += 1;
            if self.polling % POLL_WINDOW == 0 {
                self.poll_drive((self.polling / POLL_WINDOW) as u8, drives);
            }
        } else if self.busy > 0 {
            self.busy -= 1;
            if self.busy == 0 {
                self.continue_phase(drives);
            }
        } else if matches!(self.phase, Phase::Execution(_)) {
            self.execute(drives);
        } else if self.is_cycle_due {
            self.count_cycle(drives);
        }
    }

    /// Returns whether the controller polls the units 0 to 2. It is done with unit 3 at the beginning of its window.
    fn is_polling(&self) -> bool {
        self.polling < 3 * POLL_WINDOW
    }

    /// Counts a cycle between two commands, or while the result of a command that reads or writes waits for the
    /// processor (microcode): towards the head unload time, and once it is over for a polling of the drives.
    ///
    /// The controller does not poll the drives during the head unload time, so that a change of READY is only reported
    /// afterwards (Intel, 82077 data sheet, 1988, p. 7-57, whose polling is that of the 8272A).
    fn count_cycle(&mut self, drives: &mut impl DriveSet) {
        let can_poll = match &self.phase {
            Phase::Command(bytes) if bytes.is_empty() => true,
            Phase::Result(bytes, _) if bytes.len() == 7 => false,
            _ => return,
        };
        self.is_cycle_due = false;
        if can_poll && self.unload_cycles == 0 {
            self.polling = 0;
            return self.poll_drive(0, drives);
        }
        // If the time was over before the processor read the whole result, the count goes on from 255, and the drives
        // are only polled again after as many cycles (microcode).
        self.unload_cycles = self.unload_cycles.wrapping_sub(1);
        if self.unload_cycles == 0 {
            self.is_head_loaded = false;
        }
    }

    /// Goes on with the command or result phase once the controller is done with the last byte.
    fn continue_phase(&mut self, drives: &mut impl DriveSet) {
        match &self.phase {
            Phase::Command(bytes) if bytes.is_empty() => self.status = msr::RQM,
            Phase::Command(bytes) => {
                let command = Command::decode(bytes[0]);
                // The second byte selects a unit, and the head unloads if it is another one than before (microcode).
                // NEC says that the head unload time is valuable to copy a disk from one drive to another (1982,
                // p. 470), but this can only concern subsequent reads from the same drive.
                if bytes.len() == 2 && command != Command::Specify {
                    let unit = bytes[1] & 0b11;
                    self.is_head_loaded &= unit == self.unit;
                    self.unit = unit;
                }
                if bytes.len() < command.length() {
                    self.status = msr::RQM | msr::CB;
                } else {
                    let bytes = bytes.clone();
                    self.start(command, &bytes, drives);
                }
            }
            Phase::Result(..) if self.status & msr::DIO == 0 => {
                self.status |= msr::DIO;
                self.busy = delay::TRANSITION;
            }
            Phase::Result(bytes, index) => {
                self.data = bytes[*index];
                self.status |= msr::RQM;
                // The results of the commands that read or write tracks, of 7 bytes, begin with an interrupt.
                self.int |= bytes.len() == 7 && *index == 0;
            }
            Phase::Execution(_) => {}
        }
    }

    /// Starts the result phase with the given bytes.
    fn result(&mut self, bytes: Vec<u8>) {
        self.phase = Phase::Result(bytes, 0);
        self.status = msr::DIO | msr::CB;
        self.busy = delay::TRANSITION;
    }

    /// Starts a command once all of its bytes are received.
    fn start(&mut self, command: Command, bytes: &[u8], drives: &mut impl DriveSet) {
        match command {
            Command::Invalid => {
                // The head unloads. The lower 5 bits of the code are left in the register that counts its unload time,
                // so that the drives are only polled again after as many cycles (microcode).
                self.is_head_loaded = false;
                self.unload_cycles = bytes[0] & 0x1F;
                self.result(vec![st0::INVALID]);
            }
            Command::Specify => {
                self.step_rate = bytes[1] >> 4;
                self.head_unload = bytes[1] & 0x0F;
                self.head_load = bytes[2] >> 1;
                self.is_non_dma = bytes[2] & 1 != 0;
                self.phase = Phase::Command(Vec::new());
                self.status = msr::RQM;
            }
            Command::SenseDriveStatus => {
                let signals = [
                    (st3::WP, drives.is_write_protected(self.unit)),
                    (st3::RY, drives.is_ready(self.unit)),
                    (st3::T0, drives.is_track_0(self.unit)),
                    (st3::TS, drives.is_two_sided(self.unit)),
                ];
                let st3 =
                    signals.iter().filter(|(_, is_set)| *is_set).fold(0, |st3, (bit, _)| st3 | bit);
                self.result(vec![st3 | bytes[1] & 0b111]);
            }
            Command::SenseInterruptStatus => {
                // The drives are reported one at a time, from the first one (roudoudou, episode 1). Without any, the
                // command is invalid (1982, p. 474).
                let pending =
                    self.drive_states.iter().zip(0..).find(|(drive, _)| drive.has_interrupt);
                let result = pending.map(|(drive, unit)| {
                    let cause = match (drive.is_seeking, drive.is_recalibrating) {
                        (false, _) => st0::READY_CHANGE,
                        (true, false) => st0::SE,
                        // The drive has not reached track 0.
                        (true, true) => st0::ABNORMAL | st0::SE | st0::EC,
                    };
                    let not_ready = if drive.is_ready { 0 } else { st0::ABNORMAL | st0::NR };
                    vec![cause | not_ready | unit, drive.cylinder]
                });
                self.result(result.unwrap_or(vec![st0::INVALID]));
            }
            Command::Seek => self.start_seek(Some(bytes[2]), drives),
            Command::Recalibrate => self.start_seek(None, drives),
            _ => self.start_execution(command, bytes, drives),
        }
    }

    /// Returns the register that holds the target of the seek of the selected unit, or the number of step pulses that
    /// are left for its recalibration.
    ///
    /// The controller has no registers for this alone, and takes C, H, N and EOT for units 0 to 3 (microcode). A
    /// command that sets them thus redirects a seek that has not ended. NEC allows no other command than Seek while a
    /// drive steps (1984, p. 6-12).
    fn target(&mut self) -> &mut u8 {
        match self.unit {
            0 => &mut self.id[0],
            1 => &mut self.id[1],
            2 => &mut self.id[3],
            _ => &mut self.parameters[0],
        }
    }

    /// Starts a seek of the selected unit to a cylinder, or a recalibration without one.
    ///
    /// It takes the place of an interrupt that the drive had pending, and of the change of READY that the polling would
    /// report next. Kevin Thacker found that a seek right after the motor started only reported its end (`fdc_gen`,
    /// ready_change), and the firmware of the PC-8031-2W only works if the change is not reported while the seek runs:
    /// it waits for an interrupt with HALT after Recalibrate, then expects the end of the seek from Sense Interrupt
    /// Status (01CC).
    fn start_seek(&mut self, target: Option<u8>, drives: &impl DriveSet) {
        self.phase = Phase::Command(Vec::new());
        self.status = msr::RQM | msr::CB;
        self.busy = delay::SEEK;
        *self.target() = target.unwrap_or(RECALIBRATE_STEPS);
        // R takes the bit of the drive in the main status register (microcode).
        self.id[2] = 1 << self.unit;
        let is_ready = drives.is_ready(self.unit);
        let drive = &mut self.drive_states[usize::from(self.unit)];
        let has_steps = target != Some(drive.cylinder);
        *drive = DriveState {
            // Recalibrate leaves the present cylinder number at 0, which it reports even when it fails (roudoudou,
            // episode 2).
            cylinder: if target.is_some() { drive.cylinder } else { 0 },
            is_ready,
            // A drive that is not ready ends the command at once (Kevin Thacker, `fdc_seek`, seek_nr). So does a seek
            // without steps to make (AP-116, p. 2-150).
            has_interrupt: !is_ready || !has_steps,
            is_seeking: true,
            is_recalibrating: is_ready && target.is_none(),
            // The first step pulse comes in the next window of the unit. The step rate only separates the pulses (NEC,
            // Application Note 8, fig. 10).
            countdown: 1,
        };
        self.int = drive.has_interrupt;
        // The head unloads at once, except for a seek without steps to make (microcode), so that the next command that
        // reads or writes waits for the head load time again (NEC, Application Note 10, p. 7 and 8). This matches a
        // PC-8801FH, where such a command takes 47 to 51 ms longer after a seek of 1 or 2 cylinders (okuyam2y, pull
        // request 213, who attributes it to the drive), since its firmware sets a head load time of 12 units of 4 ms
        // (pull request 209).
        if !is_ready || has_steps {
            self.is_head_loaded = false;
            self.unload_cycles = 0;
        }
    }

    /// Polls a drive at the beginning of its window: reports a change of its READY signal, or advances its seek.
    fn poll_drive(&mut self, unit: u8, drives: &mut impl DriveSet) {
        self.unit = unit;
        let is_ready = drives.is_ready(unit);
        let drive = &mut self.drive_states[usize::from(unit)];
        if !drive.is_seeking {
            // A drive has a single pending interrupt, with its latest state (Kevin Thacker, `fdc_poweron`, pcn_po).
            if is_ready == drive.is_ready {
                return;
            }
            drive.is_ready = is_ready;
        } else if !drive.has_interrupt {
            drive.countdown -= 1;
            if drive.countdown > 0 || self.step(drives) {
                return;
            }
        }
        // Once a seek has ended, READY is not sampled until the end is reported (Kevin Thacker, `fdc_seek`,
        // seek_rc_after; microcode).
        self.drive_states[usize::from(unit)].has_interrupt = true;
        self.int = true;
    }

    /// Sends the next step pulse of a seek of the selected unit. Returns whether there is one, as the seek has ended
    /// otherwise.
    fn step(&mut self, drives: &mut impl DriveSet) -> bool {
        let unit = self.unit;
        let target = *self.target();
        let drive = &mut self.drive_states[usize::from(unit)];
        drive.countdown = 16;
        // A drive that stops being ready ends the seek, with EC for a recalibration only, and the polling does not
        // report it again (Kevin Thacker, `fdc_seek`, seek_rc and recal_rc).
        if !drives.is_ready(unit) {
            drive.is_ready = false;
            return false;
        }
        let is_inward = !drive.is_recalibrating && target > drive.cylinder;
        if drive.is_recalibrating {
            if drives.is_track_0(unit) {
                drive.is_recalibrating = false;
                return false;
            }
            // The count goes on to FF when the command gives up (microcode).
            *self.target() = target.wrapping_sub(1);
            if target == 0 {
                return false;
            }
        } else if target == drive.cylinder {
            return false;
        } else if is_inward {
            drive.cylinder += 1;
        } else {
            drive.cylinder -= 1;
        }

        // The time until the next step pulse, or from the last one to the end of the seek: 1 cycle for a step rate of F
        // to 16 for 0. A seek of 20 cylinders lasts 20 times as long at every step rate (Kevin Thacker, `fdc_seek`,
        // specify_srt), and one of 5 cylinders lasts 30 ms with steps of 6 ms (okuyam2y, pull request 154).
        self.drive_states[usize::from(unit)].countdown -= self.step_rate;
        drives.step(unit, is_inward);
        true
    }
}
