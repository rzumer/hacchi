//! NEC's mini disk units with a processor, which connect to the PC-8001 through an expansion unit such as the PC-8033,
//! and directly to the PC-8001mkII and the PC-8801.
//!
//! The models differ by their drives (see [`Model`]) and by their firmware, whose byte at 07EF is FF on the PC-8031,
//! and EF on the PC-8031-2W and the PC-80S31 (PC-Techknow 8801mkII, p. 403). No dump of the firmware of the Japanese
//! single-sided models is known. That of the American PC-8031BE-1W (<https://gitlab.com/retroabandon/pc8001-re>), which
//! also has FF there, is not the same program as that of the PC-8031-2W. It only has the first 17 of its commands, and
//! specifies 32 ms per step and a head load time of 76 ms (00B4) instead of 26 and 48 ms (0160), so that a single-sided
//! unit seeks too fast with the firmware of the PC-8031-2W. The addresses given below are those of the latter.
//!
//! The PC-8031-2W has the same board as the PC-8031 (I/O, September 1985, p. 194), with a µPD780C-1, a µPD765AC, a
//! µPD8255AC-5, its firmware in a 2716 of 2 KB at IC25, and a crystal of 16 MHz (photograph of a PC-8031-2W on the
//! Internet Archive, item `pc-8031-2w-bios`).
//!
//! This module follows the schematic of the PC-8031-2W in 山内, PC-8801ディスクN88-BASIC解析マニュアル, 1983 (p. 264-267), and the
//! other models are taken to work alike, except where noted. The PC-80S31 is a compact version of it, with a custom IC
//! (p. 264). The schematic was traced by the publisher and has errors, so what it shows is compared below with the
//! firmware and with the built-in disk subsystem of the PC-8801mkII, "the same system" as the PC-80S31, of which 平松,
//! 八木, PC-Techknow 8801mkII, 1985, has another traced schematic (p. 163 and 322-324):
//! - The firmware is at 0000-07FF, and 16 KB of RAM at 4000-7FFF. The address is fully decoded, so nothing answers
//!   anywhere else (山内, p. 265; PC-Techknow 8801mkII, p. 164).
//! - Ports F6 and F7 are the printer port, and F7 also sets the window of the data separator. F8 controls the motors of
//!   the drives and write precompensation, FA and FB are the status and data registers of the µPD765A, and FC to FF are
//!   the 8255 that talks to the host (山内, p. 267; PC-Techknow 8801mkII, p. 342).
//! - The processor and the disk controller both run at 4 MHz, a quarter of the crystal (山内, p. 267). NEC's data sheet
//!   requires this frequency for drives of 5¼ inch (1982 Microcomputer Catalog, p. 462).
//! - A flip-flop adds a WAIT state to each M1 cycle of the processor (山内, p. 265). On the PC-8801mkII, the gate array
//!   GF-4 (B6101) is connected to WAIT and to M1 (PC-Techknow 8801mkII, p. 322), and the PC-80S31K has the same gate
//!   array (electrelic.com, nodes 312 and 324). Neither source shows how many WAIT states it adds, but okuyam2y
//!   measured one per opcode fetch on the disk subsystem of a PC-8801FH. All the models are therefore taken to have
//!   one, although that of a PC-8801MA was measured to have none (MiSTer-devel/PC88_MiSTer, pull requests 207, 212 and
//!   245). The idle loop of the firmware at 00CC, of 2^24 iterations of 48 clock cycles, then lasts 201 seconds, which
//!   agrees with PC-Techknow 8801mkII, where the motors stop if no command comes for 3 minutes or more (p. 396). The
//!   firmware also waits for 1.97 seconds after it starts the motors (00F7), rather than 1.70, and NEC gives about 2
//!   (PC-8031B/32B Mini Disk Unit Reference Manual, p. 11).
//! - An interrupt acknowledge cycle reads 7F, because an open collector inverter pulls D7 low while resistors pull the
//!   other data lines of the processor up, both on the PC-8031-2W (山内, p. 265) and on the PC-8801mkII (PC-Techknow
//!   8801mkII, p. 322). The firmware never selects an interrupt mode, so the processor stays in mode 0 and executes
//!   this byte, LD A, A. Since it has no effect, the firmware can wait for each byte of the disk controller with EI and
//!   HALT.
//! - Reading port F8 pulses the TC input of the disk controller, and drives nothing on the data bus (山内, p. 267). The
//!   firmware reads that port after the last byte of each transfer (0332 and 03C2), and never uses the value.
//! - The READY input of the disk controller is always active (山内, p. 267), so that a unit without a drive only fails
//!   with Equipment Check after 77 step pulses, which take 2 seconds at the 26 ms per step that the firmware of the
//!   PC-8031-2W specifies. When the host initializes the unit with command 00 (015D), the firmware recalibrates each
//!   unit in turn and seeks it to cylinder 10 and back, until a unit fails to recalibrate.
//!
//! Port F8 is a latch of 4 bits, a 74LS175 that reset clears (山内, p. 267; PC-Techknow 8801mkII, p. 324). On the
//! PC-8801mkII, its first three bits turn on the motors of drives 0, 1 and 2, and the second also that of drive 3. The
//! fourth enables write precompensation, which writes some of the pulses of the inner cylinders 250 ns early or late, a
//! period of a clock of 4 MHz (山内, p. 267), so that they read back in place. The schematic of the PC-8031-2W gives the
//! fourth bit to the motor of drive 3 instead, and nothing disables precompensation there. But the firmware rewrites
//! that bit on every seek, of any drive: 0F from cylinder 30 on, and 07 below (06C9). With one motor per bit, it would
//! stop the motor of drive 3 whenever the firmware seeks to a lower cylinder, and so the PC-8031 family is taken to be
//! wired as the PC-8801mkII is. PC-Techknow 8801mkII gives the bit both functions in its table of ports, where 07
//! enables precompensation on tracks 0 to 19, and 0F disables it on tracks 20 to 39 (p. 342). This contradicts the
//! firmware as well as flux dumps of disks of the PC-8801: on 19 of 51, pulses are shifted from cylinder 30 on, by
//! about 250 ns, and not below. When a command finds the motors stopped, the firmware writes 05 before FF (00F7), so
//! that the first drive of each unit starts before the second.
//!
//! A 74LS155 decodes the unit select outputs of the disk controller into the DRIVE SEL signal of each drive, whatever
//! the state of the other outputs (山内, p. 267; PC-Techknow 8801mkII, p. 324), so that the polling of the drives selects
//! each of them in turn. The access lamp of a drive is lit while it is selected (TEAC, FD-50 Series Floppy Disk Drives,
//! p. 15). NEC's manual describes the lamps accordingly: in standby, those of drives 1 to 3 have about 20% of their
//! full brightness and that of drive 4 about 80%, and during an access, that of the drive has its full brightness and
//! the others are off (PC-8031B/32B Mini Disk Unit Reference Manual, p. 6). Enri says the same of the PC-80S31, with
//! drive 4 near 100% in standby (cmpslv2.starfree.jp), and all the models are taken to be alike.
//!
//! The polling of the controller selects units 0 to 2 for 1.5% of the time each, and unit 3 for 95.6%. The levels of
//! the manual must be judged by eye rather than parts of the time, since they add up to more than 100%, and 1.5% of the
//! light looks brighter than that: an sRGB display shows it at 13% of its scale. With the windows of the polling that
//! Intel gives instead ([`crate::fdc`]), the lamp of drive 4 would only give twice as much light as the others.
//!
//! The cable to the PC-8001 has the 24 lines of ports A, B and C of the 8255, and RESET on pin 34 (山内, p. 267;
//! electrelic.com, node 330, after 坂本, 玉川, 山内, フロッピディスク活用ハンドブック PC-80S31, 1983). Like the power-on circuit of the unit,
//! RESET resets the processor, the disk controller, the 8255 and the latches of ports F6 and F8 (山内, p. 267). NEC's
//! manual says accordingly that resetting the PC-8001 frees a unit that waits forever for a drive without a disk
//! (PC-8031B/32B Mini Disk Unit Reference Manual, p. 34), and the firmware relies on it as well. The other lines float
//! high while the PC-8001 is reset, which looks like the start of a command, and a unit that kept running could be left
//! with its DAC line active. N-BASIC would then not find it.
//!
//! The firmware of the PC-80S31 differs from that of the PC-8031-2W by 42 bytes, most of them in two routines at 07C6
//! and 07D6 that PC-Techknow 8801mkII calls patches for the PC-80S31 and the PC-8801mkII (p. 403):
//! - The drives step every 6 ms instead of 26 ms (0161).
//! - Before it reads, writes or formats, the firmware waits for the drive to be ready once the seek is over (07D6), for
//!   as long as it takes.
//! - After it writes or formats a track, it waits for 1 ms (07C6).
//! - When the host initializes the unit, each drive returns from cylinder 10 with Recalibrate instead of Seek (0183).
//!
//! The board also has a printer port, which the PC-80S31 and the PC-8801mkII lack (PC-Techknow 8801mkII, p. 342).
//! PC-8001マシン語活用ハンドブック describes it on the PC-8031 as the middle connector at the back, with the same pins as the
//! printer connector of the PC-8001, which NEC's manual calls unused and for which NEC provided no software (p. 227).
//! Its circuit is that of the PC-8001 as well (山内, p. 267; PC-8001 schematics, p. 4):
//! - Writing port F7 sets the data lines of the printer. Its lower 4 bits also set the window of the data separator.
//! - Writing port F6 sets /PSTB, the strobe signal, to the level of bit 0. PC-Techknow 8801mkII says that it takes the
//!   level of BUSY instead, whatever the data (p. 342). On the schematic, the input of the flip-flop is on the output
//!   side of the buffer of BUSY, which is bit 0 of the data bus, and only has the level of BUSY while port F7 is read.
//! - Reading port F7 gives BUSY on bit 0. Bit 1 is a flip-flop that /PSTB sets and that ACK clears, so that it is set
//!   until the printer acknowledges the data. Nothing drives the other bits. The PC-80S31 is taken to drive none, like
//!   the disk subsystem of a PC-8801FH, where port F7 reads FF (MiSTer-devel/PC88_MiSTer, pull request 143).
//! - A reset makes /PSTB inactive. It is taken to clear the other flip-flop too, as on the PC-8001. The schematic
//!   connects both the preset and the clear input of that flip-flop to /PSTB, which must be an error, since its state
//!   would be undefined after each strobe.
//!
//! # Data separator
//!
//! The data separator tells the disk controller in which cell each pulse from the drive falls. On the PC-8031-2W, it is
//! a counter of 4 bits that each pulse sets to the value of port F7, and the next cell begins when it overflows (山内,
//! p. 267). A cell lasts 16 periods of its clock, which is 8 MHz in MFM. With a value of N, a pulse can therefore come
//! up to N - 1 periods early or 16 - N periods late.
//!
//! The firmware starts every drive at 8, and retries a sector that it failed to read with other values on both sides
//! of it: 6, 0A, 4, 0C, 7, 9, 5 and 0B (table at 07F0). It sets the value of the drive before each read or write
//! (035B), so that only a program that replaces it in the unit can read with any other.
//!
//! The schematic connects the 4 bits in the reverse order, which must be an error: 8 would become 1, which leaves no
//! margin for early pulses. A simulation of the circuit reads 48399 of the 48461 sectors that hacchi reads in flux
//! dumps of 51 disks of the PC-8801 with a value of 8, and none with 0 or 1.
//!
//! Disks hold cells without the exact times of their pulses, so that every value reads them but 0 and 1. This is not
//! enough for the copy protection of a disk of the PC-8801, on which some pulses are 0.37 µs early and late in turn.
//! Its program retries with the next values, and expects that one of them gives other data.

