//! The circuits that connect the CPU to memory and peripherals.
//!
//! The sources on the PC-8001mkII are abbreviated as in [`super::mk2`].

use super::expansion::{BusInputs, BusOutputs, Device, DiskPort, Unit};
use super::keyboard::{Keyboard, PortInput};
use super::memory::Memory;
use super::mk2::Mk2;
use super::plotter::PrinterPortDevice;
use super::{Configuration, Model, Ram, ROM_SIZE, ROM_SOCKETS};
use crate::calendar;
use crate::circuits::clock::{Divider, VideoClock, CPU_EDGE};
use crate::circuits::reset::ResetCircuit;
use crate::circuits::serial::{self, SerialInterface};
use crate::circuits::video::{Settings, Video, CHARACTER_ROM_SIZE};
use crate::clock::{Domain, Duration, MILLISECOND};
use crate::cpu::io::{Outputs, PinSet};
use crate::crtc;
use crate::disk_unit::Pc8031;
use crate::dma;
use crate::monitor::Monitor;
use crate::pcg::Pcg8100;
use crate::speaker::{Speaker, SAMPLE_RATE};
use crate::tape::{Mode, Recorder};

/// The value read when nothing drives the data bus.
///
/// The CPU reads the bus through a buffer (IC21), whose inputs are joined by those of the output latches (IC14, IC15,
/// IC26 and IC27). The schematic does not show any pull-up resistors, but the inputs of such LS-TTL chips supply
/// current themselves, and are only low when something draws it. The PC-8001mkII has such inputs on the data bus of its
/// CPU as well (PS, see [`super::mk2`], IC28 and IC31). No measurement on either machine was found to confirm it, but
/// unused ports read FF on a PC-8801FH (<https://github.com/MiSTer-devel/PC88_MiSTer/pull/239>). This machine may have
/// pull-up resistors on this bus though, like the PC-8801mkII (TK2 p. 306, MR13) and the PC-8001mkIISR (TM, see
/// [`super::mk2::sr`], MR24).
///
/// When a device on the expansion bus drives the data bus at the same time as the board, which working hardware never
/// does, the result is taken to be the AND of both. A low output wins, as LS-TTL outputs sink more current at a low
/// level than they source at a high one: 24 mA against 2.6 mA for the 74LS367 that buffers the status of port 40
/// (IC25), and against 15 mA for a 74LS245 (Texas Instruments, SN74LS367A and SN74LS245 data sheets).
pub(super) const FLOATING_BUS: u8 = 0xFF;

/// The duration of the reset when the machine is powered on.
///
/// R33 (10 kΩ) brings C81 (22 µF) to the positive threshold of a 74LS14 (IC42) in this time, with the help of the
/// current that comes out of its input. The typical values (1.6 V and 0.14 mA, Texas Instruments, SDLS049C, p. 5) give
/// 63 ms, and thresholds from 1.4 to 1.9 V give 54 to 78 ms. 70 ms is a round value in this range, as the actual
/// duration also depends on the tolerance of these parts, and on how fast the power supply rises.
const POWER_ON_RESET: Duration = 70 * MILLISECOND;

/// Returns the voltage that the monochrome video output follows for a color of the picture, through a transistor (TR2,
/// p. 6).
///
/// It is that of a divider: R38 (240 Ω) to 5 V and R37 (430 Ω) to ground, according to the parts list. Open-collector
/// buffers lower it through one more resistor to ground for each color that is off (IC50): R40 (160 Ω) for green, R42
/// (390 Ω) for red and R41 (820 Ω) for blue. Another one does so through R39 (200 Ω) when all three are off (IC41),
/// which sets black apart from blue. The synchronization signals pull the divider to ground, below black. An exclusive
/// OR combines them (IC34), so HSYNC is inverted during VSYNC.
///
/// This gives 3.21 V for white and 0.97 V for black. The buffers are taken to reach ground, whereas real ones stay a
/// few tenths of a volt above it. This raises the voltage of black, by 0.14 V if they stay 0.2 V above ground, but it
/// leaves the levels as they are, since every one of them moves in proportion between black and white. The current that
/// the transistor draws is neglected.
pub fn monochrome_voltage(color: u8) -> f32 {
    const SUPPLY: f32 = 5.0;
    const PULL_UP: f32 = 240.0;
    const PULL_DOWN: f32 = 430.0;
    const BLACK: f32 = 200.0;
    // The resistors of blue, red and green, in the order of the bits of a color.
    const COLORS: [f32; 3] = [820.0, 390.0, 160.0];

    let is_black = color & 0b111 == 0;
    let resistors = COLORS.iter().enumerate().filter(|(bit, _)| color >> bit & 1 == 0);
    let conductance = resistors.map(|(_, resistor)| 1.0 / resistor).sum::<f32>()
        + if is_black { 1.0 / BLACK } else { 0.0 };
    SUPPLY / PULL_UP / (1.0 / PULL_UP + 1.0 / PULL_DOWN + conductance)
}

