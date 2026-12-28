//! The circuits that connect the CPU to memory and peripherals.
//!
//! Those that are not the same on every model implement [`Circuits`]. The board is compiled for each of them.
//!
//! The numbers of parts and pages are those of the schematic of the PC-8001 (see [`crate::pc8001`]). The sources on the
//! PC-8001mkII are abbreviated as in [`crate::pc8001::mk2`].

mod bus;
mod clock;
mod keyboard;
mod printer_port;
mod reset;
mod serial;
mod video;

use crate::calendar;
use crate::clock::Domain;
use crate::cpu::io::{Outputs, PinSet};
use crate::crtc;
use crate::dma;
use crate::monitor::Monitor;
use crate::pcg::{self, Pcg8100};
use crate::speaker::Speaker;
use crate::tape::{Mode, Recorder};
pub use bus::{BusInputs, BusOutputs};
use clock::VideoClock;
pub use clock::{Divider, CPU_EDGE, CPU_FREQUENCY};
pub use keyboard::Keyboard;
pub use printer_port::PrinterPortDevice;
use reset::ResetCircuit;
pub use serial::{CassetteRate, SerialInterface, SerialRate, RESET_DURATION};
use video::Settings;
pub use video::{double_bits, spread_bits, Mixer, Text, Video, CHARACTER_ROM_SIZE};

/// The rate of the audio samples in Hz, until [`Speaker::set_sample_rate`] changes it.
pub const SAMPLE_RATE: u64 = 48_000;

/// The value read when nothing drives the data bus.
///
/// The CPU reads the bus through a buffer (IC21), whose inputs are joined by those of the output latches (IC14, IC15,
/// IC26 and IC27). The schematic does not show any pull-up resistors, but the inputs of such LS-TTL chips supply
/// current themselves, and are only low when something draws it. The PC-8001mkII has such inputs on the data bus of its
/// CPU as well (PS, see [`crate::pc8001::mk2`], IC28 and IC31). No measurement on either machine was found to confirm
/// it, but unused ports read FF on a PC-8801FH (<https://github.com/MiSTer-devel/PC88_MiSTer/pull/239>). This machine
/// may have pull-up resistors on this bus though, like the PC-8801mkII (TK2 p. 306, MR13) and the PC-8001mkIISR (TM,
/// see [`crate::pc8001::mk2::sr`], MR24).
///
/// When a device on the expansion bus drives the data bus at the same time as the board, which working hardware never
/// does, the result is taken to be the AND of both. A low output wins, as LS-TTL outputs sink more current at a low
/// level than they source at a high one: 24 mA against 2.6 mA for the 74LS367 that buffers the status of port 40
/// (IC25), and against 15 mA for a 74LS245 (Texas Instruments, SN74LS367A and SN74LS245 data sheets).
pub const FLOATING_BUS: u8 = 0xFF;

/// The peripheral selected by an I/O address. The addresses given here are those of the PC-8001.
#[derive(Clone, Copy, PartialEq)]
pub enum Port {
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
    /// 70-FF: none. 70-7F are unused, and 80-FF belong to the expansion bus. Where a model has other [`Circuits`] at an
    /// address, they answer in the same way as a device on this bus.
    Expansion,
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
    pub const PRINTER_WAITING: u8 = 1 << 1; // Only on the PC-8001 (see [`super::Circuits::status_bit_1`])
    pub const CARRIER: u8 = 1 << 2;
    pub const EXPANSION: u8 = 1 << 3; // Active low
    pub const CALENDAR_DATA: u8 = 1 << 4;
    pub const VERTICAL_RETRACE: u8 = 1 << 5;
    pub const UNUSED: u8 = 0b1100_0000;
}

/// The circuits of a machine that are not the same on every model: its memory, its graphics, and those that are
/// connected to the expansion bus.
pub trait Circuits: Mixer {
    /// Returns the peripheral that an I/O address selects on the board.
    fn port(&self, address: u8) -> Port;

    /// Updates the circuits on a rising edge of the CPU clock, given the outputs that the CPU had before it, whether a
    /// WAIT state was requested, and whether the CRT controller is in a vertical retrace. Returns whether a WAIT state
    /// is requested from now on.
    fn rising_edge(&mut self, cpu: &Outputs, is_waiting: bool, is_vertical_retrace: bool) -> bool;

    /// Returns whether [`Self::clock_edge`] has anything to update. It is not called otherwise.
    fn has_expansion(&self) -> bool;