use crate::clock::{self, Clocked, Duration};
use crate::cpu::io::{Outputs, PinSet};
use crate::cpu::{Z80Variant, Z80};
use crate::disk::{Density, Drive, TrackByte};
use crate::fdc::{DriveSet, Upd765a};
use crate::ppi::{Access, Port, I8255};
use crate::printer::Pc8023;
use std::collections::VecDeque;
use std::{fmt, mem};

/// The size of the firmware.
pub const ROM_SIZE: usize = 0x800;
/// The size and the address of the RAM.
const RAM_SIZE: usize = 0x4000;
const RAM_ADDRESS: u16 = 0x4000;
/// The value read when nothing drives the data bus. The only pull-up resistors are on the processor's side of the bus
/// buffers (山内, p. 265), which are taken to read their open inputs as high, as TTL inputs do. The disk subsystem of a
/// PC-8801FH also reads FF from unused ports and addresses (MiSTer-devel/PC88_MiSTer, pull requests 119 and 143).
const FLOATING_BUS: u8 = 0xFF;
/// The instruction that the processor reads when it acknowledges an interrupt: LD A, A.
const INTERRUPT_INSTRUCTION: u8 = 0x7F;
/// The frequency of the clock of the processor and of the disk controller.
pub const CLOCK_FREQUENCY: u64 = 4_000_000;
/// The largest number of drives, which the firmware selects by their unit number on the disk controller.
pub const MAX_DRIVES: usize = 4;
/// The largest number of step pulses that the unit holds for [`Pc8031::take_step_pulses`]. Once it is reached, the
/// oldest one is discarded for every new one.
const MAX_STEP_PULSES: usize = 1024;