/// The peripheral selected by an I/O address.
///
/// A7 separates internal ports from those of the expansion bus (IC16), and a decoder selects a peripheral from A4-A6
/// (IC17). Each one occupies a block of 16 addresses as a result, where its registers are repeated, except for the
/// keyboard and the DMA controller, which decode A0-A3. PC-8001活用研究 (p. 326) lists all these images of the documented
/// addresses, and PC-Techknow 8000 (pp. 245-246) those of ports 10 to 40.
#[derive(Clone, Copy, PartialEq)]
enum Port {
    /// 00-0F: the rows of the keyboard, for reads.
    Keyboard,
    /// 10-1F: the data sent to the printer and to the calendar, for writes.
    PrinterData,
    /// 20-2F: the USART.
    Usart,
    /// 30-3F: the settings of the display and of the cassette interface, for writes.
    Settings,
    /// 40-4F: various control signals for writes, and status signals for reads.
    Control,
    /// 50-5F: the CRT controller.
    Crtc,
    /// 60-6F: the DMA controller.
    Dmac,
    /// 70-FF: nothing on the board. 70-7F are unused, and 80-FF belong to the expansion bus.
    Expansion,
}

impl Port {
    /// Returns the port at an address, given the additional circuits of a PC-8001mkII, if any. The settings are only at
    /// the even addresses of 30-3F on this machine, and the CRT controller at 50-57. The PC-8001mkIISR does not repeat
    /// ports 30, 40, 50 and 51 (see [`super::mk2::sr`]).
    fn new(address: u8, mk2: Option<&Mk2>) -> Self {
        let is_sr = mk2.is_some_and(|mk2| mk2.sr.is_some());
        match address >> 4 {
            0x0 => Port::Keyboard,
            0x1 => Port::PrinterData,
            0x2 => Port::Usart,
            0x3..=0x5 if is_sr && !matches!(address, 0x30 | 0x40 | 0x50 | 0x51) => Port::Expansion,
            0x3 if mk2.is_some() && address & 0x1 != 0 => Port::Expansion,
            0x3 => Port::Settings,
            0x4 => Port::Control,
            0x5 if mk2.is_some() && address & 0x8 != 0 => Port::Expansion,
            0x5 => Port::Crtc,
            0x6 => Port::Dmac,
            _ => Port::Expansion,
        }
    }
}

/// The signals controlled by port 30 (IC27). The others belong to the serial interface.
mod settings {
    pub const COLUMNS_80: u8 = 1 << 0;
    pub const COLOR: u8 = 1 << 1; // Active low
}

/// The signals controlled by port 40 (IC26). The others are not connected, except for bits 6 and 7 on the PC-8001mkII,
/// which are outputs of the general-purpose connector (K2 p. 183).
mod control {
    pub const PRINTER_STROBE: u8 = 1 << 0; // Active low
    pub const CALENDAR_STROBE: u8 = 1 << 1;
    pub const CALENDAR_CLOCK: u8 = 1 << 2;
    pub const CHARACTER_CLOCK_SYNC: u8 = 1 << 3;
    pub const SPEAKER: u8 = 1 << 5;
}

/// The signals read from port 40 (IC25). The buffer only has 6 outputs, so the last two bits are left floating. This is
/// also the case on the PC-8001mkII (PS, IC17). K2 gives them as inputs of the general-purpose connector (p. 182), but
/// these are only connected to port 30 (PS, IC41).
mod status {
    pub const PRINTER_BUSY: u8 = 1 << 0;
    pub const PRINTER_WAITING: u8 = 1 << 1;
    pub const CARRIER: u8 = 1 << 2;
    pub const EXPANSION: u8 = 1 << 3; // Active low
    pub const CALENDAR_DATA: u8 = 1 << 4;
    pub const VERTICAL_RETRACE: u8 = 1 << 5;
    pub const UNUSED: u8 = 0b1100_0000;
}

/// The board of a PC-8001, of a PC-8001mkII or of a PC-8001mkIISR, excluding the CPU.
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub(super) struct Board {
    pub memory: Memory,
    dmac: dma::I8257,
    crtc: crtc::Upd3301,
    pub video: Video,
    /// The PCG-8100, which is between the CPU and the board, or the PCG-8200 in a slot of a PC-8001mkII, if any. It
    /// takes the place of the character generator.
    pub pcg: Option<Box<Pcg8100>>,
    pub monitor: Monitor,
    pub serial: SerialInterface,
    /// The calendar, whose oscillator has its own crystal (X3).
    pub calendar: Domain<calendar::Upd1990>,
    pub keyboard: Keyboard,
    pub reset: ResetCircuit,

    video_clock: VideoClock,
    divider: Divider,
    speaker: Speaker,
    /// The speaker of the cassette recorder. It also runs while there is no recorder, so that its samples always have
    /// the same times as those of the speaker of the machine.
    recorder_speaker: Speaker,
    pub elapsed_edges: u64,
    /// The inputs of the two speakers, and the number of clock edges that had elapsed when they last received them.
    is_speaker_on: bool,
    is_recorder_speaker_on: bool,
    last_speaker_edge: u64,

    /// The outputs of the CPU and the other signals that the expansion bus has, after the last clock edge. IC39 gates
    /// IORQ with RD and WR into IOR and IOW.
    bus: BusOutputs,
    /// The request for a WAIT state (IC43).
    wait: bool,
    /// Whether writes can also have WAIT states, which only happens on the PC-8001mkIISR.
    has_write_wait: bool,
    /// The DMA request of the CRT controller, in synchronization with the CPU clock (IC46).
    dma_request: bool,
    /// The upper byte of the DMA address, which latches hold once the address strobe is over (IC23 and IC24).
    dma_upper_address: u8,
    /// The last value written to port 10 (IC14 and IC15).
    printer_data: u8,
    /// The last value written to port 30 (IC27).
    settings: u8,
    /// The last value written to port 40 (IC26).
    control: u8,
    /// Whether data was sent to the printer, and it has yet to acknowledge it (IC59).
    is_printer_waiting: bool,
    pub printer_port: Option<PrinterPortDevice>,
    /// The cassette recorder, if any.
    recorder: Option<Recorder>,
    /// The number of clock edges that had elapsed when the recorder was last updated, and that after which the signal
    /// of its tape changes next.
    last_tape_edge: u64,
    next_tape_edge: u64,
    /// The device on the expansion bus, or the additional circuits of a PC-8001mkII, which has slots instead. Both see
    /// the same signals of the board and drive the same ones.
    pub expansion: Option<Unit>,
    pub mk2: Option<Box<Mk2>>,
    bus_inputs: BusInputs,
}