    /// Updates the circuits, or the device on the expansion bus, after an edge of the CPU clock, given the number of
    /// clock cycles that have elapsed, the state of the bus after this edge and after the previous one, and the outputs
    /// of the CRT controller and of the USART that can request interrupts. Returns the signals that they drive, such as
    /// the data of the I/O ports that they answer.
    fn clock_edge(
        &mut self,
        time: u64,
        bus: &BusOutputs,
        previous: &BusOutputs,
        is_vertical_retrace: bool,
        rxrdy: bool,
        speaker: &mut Speaker,
    ) -> BusInputs;

    /// Returns the value that memory outputs at an address, given the inputs of the expansion bus.
    fn read_memory(&self, address: u16, bus: &BusInputs) -> u8;

    /// Returns the value that the DMA controller reads from memory.
    fn read_dma(&self, address: u16, bus: &BusInputs) -> u8;

    fn write_memory(&mut self, address: u16, value: u8);

    /// Writes to an I/O port. This happens for every address, before the peripheral on the board receives the data.
    fn write_port(&mut self, address: u8, data: u8, video: &mut Video, monitor: &mut Monitor);

    /// Returns bit 1 of port 40, given whether the printer has yet to acknowledge data.
    fn status_bit_1(&self, is_printer_waiting: bool) -> bool;

    /// Returns the keys that a joystick presses in a row of the keyboard.
    fn joystick_keys(&self, row: u8) -> u8;

    /// Drives the inputs of the speaker that belong to these circuits up to the given number of clock cycles.
    fn update_speaker(&mut self, time: u64, speaker: &mut Speaker);
}

/// The other parts of the board that vary between models.
pub struct Variant {
    /// The PCG-8100 or the PCG-8200, if any.
    pub pcg: Option<pcg::Model>,
    pub calendar: calendar::Upd1990,
    pub serial: SerialInterface,
    pub divider: Divider,
    /// The number of inputs of the speaker. The first one is the tone of the board.
    pub speaker_channels: usize,
    /// Whether writes can also have WAIT states, which only happens on the PC-8001mkIISR.
    pub has_write_wait: bool,
    /// Whether port 10 is made of transparent latches, as on the PC-8001. On the other machines, a reset clears the
    /// outputs of ports 10 and 40.
    pub has_transparent_latches: bool,
}

/// The board of a machine, excluding the CPU.
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Board<C> {
    pub circuits: C,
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

    /// The outputs of the CPU after the last clock edge. IC39 gates IORQ with RD and WR into IOR and IOW.
    cpu: Outputs,
    /// The request for a WAIT state (IC43).
    wait: bool,
    /// The same as in [`Variant`].
    has_write_wait: bool,
    has_transparent_latches: bool,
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
    bus_outputs: BusOutputs,
    bus_inputs: BusInputs,
}