/// The models of the unit, which differ by their drives (NEC catalogues of the PC-8031-1V, December 1981, and of the
/// PC-8031-1W and PC-8031-2W, June 1982; PC-8031B/32B Mini Disk Unit Reference Manual).
/// Each can take more drives from another unit or from a drive that is fitted inside it, which the firmware selects
/// after its own (PC-8001mkII User's Manual, table 8.2, p. 8-5).
#[allow(non_camel_case_types, reason = "these are NEC's part numbers")]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub enum Model {
    /// Two drives of 35 tracks on one side. The PC-8032 adds two more.
    Pc8031,
    /// One drive of 35 tracks on one side. The PC-8031-FD1 adds one more.
    Pc8031_1V,
    /// Two drives of 35 tracks on one side. The PC-8032-1W adds two more.
    Pc8031_1W,
    /// Two drives of 40 cylinders on two sides. The PC-8032-2W adds two more.
    #[default]
    Pc8031_2W,
    /// Two drives of 40 cylinders on two sides, without a printer port. The PC-80S32 adds two more.
    Pc80S31,
}

impl Model {
    pub const ALL: [Self; 5] =
        [Self::Pc8031, Self::Pc8031_1V, Self::Pc8031_1W, Self::Pc8031_2W, Self::Pc80S31];