impl Board {
    /// Returns a board that was just powered on, with the given contents in its ROM sockets and in its character
    /// generator.
    ///
    /// The state of the output latches that a reset does not clear is unknown on a real machine until they are first
    /// written to. Memory holds a pattern of 00 and FF, which some programs saved on tape still have in the parts that
    /// they do not use. Both values alternate there by byte or in blocks of 64 bytes, but not in the same way on every
    /// tape. The main RAM of a PC-8801FH repeats 00 00 FF FF FF FF 00 00
    /// (<https://github.com/MiSTer-devel/PC88_MiSTer/pull/128>). No dump of the machines emulated here was found, so
    /// memory and latches start out as zeros.
    pub fn new(
        roms: [Option<&[u8; ROM_SIZE]>; ROM_SOCKETS],
        characters: &[u8; CHARACTER_ROM_SIZE],
        model: Model,
    ) -> Self {
        let mk2 = match model {
            Model::Pc8001(_) => None,
            Model::Pc8001Mk2(configuration) => Some(Box::new(Mk2::new(configuration))),
            Model::Pc8001Mk2Sr(configuration) => Some(Box::new(Mk2::with_sr(configuration))),
        };
        let (pc8001, calendar) = match model {
            Model::Pc8001(configuration) => (configuration, calendar::Upd1990::default()),
            Model::Pc8001Mk2(_) | Model::Pc8001Mk2Sr(_) => (
                Configuration { ram: Ram::Kb32, expansion: None, pcg: None },
                calendar::Upd1990::with_battery(),
            ),
        };
        let is_sr = matches!(model, Model::Pc8001Mk2Sr(_));
        let serial_circuit = match model {
            Model::Pc8001(_) => serial::Circuit::PC8001,
            Model::Pc8001Mk2(_) => serial::Circuit::PC8001_MK2,
            Model::Pc8001Mk2Sr(_) => serial::Circuit::PC8001_MK2_SR,
        };
        let mut board = Self {
            memory: Memory::new(roms, pc8001.ram),
            dmac: dma::I8257::default(),
            crtc: crtc::Upd3301::default(),
            video: Video::new(characters),
            pcg: model.pcg().map(|model| Box::new(Pcg8100::new(model))),
            monitor: Monitor::default(),
            serial: SerialInterface::new(serial_circuit),
            calendar: Domain::new(calendar),
            keyboard: Keyboard::default(),
            reset: ResetCircuit::new(POWER_ON_RESET),
            video_clock: VideoClock::default(),
            divider: Divider::new(mk2.is_some()),
            // The second channel is for the YM2203.
            speaker: Speaker::new(SAMPLE_RATE, if is_sr { 2 } else { 1 }),
            recorder_speaker: Speaker::new(SAMPLE_RATE, 1),
            elapsed_edges: 0,
            is_speaker_on: false,
            is_recorder_speaker_on: false,
            last_speaker_edge: 0,
            bus: BusOutputs::default(),
            wait: false,
            has_write_wait: is_sr,
            dma_request: false,
            dma_upper_address: 0,
            printer_data: 0,
            settings: 0,
            control: 0,
            is_printer_waiting: false,
            printer_port: None,
            recorder: None,
            last_tape_edge: 0,
            next_tape_edge: u64::MAX,
            expansion: pc8001.expansion.map(Unit::new),
            mk2,
            bus_inputs: BusInputs::default(),
        };
        board.update_printer();
        board.update_calendar();
        board.update_video();

        board
    }

