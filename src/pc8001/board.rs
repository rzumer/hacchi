//! The circuits that connect the CPU to memory and peripherals.

use super::clock::{Divider, VideoClock, CPU_EDGE};
use super::expansion::{BusInputs, BusOutputs, Device, DiskPort, Unit};
use super::keyboard::Keyboard;
use super::memory::Memory;
use super::mk2::Mk2;
use super::plotter::PrinterPortDevice;
use super::reset::ResetCircuit;
use super::serial::SerialInterface;
use super::video::{Settings, Video, CHARACTER_ROM_SIZE};
use super::{Configuration, Model, Ram, ROM_SIZE, ROM_SOCKETS};
use crate::calendar;
use crate::clock::Domain;
use crate::cpu::io::{Outputs as CpuOutputs, PinSet};
use crate::crtc;
use crate::disk_unit::Pc8031;
use crate::dma;
use crate::monitor::Monitor;
use crate::pcg::Pcg8100;
use crate::speaker::Speaker;
use crate::tape::{Mode, Recorder};

/// The value read when nothing drives the data bus.
///
/// The CPU reads the bus through a buffer (IC21), whose inputs are joined by those of the output latches (IC14, IC15,
/// IC26 and IC27). The schematic does not show any pull-up resistors, but the inputs of such LS-TTL chips supply current
/// themselves, and are only low when something draws it. The PC-8001mkII has such inputs on the data bus of its CPU as
/// well (PS, see [`super::mk2`], IC28 and IC31). No measurement on either machine was found to confirm it, but unused
/// ports read FF on a PC-8801FH (<https://github.com/MiSTer-devel/PC88_MiSTer/pull/239>).
///
/// When a device on the expansion bus drives the data bus at the same time as the board, which working hardware never
/// does, the result is taken to be the AND of both. A low output wins, as LS-TTL outputs sink more current at a low
/// level than they source at a high one: 24 mA against 2.6 mA for the 74LS367 that buffers the status of port 40
/// (IC25), and against 15 mA for a 74LS245 (Texas Instruments, SN74LS367A and SN74LS245 data sheets).
pub(super) const FLOATING_BUS: u8 = 0xFF;