    /// Returns the name of what adds drives to the unit.
    pub fn expansion_name(self) -> &'static str {
        match self {
            Self::Pc8031 => "PC-8032",
            Self::Pc8031_1V => "PC-8031-FD1",
            Self::Pc8031_1W => "PC-8032-1W",
            Self::Pc8031_2W => "PC-8032-2W",
            Self::Pc80S31 => "PC-80S32",
        }
    }

    /// Returns the number of drives, with or without the expansion.
    pub fn drives(self, has_expansion: bool) -> usize {
        match (self, has_expansion) {
            (Self::Pc8031_1V, false) => 1,
            (Self::Pc8031_1V, true) | (_, false) => 2,
            (_, true) => 4,
        }
    }

    /// Returns the number of heads of each drive.
    pub fn heads(self) -> u8 {
        match self {
            Self::Pc8031_2W | Self::Pc80S31 => 2,
            _ => 1,
        }
    }
}

impl fmt::Display for Model {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(match self {
            Self::Pc8031 => "PC-8031",
            Self::Pc8031_1V => "PC-8031-1V",
            Self::Pc8031_1W => "PC-8031-1W",
            Self::Pc8031_2W => "PC-8031-2W",
            Self::Pc80S31 => "PC-80S31",
        })
    }
}

/// The bit of port F8 that turns on the motor of each drive. The second and the fourth drive share one. Bit 3 enables
/// write precompensation, which has no effect here, since disk images do not give the exact times of pulses.
const MOTORS: [u8; MAX_DRIVES] = [0x01, 0x02, 0x04, 0x02];