    /// Advances the board past an edge of the CPU clock, which the CPU has already gone through.
    ///
    /// Synchronous circuits act on the state that signals had before the edge. Then, the other ones follow the
    /// resulting changes, as they settle before the next edge.
    pub fn clock_edge(&mut self, pins: &PinSet) {
        self.elapsed_edges += 1;

        let is_transfer_active = self.dmac.outputs().iow;
        if pins.clk.get() {
            self.rising_edge();
        } else {
            self.falling_edge();
        }
        if is_transfer_active && !self.dmac.outputs().iow {
            self.transfer_byte();
        }
        let dots = self.video_clock.advance(CPU_EDGE) as u8;
        let graphics = self.mk2.as_mut().map(|mk2| &mut mk2.graphics);
        self.video.advance(dots, &mut self.crtc, self.pcg.as_deref(), graphics, &mut self.monitor);
        self.calendar.elapse(CPU_EDGE);

        // Each field is written once and read from where it is. A copy of the new value would have to wait for all of
        // them, as processors cannot forward several narrow stores to a wide load.
        let previous = self.bus;
        self.bus.cpu = pins.into();
        if let Some(pcg) = &mut self.pcg {
            // The unit answers some read cycles itself.
            self.bus.cpu.rd &= !pcg.clock_edge(pins, &self.video.characters[0]);
        }
        self.update_reset(!previous.cpu.m1 && self.bus.cpu.m1);
        self.update_dma();
        // The flip-flop that requests WAIT states is held in reset outside of read cycles, except on the PC-8001mkIISR.
        self.wait &= self.bus.cpu.rd | self.has_write_wait;
        self.bus.reset = self.reset.is_active();
        self.bus.clock = pins.clk.get();
        // SCLOCK is the first output of IC87 (p. 7).
        self.bus.sclock = self.divider.sclock();
        let inputs = self.update_expansion(&previous);
        // The WAIT signals of the board and of the expansion bus are combined by an AND gate, as they are active low
        // (IC9).
        pins.wait.set(self.wait || inputs.wait);
        pins.int.set(inputs.int);
        pins.nmi.set(inputs.nmi);
        let previous = &previous.cpu;

        if self.bus.cpu.mreq && self.bus.cpu.rd {
            // Neither the address nor the contents of memory change during a read cycle.
            if !previous.rd {
                pins.data.set(self.read_memory(self.bus.cpu.address) & self.bus_data());
            }
        } else if self.bus.cpu.mreq && self.bus.cpu.wr {
            let (address, data) = (self.bus.cpu.address, self.bus.cpu.data);
            if !self.mk2.as_mut().is_some_and(|mk2| mk2.write(address, data)) {
                self.memory.write(address, data);
            }
        } else if self.bus.cpu.is_io_read() {
            self.read_port(pins, !previous.is_io_read());
        } else if self.bus.cpu.iorq && self.bus.cpu.m1 {
            // The board of the PC-8001 has no source of interrupts. The vector comes from the expansion bus, or from
            // the interrupt controller of a PC-8001mkII.
            pins.data.set(self.bus_data());
        }
        if previous.is_io_read() && !self.bus.cpu.is_io_read() {
            self.end_port_read(previous);
        }
        self.write_port(previous);

        if let Some(device) = &mut self.printer_port {
            let was_acknowledging = device.is_acknowledging();
            let is_strobe_active = self.control & control::PRINTER_STROBE == 0;
            device.advance(CPU_EDGE, self.printer_data, is_strobe_active);
            // The flip-flop is cleared when the ACK signal begins, unless the strobe signal is still active.
            if device.is_acknowledging() && !was_acknowledging {
                self.is_printer_waiting = false;
                self.update_printer();
            }
        }

        // The speaker is on while the tone is high, if the output port lets it through (IC9, p. 7). PC-8001マシン語活用
        // ハンドブック describes it likewise, as the AND of this bit and of a 2.4 kHz clock.
        //
        // This signal switches the transistor that drives the winding of the speaker (TR1). The capacitor in between
        // would cut a level that is held for more than a few milliseconds (C2, 2.2 µF, with R3 and R4), but the tone
        // never stays high for more than 208 µs. With the values of the parts list, the transistor gets 1.6 mA or more
        // whenever the signal is high, which is enough to switch it on. The voltage across the speaker and its resistor
        // (R1) therefore follows this signal. What the speaker makes of it is not emulated, for lack of its
        // characteristics.
        let is_speaker_on = self.control & control::SPEAKER != 0 && self.divider.tone();
        if is_speaker_on != self.is_speaker_on {
            self.update_speakers();
            self.is_speaker_on = is_speaker_on;
        }

        pins.busrq.set(self.dmac.outputs().hrq || inputs.busrq);
        pins.reset.set(self.bus.reset);
    }

    /// Updates the device on the expansion bus or the additional circuits of a PC-8001mkII, if any, after a clock edge,
    /// given the state of the bus after the previous edge. Returns the signals that they drive, which are kept in
    /// `bus_inputs`.
    fn update_expansion(&mut self, previous: &BusOutputs) -> BusInputs {
        let inputs = if let Some(expansion) = &mut self.expansion {
            expansion.clock_edge(&self.bus, previous)
        } else if let Some(mk2) = &mut self.mk2 {
            let time = self.elapsed_edges / 2;
            mk2.update_sound(time, &self.bus, previous, &mut self.speaker);
            let (vrtc, rxrdy) = (self.crtc.outputs().vrtc, self.serial.usart.rxrdy());
            mk2.clock_edge(&self.bus, previous, vrtc, rxrdy)
        } else {
            return BusInputs::default();
        };
        self.bus_inputs = inputs;
        inputs
    }

    /// Returns the value that the expansion bus puts on the data bus.
    fn bus_data(&self) -> u8 {
        self.bus_inputs.data.unwrap_or(FLOATING_BUS)
    }