impl<C: Circuits> Board<C> {
    /// Returns a board that was just powered on, with the given contents in its character generator.
    ///
    /// The state of the output latches that a reset does not clear is unknown on a real machine until they are first
    /// written to. They start out as zeros here.
    pub fn new(circuits: C, characters: &[u8; CHARACTER_ROM_SIZE], variant: Variant) -> Self {
        let mut board = Self {
            circuits,
            dmac: dma::I8257::default(),
            crtc: crtc::Upd3301::default(),
            video: Video::new(characters),
            pcg: variant.pcg.map(|model| Box::new(Pcg8100::new(model))),
            monitor: Monitor::default(),
            serial: variant.serial,
            calendar: Domain::new(variant.calendar),
            keyboard: Keyboard::default(),
            reset: ResetCircuit::default(),
            video_clock: VideoClock::default(),
            divider: variant.divider,
            speaker: Speaker::new(SAMPLE_RATE, variant.speaker_channels),
            recorder_speaker: Speaker::new(SAMPLE_RATE, 1),
            elapsed_edges: 0,
            is_speaker_on: false,
            is_recorder_speaker_on: false,
            last_speaker_edge: 0,
            cpu: Outputs::default(),
            wait: false,
            has_write_wait: variant.has_write_wait,
            has_transparent_latches: variant.has_transparent_latches,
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
            bus_outputs: BusOutputs::default(),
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
        let (circuits, monitor) = (&mut self.circuits, &mut self.monitor);
        self.video.advance(dots, &mut self.crtc, self.pcg.as_deref(), circuits, monitor);
        self.calendar.elapse(CPU_EDGE);

        let previous = std::mem::replace(&mut self.cpu, pins.into());
        if let Some(pcg) = &mut self.pcg {
            // The unit answers some read cycles itself.
            self.cpu.rd &= !pcg.clock_edge(pins, &self.video.characters[0]);
        }
        self.update_reset(!previous.m1 && self.cpu.m1);
        self.update_dma();
        // The flip-flop that requests WAIT states is held in reset outside of read cycles, except on the PC-8001mkIISR.
        self.wait &= self.cpu.rd | self.has_write_wait;
        self.update_expansion(pins);

        if self.cpu.mreq && self.cpu.rd {
            // Neither the address nor the contents of memory change during a read cycle.
            if !previous.rd {
                pins.data.set(self.read_memory(self.cpu.address) & self.bus_data());
            }
        } else if self.cpu.mreq && self.cpu.wr {
            self.circuits.write_memory(self.cpu.address, self.cpu.data);
        } else if self.cpu.is_io_read() {
            self.read_port(pins, !previous.is_io_read());
        } else if self.cpu.iorq && self.cpu.m1 {
            // The board has no source of interrupts, so the vector comes from the circuits on the expansion bus.
            pins.data.set(self.bus_data());
        }
        if previous.is_io_read() && !self.cpu.is_io_read() {
            self.end_port_read(&previous);
        }
        self.write_port(&previous);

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

        pins.busrq.set(self.dmac.outputs().hrq || self.bus_inputs.busrq);
        // The WAIT signals of the board and of the expansion bus are combined by an AND gate, as they are active low
        // (IC9).
        pins.wait.set(self.wait || self.bus_inputs.wait);
        pins.int.set(self.bus_inputs.int);
        pins.nmi.set(self.bus_inputs.nmi);
        pins.reset.set(self.reset.is_active());
    }

    /// Updates the circuits on the expansion bus, if any, with the outputs of the CPU after the last clock edge, along
    /// with the signals that they drive.
    fn update_expansion(&mut self, pins: &PinSet) {
        if !self.circuits.has_expansion() {
            return;
        }
        let previous = self.bus_outputs;
        self.bus_outputs = BusOutputs {
            cpu: self.cpu,
            reset: self.reset.is_active(),
            clock: pins.clk.get(),
            // SCLOCK is the first output of IC87 (p. 7).
            sclock: self.divider.sclock(),
        };
        self.bus_inputs = self.circuits.clock_edge(
            self.elapsed_edges / 2,
            &self.bus_outputs,
            &previous,
            self.crtc.outputs().vrtc,
            self.serial.usart.rxrdy(),
            &mut self.speaker,
        );
    }

    /// Returns the value that the expansion bus puts on the data bus.
    fn bus_data(&self) -> u8 {
        self.bus_inputs.data.unwrap_or(FLOATING_BUS)
    }

    /// Updates synchronous circuits on a rising edge.
    fn rising_edge(&mut self) {
        self.wait = self.circuits.rising_edge(&self.cpu, self.wait, self.crtc.outputs().vrtc);
        self.dma_request = self.crtc.drq();
        // READY is always active.
        self.dmac.rising_edge(true);
    }

    /// Updates synchronous circuits on a falling edge.
    fn falling_edge(&mut self) {
        // Only channel 2 is used.
        self.dmac.falling_edge([false, false, self.dma_request, false], self.cpu.busack);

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
    /// Transfers in the other direction do nothing. The memory write output of the DMA controller is not connected on
    /// the PC-8001 (p. 5). On the PC-8001mkII, it leads to the slots (PS, IC34), and is taken not to reach the RAM.
    fn transfer_byte(&mut self) {
        let outputs = self.dmac.outputs();
        if let Some(lower_address) = outputs.address.filter(|_| outputs.memr) {
            let address = u16::from_be_bytes([self.dma_upper_address, lower_address]);
            self.crtc.write_dma(self.circuits.read_dma(address, &self.bus_inputs));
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
            if !self.has_transparent_latches && (self.printer_data, self.control) != (0, 0) {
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
        let address = self.cpu.port();
        let value = match self.circuits.port(address) {
            Port::Keyboard => {
                self.keyboard.read(address, self.circuits.joystick_keys(address & 0x0F))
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
        match self.circuits.port(address) {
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
        if self.cpu.is_io_write() {
            let port = self.circuits.port(self.cpu.port());
            if self.has_transparent_latches && port == Port::PrinterData {
                self.printer_data = self.cpu.data;
                self.update_calendar();
            }
            return;
        }
        let Some((address, data)) = self.cpu.ended_io_write(previous) else {
            return;
        };
        self.circuits.write_port(address, data, &mut self.video, &mut self.monitor);
        match self.circuits.port(address) {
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
            (status::PRINTER_WAITING, self.circuits.status_bit_1(self.is_printer_waiting)),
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
        self.video.set_settings(settings, &self.circuits, &mut self.monitor);
    }

    pub fn read_memory(&self, address: u16) -> u8 {
        self.circuits.read_memory(address, &self.bus_inputs)
    }

    pub fn is_vertical_retrace(&self) -> bool {
        self.crtc.outputs().vrtc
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
        self.circuits.update_speaker(self.elapsed_edges / 2, &mut self.speaker);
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