/// The I/O ports. The board decodes A0 to A7, except A0 for port F8, which is therefore also port F9 (山内, p. 267).
mod port {
    pub const PRINTER_STROBE: u8 = 0xF6;
    pub const PRINTER: u8 = 0xF7;
    pub const DRIVE_CONTROL: u8 = 0xF8;
    pub const FDC_STATUS: u8 = 0xFA;
    pub const FDC_DATA: u8 = 0xFB;
    pub const PPI: u8 = 0xFC;
}

/// The lowest value of port F7 with which the data separator accepts pulses that come early.
const MIN_WINDOW: u8 = 2;

/// A step pulse that a drive received, which moves its head by a cylinder and makes most of the noise of the drive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct StepPulse {
    /// The index of the drive, the first one being 0.
    pub drive: usize,
    /// Whether the head moves towards the center of the disk.
    pub is_inward: bool,
    /// The time between the previous call of [`Pc8031::take_step_pulses`] and the pulse.
    pub time: Duration,
}

/// The drives as the disk controller sees them. Each one is selected by its unit number, and turns while the
/// firmware has its motor on.
#[derive(Clone, Debug)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
struct UnitDrives {
    /// The model of the unit, which decides how the drives are wired.
    model: Model,
    units: Vec<Drive>,
    /// The value of the data separator, from the lower 4 bits of port F7.
    window: u8,
    /// The time and the step pulses since [`Pc8031::take_step_pulses`] was last called.
    time: Duration,
    step_pulses: VecDeque<StepPulse>,
}

impl UnitDrives {
    fn get(&self, unit: u8) -> Option<&Drive> {
        self.units.get(usize::from(unit))
    }
}

impl DriveSet for UnitDrives {
    /// The READY input of the disk controller is tied high, with its DACK input, so that every drive looks ready, and
    /// the READY outputs of the drives are not connected to it (山内, p. 267; PC-Techknow 8801mkII, p. 324). A drive
    /// without a disk gives no index pulses, so that a command that reads from it waits until one is inserted.
    fn is_ready(&self, _unit: u8) -> bool {
        true
    }
    fn index(&self, unit: u8) -> bool {
        self.get(unit).is_some_and(Drive::index)
    }
    fn is_track_0(&self, unit: u8) -> bool {
        self.get(unit).is_some_and(Drive::is_track_0)
    }
    fn is_write_protected(&self, unit: u8) -> bool {
        self.get(unit).is_some_and(Drive::is_write_protected)
    }
    /// On the board of the PC-8031-2W, the two-sided input of the disk controller is not connected to the drives.
    /// Jumper JP2 activates it for all of them, and is open on the schematic (山内, p. 267) as well as on the photograph
    /// of the board (`pc-8031-2w-bios`). The single-sided models have the same board. The PC-80S31 is taken to be wired
    /// as the PC-8801mkII, where the input is the READY output of the drives, on pin 34 of their connectors
    /// (PC-Techknow 8801mkII, p. 324), since its firmware waits for this input (07D6).
    fn is_two_sided(&self, unit: u8) -> bool {
        self.model == Model::Pc80S31 && self.get(unit).is_some_and(Drive::is_ready)
    }
    fn step(&mut self, unit: u8, is_inward: bool) {
        let index = usize::from(unit);
        if let Some(drive) = self.units.get_mut(index) {
            drive.step(is_inward);
            if self.step_pulses.len() == MAX_STEP_PULSES {
                self.step_pulses.pop_front();
            }
            self.step_pulses.push_back(StepPulse { drive: index, is_inward, time: self.time });
        }
    }
    fn position(&self, unit: u8, head: u8) -> Option<usize> {
        self.get(unit).and_then(|drive| drive.position(head))
    }
    fn read(&self, unit: u8, head: u8, density: Density) -> Option<TrackByte> {
        if self.window < MIN_WINDOW {
            return None;
        }
        self.get(unit).and_then(|drive| drive.read(head, density))
    }
    fn write(&mut self, unit: u8, head: u8, density: Density, byte: TrackByte) {
        if let Some(drive) = self.units.get_mut(usize::from(unit)) {
            drive.write(head, density, byte);
        }
    }
}