    /// Updates synchronous circuits on a rising edge.
    fn rising_edge(&mut self) {
        // The WAIT line is activated by the first rising edge that follows the beginning of a read cycle, then released
        // by the next one (IC35, IC43 and IC51, p. 4). This inserts a WAIT state in opcode fetches, and in other read
        // cycles while A15 is inactive, which is when they come from ROM.
        //
        // The circuit does not distinguish I/O read cycles, since it receives the RD output of the CPU (IRD, pp. 2 and
        // 4) rather than the memory read signal that selects ROMs next to it. The upper half of the address is then
        // either the A or the B register, so I/O reads also get an additional WAIT state if it is lower than 80h. This
        // follows from the schematic and from that of ASCII, which also takes IRD from the RD pin of the CPU (December
        // 1980, p. 131). No measurement of an I/O cycle on a real PC-8001 was found.
        //
        // The PC-8001mkII inserts one in opcode fetches, but not in other reads from memory, unless DIP switch 2 adds
        // it for the sake of slow ROMs (UM p. 12-3). The durations of a program on a real one confirm this, 54.23 s in
        // machine code and 1930 s in BASIC, as here (54.239 s and 1930.7 s), since the page cuts off the last digits
        // (<http://web.archive.org/web/20040705001521/http://cdlmaster.ld.infoseek.co.jp:80/data88/bench88.htm>, 1-b
        // and 1-a).
        // With the switch on, opcode fetches are assumed to keep a single one, and I/O reads, which the manual does not
        // mention, to have none in either case. Both were measured on a PC-8801FH at 4 MHz, which has the same switch
        // and the same WAIT state in opcode fetches (<http://www7b.biglobe.ne.jp/~crazyunit/pc88.html>). On the first
        // PC-8801, opcode fetches do not get a second one either, but I/O reads would get one, as its circuit receives
        // the RD output of the CPU like that of the PC-8001 (K88 p. 239).
        //
        // The PC-8001mkIISR has another circuit instead.
        let can_wait = !self.wait && self.bus.cpu.rd;
        self.wait = match &mut self.mk2 {
            None => can_wait && (self.bus.cpu.m1 || self.bus.cpu.address & 0x8000 == 0),
            Some(mk2) if mk2.sr.is_some() => {
                mk2.rising_edge(&self.bus.cpu, self.crtc.outputs().vrtc)
            }
            Some(mk2) => can_wait && (self.bus.cpu.m1 || mk2.has_memory_wait && self.bus.cpu.mreq),
        };

        self.dma_request = self.crtc.drq();
        // READY is always active.
        self.dmac.rising_edge(true);
    }

    /// Updates synchronous circuits on a falling edge.
    fn falling_edge(&mut self) {
        // Only channel 2 is used.
        self.dmac.falling_edge([false, false, self.dma_request, false], self.bus.cpu.busack);

        if self.elapsed_edges >= self.next_tape_edge {
            self.update_recorder();
        }
        if let Some(value) = self.divider.falling_edge() {
            // The signal that the recorder receives may change.
            self.update_recorder();
            self.serial.set_divider(value, self.elapsed_edges / 2);
        }
    }

    /// Lets the cassette recorder, if any, go through the clock cycles since the last time, and passes the signal of
    /// its tape on to the serial interface. This is only done when the signal of the tape changes, when the motor
    /// starts or stops, and before the signal that is recorded can change.
    fn update_recorder(&mut self) {
        self.next_tape_edge = u64::MAX;
        let Some(recorder) = &mut self.recorder else {
            return;
        };
        let cycles = (self.elapsed_edges - self.last_tape_edge) / 2;
        self.last_tape_edge = self.elapsed_edges;
        let (is_motor_on, output) = (self.serial.is_motor_on(), self.serial.tape_output());
        let is_speaker_on = match recorder.advance(cycles, is_motor_on, output) {
            Some((input, time)) => {
                self.next_tape_edge = self.elapsed_edges + 2 * time;
                self.serial.set_tape_input(input, self.elapsed_edges / 2);
                input
            }
            // The data recorders of NEC are heard both while loading and while saving (データレコーダ PC-DR330、PC-DR311).
            None if is_motor_on && recorder.mode() == Mode::Record => output,
            // The comparator of the interface keeps its state without a signal, as its input then rests between its two
            // references (IC75, p. 7).
            None => return,
        };

        if is_speaker_on != self.is_recorder_speaker_on {
            self.update_speakers();
            self.is_recorder_speaker_on = is_speaker_on;
        }
    }

    /// Updates the circuits that depend on the outputs of the DMA controller.
    fn update_dma(&mut self) {
        let outputs = self.dmac.outputs();
        // The DMA controller only outputs the upper byte of the address at the beginning of a transfer, on the data
        // bus. Buffers pass it on to the address bus (IC30 and IC31), through latches that follow it during the strobe.
        if outputs.adstb {
            self.dma_upper_address = outputs.data.unwrap_or(FLOATING_BUS);
        }

        let dack = outputs.dack[2];
        self.crtc.set_dack(dack);
        // The flip-flop that holds the request is cleared as soon as it is acknowledged. The DMA controller always
        // finds it inactive at the end of a transfer as a result, and releases the bus after every byte.
        self.dma_request &= !dack;
    }