/// The peripheral selected by an I/O address.
///
/// A7 tells internal ports from those of the expansion bus (IC16), and a decoder selects a peripheral from A4-A6 (IC17).
/// Each one occupies a block of 16 addresses as a result, where its registers are repeated, except for the keyboard and
/// the DMA controller, which decode A0-A3. PC-8001活用研究 (p. 326) lists all these images of the documented addresses,
/// and PC-Techknow 8000 (p. 245 and 246) those of ports 10 to 40.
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
    /// Returns the port at an address. On the PC-8001mkII, the CRT controller is only at 50-57.
    fn new(address: u8, is_mk2: bool) -> Self {
        match address >> 4 {
            0x0 => Port::Keyboard,
            0x1 => Port::PrinterData,
            0x2 => Port::Usart,
            0x3 => Port::Settings,
            0x4 => Port::Control,
            0x5 if is_mk2 && address & 0x8 != 0 => Port::Expansion,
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

/// The signals controlled by port 40 (IC26). The others are not connected.
mod control {
    pub const PRINTER_STROBE: u8 = 1 << 0; // Active low
    pub const CALENDAR_STROBE: u8 = 1 << 1;
    pub const CALENDAR_CLOCK: u8 = 1 << 2;
    pub const CHARACTER_CLOCK_SYNC: u8 = 1 << 3;
    pub const SPEAKER: u8 = 1 << 5;
}

/// The signals read from port 40 (IC25). The buffer only has 6 outputs, so the last two bits are left floating.
mod status {
    pub const PRINTER_BUSY: u8 = 1 << 0;
    pub const PRINTER_WAITING: u8 = 1 << 1;
    pub const CARRIER: u8 = 1 << 2;
    pub const EXPANSION: u8 = 1 << 3; // Active low
    pub const CALENDAR_DATA: u8 = 1 << 4;
    pub const VERTICAL_RETRACE: u8 = 1 << 5;
    pub const UNUSED: u8 = 0b1100_0000;
}

/// The board of the PC-8001, excluding the CPU.
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub(super) struct Board {
    /// The memory is saved apart from the rest of the state, so as to leave out the contents of the ROMs.
    #[cfg_attr(feature = "state", serde(skip))]
    pub memory: Memory,
    dmac: dma::I8257,
    crtc: crtc::Upd3301,
    pub video: Video,
    /// The PCG-8100, which is between the CPU and the board, or the PCG-8200 in a slot of a PC-8001mkII, if any. It takes
    /// the place of the character generator.
    pub pcg: Option<Box<Pcg8100>>,
    pub monitor: Monitor,
    pub serial: SerialInterface,
    /// The calendar, whose oscillator has its own crystal (X3).
    pub calendar: Domain<calendar::Upd1990>,
    pub keyboard: Keyboard,
    pub reset: ResetCircuit,

    video_clock: VideoClock,
    speaker: Speaker,
    /// The speaker of the cassette recorder. It also runs while there is no recorder, so that its samples always have
    /// the same times as those of the speaker of the machine.
    recorder_speaker: Speaker,
    pub elapsed_edges: u64,
    /// The number of clock edges after which the serial interface is updated next, which is when the value of the
    /// divider changes.
    next_serial_edge: u64,
    /// The number of clock edges between this update and the following one, if the divider becomes even or odd.
    serial_durations: [u64; 2],
    /// The inputs of the two speakers, and the number of clock edges that had elapsed when they last received them.
    is_speaker_on: bool,
    is_recorder_speaker_on: bool,
    last_speaker_edge: u64,

    /// The outputs of the CPU after the last clock edge. IC39 gates IORQ with RD and WR into IOR and IOW.
    cpu: CpuOutputs,
    /// The request for a WAIT state (IC43).
    wait: bool,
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
    /// The cassette recorder, if any. Saved states leave it out, as they would hold its whole tape.
    #[cfg_attr(feature = "state", serde(skip))]
    recorder: Option<Recorder>,
    /// The number of clock edges that had elapsed when the recorder was last updated, and that after which the signal
    /// of its tape changes next.
    last_tape_edge: u64,
    next_tape_edge: u64,
    /// The device on the expansion bus, or the additional circuits of a PC-8001mkII, which has slots instead. Both see
    /// the same signals of the board and drive the same ones.
    pub expansion: Option<Unit>,
    pub mk2: Option<Box<Mk2>>,
    bus_outputs: BusOutputs,
    bus_inputs: BusInputs,
}

impl Board {
    /// Returns a board that was just powered on, with the given contents in its ROM sockets and in its character
    /// generator.
    ///
    /// The contents of memory and the state of the output latches that a reset does not clear are unknown on a real
    /// machine until they are first written to. They start out as zeros here.
    pub fn new(
        roms: [Option<&[u8; ROM_SIZE]>; ROM_SOCKETS],
        characters: &[u8; CHARACTER_ROM_SIZE],
        model: Model,
    ) -> Self {
        let (pc8001, mk2, calendar) = match model {
            Model::Pc8001(pc8001) => (pc8001, None, calendar::Upd1990::default()),
            Model::Pc8001Mk2(mk2) => (
                Configuration { ram: Ram::Kb32, expansion: None, pcg: None },
                Some(Box::new(Mk2::new(mk2))),
                calendar::Upd1990::with_battery(),
            ),
        };
        // Bit 0 of the divider only has a use on the PC-8001mkII, so its changes are skipped on the PC-8001.
        let [even, odd] = Divider::DURATIONS.map(|cycles| 2 * cycles);
        let serial_durations = if mk2.is_some() { [even, odd] } else { [even + odd, 0] };
        let mut board = Self {
            memory: Memory::new(roms, pc8001.ram),
            dmac: dma::I8257::default(),
            crtc: crtc::Upd3301::default(),
            video: Video::new(characters),
            pcg: model.pcg().map(|model| Box::new(Pcg8100::new(model))),
            monitor: Monitor::default(),
            serial: SerialInterface::new(mk2.is_some()),
            calendar: Domain::new(calendar),
            keyboard: Keyboard::default(),
            reset: ResetCircuit::default(),
            video_clock: VideoClock::default(),
            speaker: Speaker::new(super::SAMPLE_RATE, 1),
            recorder_speaker: Speaker::new(super::SAMPLE_RATE, 1),
            elapsed_edges: 0,
            next_serial_edge: serial_durations[0] - 2,
            serial_durations,
            is_speaker_on: false,
            is_recorder_speaker_on: false,
            last_speaker_edge: 0,
            cpu: CpuOutputs::default(),
            wait: false,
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
    /// Synchronous circuits act on the state that signals had before the edge. Then, the other ones follow the resulting
    /// changes, as they settle before the next edge.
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

        let previous = std::mem::replace(&mut self.cpu, pins.into());
        if let Some(pcg) = &mut self.pcg {
            // The unit answers some read cycles itself.
            self.cpu.rd &= !pcg.clock_edge(pins, self.video.characters());
        }
        self.update_reset(!previous.m1 && self.cpu.m1);
        self.update_dma();
        // The flip-flop that requests WAIT states is held in reset outside of read cycles.
        self.wait &= self.cpu.rd;
        let expansion = self.update_expansion(pins);

        if pins.mreq.get() && pins.rd.get() {
            // Neither the address nor the contents of memory change during a read cycle.
            if !previous.rd {
                pins.data.set(self.read_memory(self.cpu.address) & self.bus_data());
            }
        } else if pins.mreq.get() && pins.wr.get() {
            let (address, data) = (self.cpu.address, self.cpu.data);
            if !self.mk2.as_mut().is_some_and(|mk2| mk2.write(address, data)) {
                self.memory.write(address, data);
            }
        } else if self.cpu.is_io_read() {
            self.read_port(pins, !previous.is_io_read());
        } else if pins.iorq.get() && pins.m1.get() {
            // The board has no source of interrupts, and leaves the vector to the expansion bus.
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
        // This signal switches a transistor that drives the speaker through a transformer (TR1). The capacitor in
        // between would cut a level that is held for more than a few milliseconds (C2, 2.2 µF, with R3 and R4), but
        // the tone never lasts for more than 208 µs. With the values of the parts list, the transistor gets 1.6 mA
        // or more whenever the signal is high, which is enough to switch it on. The current of the speaker is
        // therefore this signal. What the transformer and the speaker make of it is not emulated, for lack of their
        // characteristics.
        let is_speaker_on =
            self.control & control::SPEAKER != 0 && Divider::tone(self.elapsed_edges / 2);
        if is_speaker_on != self.is_speaker_on {
            self.update_speakers();
            self.is_speaker_on = is_speaker_on;
        }

        pins.busrq.set(self.dmac.outputs().hrq || expansion.busrq);
        // The WAIT signals of the board and of the expansion bus are combined by an AND gate, as they are active low
        // (IC9).
        pins.wait.set(self.wait || expansion.wait);
        pins.int.set(expansion.int);
        pins.nmi.set(expansion.nmi);
        pins.reset.set(self.reset.is_active());
    }

    /// Updates the device on the expansion bus or the additional circuits of a PC-8001mkII, if any, with the outputs of
    /// the CPU after the last clock edge, and returns the signals that they drive.
    fn update_expansion(&mut self, pins: &PinSet) -> BusInputs {
        if self.expansion.is_none() && self.mk2.is_none() {
            return BusInputs::default();
        }
        let previous = self.bus_outputs;
        self.bus_outputs = BusOutputs {
            cpu: self.cpu,
            reset: self.reset.is_active(),
            clock: pins.clk.get(),
            // SCLOCK is the first output of IC87 (p. 7).
            sclock: Divider::sclock(self.elapsed_edges / 2),
        };
        let inputs = if let Some(expansion) = &mut self.expansion {
            expansion.clock_edge(&self.bus_outputs, &previous)
        } else if let Some(mk2) = &mut self.mk2 {
            let (vrtc, rxrdy) = (self.crtc.outputs().vrtc, self.serial.usart.rxrdy());
            mk2.clock_edge(&self.bus_outputs, &previous, vrtc, rxrdy)
        } else {
            BusInputs::default()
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
        // The circuit does not distinguish I/O read cycles: it only knows the RD output of the CPU, through a signal
        // of its own that both pages of the schematic name IRD, rather than the memory read signal that selects ROMs
        // next to it. Since the upper half of the address is then either the A or the B register, I/O reads also get
        // an additional WAIT state if it is lower than 80h. This follows from the schematic alone: no document
        // mentions it, and no measurement of an I/O cycle on a real PC-8001 was found.
        //
        // The PC-8001mkII inserts one in opcode fetches, but not in other reads from memory, unless DIP switch 2 adds
        // it for the sake of slow ROMs (UM p. 12-3). The durations of two programs on a real one confirm this, 54.23 s
        // from RAM and 1930 s in BASIC, against 54.24 s and 1930.7 s here
        // (<http://web.archive.org/web/20040705001521/http://cdlmaster.ld.infoseek.co.jp:80/data88/bench88.htm>, 1).
        // With the switch on, opcode fetches are assumed to keep a single one, and I/O reads, which the manual does not
        // mention, to have none in either case. Both were measured on a PC-8801FH at 4 MHz, which has the same switch
        // and the same WAIT state in opcode fetches (<http://www7b.biglobe.ne.jp/~crazyunit/pc88.html>).
        let has_wait_state = self.cpu.m1
            || match &self.mk2 {
                None => self.cpu.address & 0x8000 == 0,
                Some(mk2) => mk2.has_memory_wait && self.cpu.mreq,
            };
        self.wait = !self.wait && self.cpu.rd && has_wait_state;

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
        if self.elapsed_edges == self.next_serial_edge {
            // The signal that the recorder receives may change.
            self.update_recorder();
            let time = self.elapsed_edges / 2;
            let divider = Divider::value(time);
            self.next_serial_edge += self.serial_durations[(divider & 1) as usize];
            self.serial.set_divider(divider, time);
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
        // The flip-flop that holds the request is cleared as soon as it is acknowledged. The DMA controller always finds
        // it inactive at the end of a transfer as a result, and releases the bus after every byte.
        self.dma_request &= !dack;
    }

    /// Completes the transfer of a byte from memory to the CRT controller.
    ///
    /// On the PC-8001, the read signal of the DMA controller only activates RAS for the second bank of RAM (IC36 and
    /// IC19, p. 3). The first bank needs the decoder that receives A14 (IC8), and this one the MREQ output of the CPU
    /// (IC28, p. 2), which has released the bus. Addresses 8000-BFFF are therefore read from C000-FFFF. The schematic
    /// of ASCII (December 1980, p. 133) has the same circuit, and Akira Kawamata warns that text can only be displayed
    /// from C000-FFFF (あなたの知らないN-BASICの真実, N-BASICでのVRAMアドレスの移動). ROMs can be read as well, although the book says
    /// otherwise, since they only need the read signal and the address (IC28 and IC8, p. 4).
    ///
    /// The PC-8001mkII has a single bank of 64 KB instead, which is read even while software selects the graphics RAM
    /// (see [`super::mk2`]).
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
    /// once, at the beginning, since their data sheets do not say whether the value can still change before the CPU
    /// takes it. The effects of the read itself are another matter. The DMA and CRT controllers apply them once it is
    /// over, in [`Self::end_port_read`], whereas the USART deactivates RxRDY on the leading edge of its RD input (Oki,
    /// MSM82C51A-2).
    fn read_port(&mut self, pins: &PinSet, is_starting: bool) {
        let address = self.cpu.address as u8;
        let value = match Port::new(address, self.mk2.is_some()) {
            Port::Keyboard => self.keyboard.read(address),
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
    fn end_port_read(&mut self, previous: &CpuOutputs) {
        let address = previous.port();
        match Port::new(address, self.mk2.is_some()) {
            Port::Crtc => self.crtc.end_read(address),
            Port::Dmac => self.dmac.end_read(address),
            _ => {}
        }
    }

    /// Applies the effects of an I/O write cycle.
    ///
    /// Most peripherals take the data at the end of the write signal. Only port 10 of the PC-8001 is made of
    /// transparent latches, which follow the data bus for as long as it is active.
    fn write_port(&mut self, previous: &CpuOutputs) {
        let is_mk2 = self.mk2.is_some();
        if self.cpu.is_io_write() {
            if !is_mk2 && Port::new(self.cpu.port(), is_mk2) == Port::PrinterData {
                self.printer_data = self.cpu.data;
                self.update_calendar();
            }
            return;
        }
        let Some((address, data)) = self.cpu.ended_io_write(previous) else {
            return;
        };
        if let Some(mk2) = &mut self.mk2 {
            // The graphics mode changes from the current dot.
            self.video.display_elapsed_dots(Some(&mk2.graphics), &mut self.monitor);
            mk2.write_port(address, data);
        }
        match Port::new(address, is_mk2) {
            Port::PrinterData => {
                self.printer_data = data;
                self.update_calendar();
            }
            Port::Usart => self.serial.usart.write(address, data),
            Port::Settings if is_mk2 && address & 1 != 0 => {}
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
    /// A ROM socket is selected by A13 and A14 when A15 is low, unless the expansion bus disables it (IC8 and IC6, p. 4).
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

    /// Returns the contents of the RAM, one bank after the other in the order of their addresses.
    #[cfg(feature = "state")]
    pub fn ram(&self) -> Vec<u8> {
        self.memory.ram_contents()
    }

    /// Returns a number that identifies the contents of the ROM sockets, so that a saved state is only restored with
    /// the ROMs that it was made with. It is an FNV-1a hash of the contents of each socket in turn.
    #[cfg(feature = "state")]
    pub fn rom_checksum(&mut self) -> u64 {
        let mut checksum = 0xCBF2_9CE4_8422_2325u64;
        let mut add =
            |byte: u8| checksum = (checksum ^ u64::from(byte)).wrapping_mul(0x0100_0000_01B3);
        for rom in &self.memory.roms {
            match rom {
                Some(rom) => rom.iter().for_each(|byte| add(*byte)),
                None => add(0),
            }
        }
        // The PROMs of the expansion unit and the firmware of the disk unit are ROMs as well.
        if let Some(expansion) = &self.expansion {
            expansion.proms().iter().for_each(|byte| add(*byte));
        }
        if let Some(mk2) = &self.mk2 {
            mk2.expansion_rom.iter().chain(&mk2.kanji_rom.contents).for_each(|byte| add(*byte));
        }
        if let Some(unit) = self.disk_unit() {
            unit.rom().iter().for_each(|byte| add(*byte));
        }
        checksum
    }

    /// Brings the scheduled parts up to date before the state is saved. The disk unit could not catch up when it is
    /// restored, as it does not have its firmware yet.
    #[cfg(feature = "state")]
    pub fn sync(&mut self) {
        self.calendar.sync();
        self.disk_unit();
    }

    /// Takes the state of another board and the given contents of the RAM, and keeps its own ROMs.
    #[cfg(feature = "state")]
    pub fn restore(&mut self, mut state: Self, ram: &[u8]) {
        std::mem::swap(&mut state.memory, &mut self.memory);
        state.video.set_characters(self.video.characters());
        state.memory.set_ram_contents(ram);
        if let (Some(expansion), Some(own)) = (&mut state.expansion, &self.expansion) {
            expansion.set_proms(own.proms());
        }
        if let (Some(mk2), Some(own)) = (&mut state.mk2, &mut self.mk2) {
            std::mem::swap(&mut mk2.expansion_rom, &mut own.expansion_rom);
            std::mem::swap(&mut mk2.kanji_rom.contents, &mut own.kanji_rom.contents);
        }
        if let (Some(unit), Some(own)) = (state.disk_unit(), self.disk_unit()) {
            unit.set_rom(own.rom());
        }
        let recorder = self.disconnect_recorder();
        *self = state;
        if let Some(recorder) = recorder {
            self.connect_recorder(recorder);
        }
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
    use crate::pc8001::clock::CPU_FREQUENCY;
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
            cpu: CpuOutputs {
                address: 0xE6,
                data: 0x01,
                iorq: true,
                wr: true,
                ..Default::default()
            },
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