/// A unit of the PC-8031 family, which runs the given firmware.
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Pc8031 {
    /// Whether the unit has the drives of its expansion.
    has_expansion: bool,
    cpu: Z80,
    /// The firmware.
    #[cfg_attr(feature = "state", serde(skip))]
    rom: Vec<u8>,
    /// The RAM, whose content at power-on is unknown and is taken as 0. On a PC-8801FH, 00 and FF alternate
    /// (MiSTer-devel/PC88_MiSTer, pull request 119).
    ram: Vec<u8>,
    ppi: I8255,
    fdc: Upd765a,
    drives: UnitDrives,
    /// The number of clock cycles for which the lamp of each drive was lit since [`Self::take_lamp_levels`] was last
    /// called. It is lit while the disk controller selects the drive.
    lit_cycles: [u64; MAX_DRIVES],
    /// The latch of port F7, which drives the data lines of the printer.
    printer_data: u8,
    /// The flip-flop that drives /PSTB, set when the signal is active.
    is_printer_strobe_active: bool,
    /// Whether data was sent to the printer, and it has yet to acknowledge it.
    is_printer_waiting: bool,
    printer: Option<Pc8023>,
    previous: Outputs,
}

impl Pc8031 {
    /// Returns a unit of the given model that was just powered on, with the given firmware and no disks.
    pub fn new(rom: &[u8; ROM_SIZE], model: Model, has_expansion: bool) -> Self {
        let mut cpu = Z80::default();
        cpu.variant = Z80Variant::NEC;
        cpu.power_on();
        let units = (0..model.drives(has_expansion))
            .map(|_| Drive::new(CLOCK_FREQUENCY, model.heads()))
            .collect();
        Self {
            has_expansion,
            cpu,
            rom: rom.to_vec(),
            ram: vec![0; RAM_SIZE],
            ppi: I8255::default(),
            fdc: Upd765a::default(),
            drives: UnitDrives { model, units, window: 0, time: 0, step_pulses: VecDeque::new() },
            lit_cycles: [0; MAX_DRIVES],
            printer_data: 0,
            is_printer_strobe_active: false,
            is_printer_waiting: false,
            printer: None,
            previous: Outputs::default(),
        }
    }

    pub fn model(&self) -> Model {
        self.drives.model
    }

    pub fn has_expansion(&self) -> bool {
        self.has_expansion
    }

    /// Returns the number of drives.
    pub fn drive_count(&self) -> usize {
        self.drives.units.len()
    }

    /// Returns the drive with the given index, the first one being 0, if the unit has it.
    pub fn drive(&mut self, index: usize) -> Option<&mut Drive> {
        self.drives.units.get_mut(index)
    }