    /// Completes the transfer of a byte from memory to the CRT controller.
    ///
    /// On the PC-8001, the read signal of the DMA controller only activates RAS for the second bank of RAM (IC36 and
    /// IC19, p. 3). The first bank needs the decoder that receives A14 (IC8), and this one the MREQ output of the CPU
    /// (IC28, p. 2), which has released the bus. Addresses 8000-BFFF are therefore read from C000-FFFF. The schematic
    /// of ASCII (December 1980, p. 133) has the same circuit. Akira Kawamata (あなたの知らないN-BASICの真実,
    /// N-BASICでのVRAMアドレスの移動) and インターフェース (June 1981, frame 57 at the National Diet Library, read in its
    /// excerpts) warn that text can only be displayed from C000-FFFF.
    ///
    /// ROMs can be read as well, although both say otherwise, since they only need the read signal and the address
    /// (IC28 and IC8, p. 4). インターフェース gives their WAIT state as the reason, but this signal only goes to the CPU
    /// (IC9, p. 2), and the READY input of the DMA controller is pulled up (p. 5).
    ///
    /// The PC-8001mkII and the PC-8001mkIISR have a single bank of 64 KB instead, which is read even while software
    /// selects the graphics RAM (see [`super::mk2`]).
    ///
    /// Transfers in the other direction do nothing. The memory write output of the DMA controller is not connected on
    /// the PC-8001 (p. 5). On the PC-8001mkII, it leads to the slots (PS, IC34), and is taken not to reach the RAM.
    fn transfer_byte(&mut self) {
        let outputs = self.dmac.outputs();
        if let Some(lower_address) = outputs.address.filter(|_| outputs.memr) {
            let address = u16::from_be_bytes([self.dma_upper_address, lower_address]);
            let data = if address < 0x8000 {
                self.read_memory(address)
            } else {
                let bank = if self.mk2.is_some() { 0x8000 } else { 0xC000 };
                self.memory.read(address | bank).unwrap_or(FLOATING_BUS)
            };
            self.crtc.write_dma(data);
        }
    }

    /// Updates the reset circuit, and the peripherals that it is connected to. The CRT controller does not have
    /// a reset input. The PC-8001 does not reset its output latches either: those of port 10 have no clear input, and
    /// those of ports 30 and 40 have theirs pulled up (p. 4).
    ///
    /// On the PC-8001mkII, the reset clears the latches of ports 10 and 40 (PS, IC15 and IC16). That of port 30 keeps
    /// its value, as its clear input is on another line (IC43). PS does not show where this line comes from, but it is
    /// a pull-up on the PC-8801mkII (TK2 p. 312).
    fn update_reset(&mut self, is_fetch_starting: bool) {
        self.reset.clock_edge(is_fetch_starting);

        if self.reset.is_active() {
            self.dmac.reset();
            self.serial.usart.reset();
            self.is_printer_waiting = false;
            self.video.has_hiragana = false;
            if self.mk2.is_some() && (self.printer_data, self.control) != (0, 0) {
                (self.printer_data, self.control) = (0, 0);
                self.update_calendar();
                self.update_video();
            }
            self.update_printer();
        }
    }

    /// Updates the flip-flop that waits for the printer to acknowledge data (IC59, p. 4).
    ///
    /// The strobe signal is connected to its preset input, which has priority over the clock and over the reset signal
    /// for as long as it is active. The printer then clears it with its ACK signal.
    fn update_printer(&mut self) {
        self.is_printer_waiting |= self.control & control::PRINTER_STROBE == 0;
    }

    /// Drives the data bus for an I/O read cycle.
    ///
    /// The signals that go through simple buffers can change during the whole cycle. The registers of chips are read
    /// once, at the beginning. The data sheets of the DMA and CRT controllers do not say whether the value can still
    /// change before the CPU takes it. The status of the USART probably can, as NEC lists the opposite among the
    /// improvements of the later µPD8251A (1981 Microcomputer Catalog, p. 584). The effects of the read itself are
    /// another matter. The keyboard and the DMA and CRT controllers apply them once it is over, in
    /// [`Self::end_port_read`], whereas the USART deactivates RxRDY on the leading edge of its RD input (Oki,
    /// MSM82C51A-2).
    fn read_port(&mut self, pins: &PinSet, is_starting: bool) {
        let address = self.bus.cpu.port();
        let value = match Port::new(address, self.mk2.as_deref()) {
            Port::Keyboard => {
                let sr = self.mk2.as_ref().and_then(|mk2| mk2.sr.as_ref());
                self.keyboard.read(address, sr.map_or(&PortInput::None, |sr| &sr.port))
            }
            Port::Control => self.status(),
            Port::Usart if is_starting => self.serial.usart.read(address),
            Port::Crtc if is_starting => self.crtc.start_read(address),
            Port::Dmac if is_starting => self.dmac.start_read(address).unwrap_or(FLOATING_BUS),
            Port::Usart | Port::Crtc | Port::Dmac => return,
            Port::PrinterData | Port::Settings | Port::Expansion => FLOATING_BUS,
        };
        pins.data.set(value & self.bus_data());
    }

    /// Applies the effects of an I/O read cycle that has just ended, given the outputs that the CPU had during it.
    fn end_port_read(&mut self, previous: &Outputs) {
        let address = previous.port();
        match Port::new(address, self.mk2.as_deref()) {
            Port::Keyboard => self.keyboard.end_read(address),
            Port::Crtc => self.crtc.end_read(address),
            Port::Dmac => self.dmac.end_read(address),
            _ => {}
        }
    }

    /// Applies the effects of an I/O write cycle.
    ///
    /// Most peripherals take the data at the end of the write signal. Only port 10 of the PC-8001 is made of
    /// transparent latches, which follow the data bus for as long as it is active.
    fn write_port(&mut self, previous: &Outputs) {
        if self.bus.cpu.is_io_write() {
            if self.mk2.is_none() && Port::new(self.bus.cpu.port(), None) == Port::PrinterData {
                self.printer_data = self.bus.cpu.data;
                self.update_calendar();
            }
            return;
        }
        let Some((address, data)) = self.bus.cpu.ended_io_write(previous) else {
            return;
        };
        if let Some(mk2) = &mut self.mk2 {
            // The graphics mode changes from the current dot.
            self.video.display_elapsed_dots(Some(&mk2.graphics), &mut self.monitor);
            mk2.write_port(address, data);
            self.video.has_hiragana = mk2.sr.as_ref().is_some_and(|sr| sr.has_hiragana());
        }
        match Port::new(address, self.mk2.as_deref()) {
            Port::PrinterData => {
                self.printer_data = data;
                self.update_calendar();
            }
            Port::Usart => self.serial.usart.write(address, data),
            Port::Settings => {
                self.settings = data;
                // The recorder is updated both before and after, as its motor may stop or start.
                self.update_recorder();
                self.serial.set_settings(data, self.elapsed_edges / 2);
                self.update_recorder();
                self.update_video();
            }
            Port::Control => {
                self.control = data;
                self.update_printer();
                self.update_calendar();
                self.update_video();
            }
            Port::Crtc => self.crtc.write(address, data),
            Port::Dmac => self.dmac.write(address, data),
            Port::Keyboard | Port::Expansion => {}
        }
    }

    /// Returns the status signals that are read from port 40.
    fn status(&mut self) -> u8 {
        let signals = [
            // The input of the buffer is left floating when nothing is connected, which makes it high.
            (
                status::PRINTER_BUSY,
                self.printer_port.as_ref().is_none_or(PrinterPortDevice::is_busy),
            ),
            // The printer connector of the PC-8001mkII has no ACK pin, and leaves this bit unused (K2 p. 182).
            (status::PRINTER_WAITING, self.is_printer_waiting || self.mk2.is_some()),
            (status::CARRIER, self.serial.carrier()),
            // A resistor pulls the line up when there is no expansion unit (p. 2).
            (status::EXPANSION, !self.bus_inputs.exton),
            (status::CALENDAR_DATA, self.calendar.sync().data_out()),
            (status::VERTICAL_RETRACE, self.is_vertical_retrace()),
        ];

        signals
            .iter()
            .filter(|(_, is_set)| *is_set)
            .fold(FLOATING_BUS & status::UNUSED, |status, (signal, _)| status | signal)
    }

    /// Updates the inputs of the calendar, which shares the data lines of the printer (IC33, p. 4).
    /// It is always selected, and its output is always enabled. On the PC-8001mkII, a transistor
    /// selects it while the 5 V supply is on (PS, IC24 and TR1).
    fn update_calendar(&mut self) {
        self.calendar.sync().set_inputs(calendar::Inputs {
            command: self.printer_data & 0b0111,
            data: self.printer_data & 0b1000 != 0,
            strobe: self.control & control::CALENDAR_STROBE != 0,
            clock: self.control & control::CALENDAR_CLOCK != 0,
            chip_select: true,
            output_enable: true,
        });
    }

    /// Updates the settings of the video circuits, which are spread over two ports.
    fn update_video(&mut self) {
        let settings = Settings {
            has_80_columns: self.settings & settings::COLUMNS_80 != 0,
            has_color: self.settings & settings::COLOR == 0,
            is_synchronizing: self.control & control::CHARACTER_CLOCK_SYNC != 0,
        };
        let graphics = self.mk2.as_ref().map(|mk2| &mk2.graphics);
        self.video.set_settings(settings, graphics, &mut self.monitor);
    }

    /// Returns the value that the memory of the board outputs at the given address.
    ///
    /// A ROM socket is selected by A13 and A14 when A15 is low, unless the expansion bus disables it (IC8 and IC6,
    /// p. 4).
    pub fn read_memory(&self, address: u16) -> u8 {
        if let Some(value) = self.mk2.as_ref().and_then(|mk2| mk2.read(address)) {
            return value;
        }
        let socket = usize::from(address >> 13);
        if self.bus_inputs.rom_disable.get(socket).copied().unwrap_or(false) {
            return FLOATING_BUS;
        }
        self.memory.read(address).unwrap_or(FLOATING_BUS)
    }

    pub fn is_vertical_retrace(&self) -> bool {
        self.crtc.outputs().vrtc
    }

    /// Returns the port for a mini disk unit of a PC-8001mkII or of the unit on the expansion bus, if it has one.
    pub fn disk_port(&mut self) -> Option<&mut DiskPort> {
        match &mut self.mk2 {
            Some(mk2) => Some(&mut mk2.disk_port),
            None => self.expansion.as_mut().and_then(Unit::disk_port),
        }
    }

    pub fn disk_unit(&mut self) -> Option<&mut Pc8031> {
        self.disk_port().and_then(DiskPort::disk_unit)
    }

    pub fn connect_recorder(&mut self, recorder: Recorder) {
        self.recorder = Some(recorder);
        self.last_tape_edge = self.elapsed_edges;
        self.update_recorder();
    }

    pub fn disconnect_recorder(&mut self) -> Option<Recorder> {
        self.update_recorder();
        self.recorder.take()
    }

    pub fn speaker(&mut self) -> &mut Speaker {
        self.update_speakers();
        // The channels must have been driven for the same time. Instructions end on an even number of clock edges.
        if let Some(sr) = self.mk2.as_mut().and_then(|mk2| mk2.sr.as_mut()) {
            sr.sound.run(self.elapsed_edges / 2, &mut self.speaker);
        }
        &mut self.speaker
    }

    pub fn recorder_speaker(&mut self) -> &mut Speaker {
        self.update_speakers();
        &mut self.recorder_speaker
    }