    /// Returns how much light the lamp of each drive gave since the last call, from 0 to 1, and starts to measure it
    /// again. This is the fraction of the time for which the lamp was lit, since the polling of the drives turns it on
    /// and off faster than the eye can see. It is 0 for all of them if no time has passed.
    pub fn take_lamp_levels(&mut self) -> [f32; MAX_DRIVES] {
        let cycles = mem::take(&mut self.lit_cycles);
        // One of the units is selected at any time.
        let total = cycles.iter().sum::<u64>().max(1);
        cycles.map(|count| (count as f64 / total as f64) as f32)
    }

    /// Removes and returns the step pulses that the drives received since the last call, from the oldest to the newest.
    pub fn take_step_pulses(&mut self) -> Vec<StepPulse> {
        self.drives.time = 0;
        self.drives.step_pulses.drain(..).collect()
    }

    /// Connects a printer to the printer port, which the PC-80S31 lacks.
    pub fn connect_printer(&mut self, printer: Pc8023) {
        self.printer = Some(printer);
    }

    /// Disconnects the printer, if any, and returns it with what it has yet to print.
    pub fn disconnect_printer(&mut self) -> Option<Pc8023> {
        self.printer.take().map(Pc8023::unplugged)
    }

    /// Returns the printer, if one is connected, in order to take what it has printed and to press its switches.
    pub fn printer(&mut self) -> Option<&mut Pc8023> {
        self.printer.as_mut()
    }

    /// Returns the processor.
    pub fn cpu(&self) -> &Z80 {
        &self.cpu
    }

    /// Returns the firmware.
    pub fn rom(&self) -> &[u8] {
        &self.rom
    }

    /// Sets the firmware, which saved states do not hold.
    #[cfg(feature = "state")]
    pub(crate) fn set_rom(&mut self, rom: &[u8]) {
        self.rom = rom.to_vec();
    }

    /// Returns the levels of the pins of the 8255 on the cable to the host, with the pins that it does not drive pulled
    /// up.
    pub fn cable_outputs(&self, port: Port) -> u8 {
        self.ppi.outputs(port).pulled_up()
    }

    /// Sets the levels that the host drives on the pins of the 8255.
    pub fn set_cable_inputs(&mut self, port: Port, levels: u8) {
        self.ppi.set_inputs(port, levels);
    }

    /// Sets the state of the RESET line of the cable, which resets the unit for as long as it is active.
    pub fn set_reset(&mut self, is_active: bool) {
        self.cpu.pins.reset.set(is_active);
    }

    /// Advances the board after an edge of the clock, which the processor has gone through.
    fn board_edge(&mut self, pins: &PinSet) {
        // The disk controller and the drives run on the same clock as the processor.
        if pins.clk.get() {
            self.fdc.tick(&mut self.drives);
            self.lit_cycles[usize::from(self.fdc.unit_select())] += 1;
            for drive in &mut self.drives.units {
                drive.tick();
            }
            self.drives.time += 2 * Self::PERIOD;
        } else {
            // The flip-flop that drives WAIT (IC31; 山内, p. 265) is set by M1 on a falling edge, and clears itself on
            // the next one. The processor samples WAIT on the same edges, before it changes.
            pins.wait.set(pins.m1.get() && !pins.wait.get());
        }

        if let Some(printer) = &mut self.printer {
            let was_acknowledging = printer.is_acknowledging();
            printer.advance(Self::PERIOD, self.printer_data, self.is_printer_strobe_active);
            if printer.is_acknowledging() && !was_acknowledging {
                self.is_printer_waiting = false;
            }
        }
        // The strobe is connected to the preset input of the flip-flop, which has priority over its clock.
        self.is_printer_waiting |= self.is_printer_strobe_active;

        let outputs = Outputs::from(pins);
        let previous = mem::replace(&mut self.previous, outputs);
        // The 8255 is selected at ports FC to FF.
        let ppi_access = |outputs: &Outputs| Access {
            address: outputs.port(),
            data: outputs.data,
            is_read: outputs.is_io_read() && outputs.port() >= port::PPI,
            is_write: outputs.is_io_write() && outputs.port() >= port::PPI,
        };
        self.ppi.follow_bus(ppi_access(&outputs), ppi_access(&previous));

        if outputs.mreq && outputs.rd && !previous.rd {
            pins.data.set(self.read_memory(outputs.address));
        } else if outputs.mreq && outputs.wr {
            self.write_memory(outputs.address, outputs.data);
        } else if outputs.is_io_read() {
            if let Some(value) = self.read_port(outputs.port(), !previous.is_io_read()) {
                pins.data.set(value);
            }
        } else if outputs.iorq && outputs.m1 {
            pins.data.set(INTERRUPT_INSTRUCTION);
        }
        if let Some((port, data)) = outputs.ended_io_write(&previous) {
            self.write_port(port, data);
        }

        if pins.reset.get() {
            pins.wait.set(false);
            self.ppi.reset();
            self.fdc.reset();
            self.write_port(port::DRIVE_CONTROL, 0);
            self.is_printer_strobe_active = false;
            self.is_printer_waiting = false;
        }

        pins.int.set(self.fdc.int());
    }

    fn read_memory(&self, address: u16) -> u8 {
        match address {
            0x0000..0x0800 => self.rom[usize::from(address)],
            RAM_ADDRESS..0x8000 => self.ram[usize::from(address - RAM_ADDRESS)],
            _ => FLOATING_BUS,
        }
    }

    fn write_memory(&mut self, address: u16, value: u8) {
        if (RAM_ADDRESS..0x8000).contains(&address) {
            self.ram[usize::from(address - RAM_ADDRESS)] = value;
        }
    }

    /// Returns the value of the data bus during a read cycle of a port, and applies the effects of its beginning. The
    /// data register of the disk controller is only read then, and `None` leaves its value on the bus until the end.
    fn read_port(&mut self, port: u8, is_starting: bool) -> Option<u8> {
        match port {
            port::DRIVE_CONTROL..=0xF9 => {
                if is_starting {
                    self.fdc.terminal_count();
                }
                Some(FLOATING_BUS)
            }
            port::PRINTER if self.model() != Model::Pc80S31 => {
                // Without a printer, BUSY is taken to float high, as on the PC-8001.
                let is_busy = self.printer.as_ref().is_none_or(Pc8023::is_busy);
                let signals = u8::from(self.is_printer_waiting) << 1 | u8::from(is_busy);
                Some(FLOATING_BUS & !0b11 | signals)
            }
            port::FDC_STATUS => Some(self.fdc.status()),
            port::FDC_DATA if is_starting => Some(self.fdc.read_data()),
            port::FDC_DATA => None,
            port::PPI..=0xFF => Some(self.ppi.read(port).unwrap_or(FLOATING_BUS)),
            _ => Some(FLOATING_BUS),
        }
    }

    fn write_port(&mut self, port: u8, value: u8) {
        match port {
            port::PRINTER_STROBE => self.is_printer_strobe_active = value & 1 == 0,
            port::PRINTER => {
                self.printer_data = value;
                self.drives.window = value & 0x0F;
            }
            port::DRIVE_CONTROL..=0xF9 => {
                for (drive, motor) in self.drives.units.iter_mut().zip(MOTORS) {
                    drive.set_motor(value & motor != 0);
                }
            }
            port::FDC_DATA => self.fdc.write_data(value),
            // The 8255 takes its data as it follows the bus.
            _ => {}
        }
    }
}

impl Clocked for Pc8031 {
    const PERIOD: Duration = clock::period(CLOCK_FREQUENCY * 2, 1);

    /// Goes through a number of edges of the clock.
    fn run(&mut self, edges: u64) {
        let pins = self.cpu.pins.clone();
        for _ in 0..edges {
            self.cpu.clock_edge();
            self.board_edge(&pins);
        }
    }
}