    /// Tells the speakers about their inputs since the last time. This is only done when an input changes, or when
    /// a speaker is accessed, since they change far less often than the clock.
    fn update_speakers(&mut self) {
        let duration = (self.elapsed_edges - self.last_speaker_edge) * CPU_EDGE;
        self.speaker.drive(0, self.is_speaker_on, duration);
        self.recorder_speaker.drive(0, self.is_recorder_speaker_on, duration);
        self.last_speaker_edge = self.elapsed_edges;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::circuits::clock::CPU_FREQUENCY;
    use crate::pc8001::expansion::tests::Driver;

    /// Returns a board with a device that drives the given signals on the expansion bus, and whose first ROM socket
    /// holds the given value everywhere.
    fn board_with(inputs: BusInputs, rom: u8) -> Board {
        let roms = [Some(&[rom; ROM_SIZE]), None, None, None];
        let mut board = Board::new(roms, &[0; CHARACTER_ROM_SIZE], Configuration::default().into());
        board.expansion = Some(Unit::Test(Driver { inputs, outputs: Vec::new() }));
        board
    }

    fn driver(board: &Board) -> &Driver {
        match &board.expansion {
            Some(Unit::Test(driver)) => driver,
            _ => unreachable!(),
        }
    }

    /// Goes through a clock cycle with the given outputs of the CPU.
    fn cycle(board: &mut Board, pins: &PinSet) {
        for level in [true, false] {
            pins.clk.set(level);
            board.clock_edge(pins);
        }
    }

    fn io_read(address: u16) -> PinSet {
        let pins = PinSet::default();
        pins.address.set(address);
        pins.iorq.set(true);
        pins.rd.set(true);
        pins
    }

    #[test]
    fn exton() {
        for exton in [false, true] {
            let mut board = board_with(BusInputs { exton, ..Default::default() }, 0);
            let pins = io_read(0x40);
            cycle(&mut board, &pins);
            assert_eq!(!exton, pins.data.get() & status::EXPANSION != 0);
        }
    }

    #[test]
    fn port_read() {
        let mut board = board_with(BusInputs { data: Some(0x5A), ..Default::default() }, 0);
        let pins = io_read(0xFC);
        cycle(&mut board, &pins);
        assert_eq!(0x5A, pins.data.get());

        // Nothing answers when the device leaves the data bus alone.
        let mut board = board_with(BusInputs::default(), 0);
        cycle(&mut board, &pins);
        assert_eq!(FLOATING_BUS, pins.data.get());
    }

    #[test]
    fn interrupt_vector() {
        let inputs = BusInputs { data: Some(0x04), int: true, ..Default::default() };
        let mut board = board_with(inputs, 0);
        let pins = PinSet::default();
        cycle(&mut board, &pins);
        assert!(pins.int.get());

        pins.m1.set(true);
        pins.iorq.set(true);
        cycle(&mut board, &pins);
        assert_eq!(0x04, pins.data.get());
    }

    #[test]
    fn control_inputs() {
        let mut board = board_with(BusInputs { nmi: true, wait: true, ..Default::default() }, 0);
        let pins = PinSet::default();
        cycle(&mut board, &pins);
        assert!(pins.nmi.triggered());
        assert!(pins.wait.get());
        assert!(!pins.int.get());
    }

    #[test]
    fn rom_disable() {
        let memory_read = |address| {
            let pins = PinSet::default();
            pins.address.set(address);
            pins.mreq.set(true);
            pins.rd.set(true);
            pins
        };

        let mut board = board_with(BusInputs { data: Some(0x34), ..Default::default() }, 0x12);
        let pins = memory_read(0x0000);
        cycle(&mut board, &pins);
        // The ROM and the device both drive the data bus.
        assert_eq!(0x12 & 0x34, pins.data.get());

        let mut rom_disable = [false; ROM_SOCKETS];
        rom_disable[0] = true;
        let inputs = BusInputs { data: Some(0x34), rom_disable, ..Default::default() };
        let mut board = board_with(inputs, 0x12);
        cycle(&mut board, &pins);
        assert_eq!(0x34, pins.data.get());
        assert_eq!(FLOATING_BUS, board.read_memory(0x1FFF));
        // The other sockets and the RAM are not affected.
        assert_eq!(0, board.read_memory(0xC000));
    }

    #[test]
    fn outputs() {
        let mut board = board_with(BusInputs::default(), 0);
        let pins = PinSet::default();
        pins.address.set(0xE6);
        pins.data.set(0x01);
        pins.iorq.set(true);
        pins.wr.set(true);
        cycle(&mut board, &pins);

        let outputs = &driver(&board).outputs;
        // The board is still in the reset that follows power-on.
        let expected = BusOutputs {
            cpu: Outputs { address: 0xE6, data: 0x01, iorq: true, wr: true, ..Default::default() },
            reset: true,
            ..Default::default()
        };
        assert_eq!(vec![BusOutputs { clock: true, ..expected }, expected], *outputs);
    }

    #[test]
    fn sclock() {
        let mut board = board_with(BusInputs::default(), 0);
        let pins = PinSet::default();
        for _ in 0..CPU_FREQUENCY / 10 {
            cycle(&mut board, &pins);
        }

        // There are 7680 periods in a tenth of a second, with a duty cycle of 50%.
        let levels: Vec<bool> =
            driver(&board).outputs.iter().map(|outputs| outputs.sclock).collect();
        let periods = levels.windows(2).filter(|pair| !pair[0] && pair[1]).count();
        assert!((7679..=7680).contains(&periods));
        assert_eq!(levels.len() / 2, levels.iter().filter(|level| **level).count());
    }
}
