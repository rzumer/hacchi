//! The circuits that connect the CPU to memory and peripherals.

use super::clock::{Clock, Divider};
use super::keyboard::Keyboard;
use super::reset::ResetCircuit;
use super::serial::{SerialInputs, SerialInterface, SerialOutputs, SerialRate};
use super::video::{Settings, Video, CHARACTER_ROM_SIZE};
use super::{Configuration, Ram, ROM_SIZE, ROM_SOCKETS};
use crate::calendar;
use crate::cpu::io::PinSet;
use crate::crtc;
use crate::dma;
use crate::memory::{MemoryChip, MemoryController};
use crate::monitor::Monitor;
use crate::printer::Pc8023;
use crate::speaker::Speaker;

/// The value read when nothing drives the data bus.
///
/// The CPU reads the bus through a buffer (IC21), whose inputs are joined by those of the output latches (IC14, IC15,
/// IC26 and IC27). The schematic does not show any pull-up resistors, but the inputs of such LS-TTL chips supply current
/// themselves, and are only low when something draws it. No measurement on a real machine was found to confirm it.
const FLOATING_BUS: u8 = 0xFF;

/// The names of the memory chips, after their position on the board. There are 8 RAM chips of 16 kbit in a bank.
const ROM_NAMES: [&str; ROM_SOCKETS] = ["IC10", "IC11", "IC12", "IC13"];
const RAM_NAMES: [&str; 2] = ["RAM1-8", "RAM9-16"];
/// The size of a bank of RAM in bytes, and the address of the first one. The other one follows it.
const RAM_SIZE: usize = 0x4000;
const RAM_ADDRESS: u16 = 0x8000;

/// The outputs of the CPU that matter to synchronous circuits.
#[derive(Clone, Copy, Default)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
struct CpuOutputs {
    address: u16,
    data: u8,
    m1: bool,
    rd: bool,
    /// IORQ and RD, or IOR (IC39).
    io_read: bool,
    /// IORQ and WR, or IOW (IC39).
    io_write: bool,
    busack: bool,
}

impl From<&PinSet> for CpuOutputs {
    fn from(pins: &PinSet) -> Self {
        Self {
            address: pins.address.get(),
            data: pins.data.get(),
            m1: pins.m1.get(),
            rd: pins.rd.get(),
            io_read: pins.iorq.get() && pins.rd.get(),
            io_write: pins.iorq.get() && pins.wr.get(),
            busack: pins.busack.get(),
        }
    }
}

/// The peripheral selected by an I/O address.
///
/// A7 tells internal ports from those of the expansion bus (IC16), and a decoder selects a peripheral from A4-A6 (IC17).
/// Each one occupies a block of 16 addresses as a result, where its registers are repeated. PC-Techknow 8000 (p. 246)
/// and PC-8001活用研究 (p. 326) list these addresses as images of the documented ones.
#[derive(Clone, Copy, PartialEq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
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

impl From<u16> for Port {
    fn from(address: u16) -> Self {
        match address >> 4 & 0x0F {
            0x0 => Port::Keyboard,
            0x1 => Port::PrinterData,
            0x2 => Port::Usart,
            0x3 => Port::Settings,
            0x4 => Port::Control,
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
    memory: MemoryController<u16>,
    dmac: dma::I8257,
    crtc: crtc::Upd3301,
    video: Video,
    monitor: Monitor,
    serial: SerialInterface,
    calendar: calendar::Upd1990,
    keyboard: Keyboard,
    reset: ResetCircuit,

    video_clock: Clock,
    calendar_clock: Clock,
    speaker: Speaker,
    /// The number of clock edges after which the serial interface is updated next, which is when the value of the
    /// divider changes.
    serial_edges: u64,
    /// The input of the speaker, and the number of clock edges that had elapsed when the speaker last received it.
    is_speaker_on: bool,
    speaker_edges: u64,
    elapsed_edges: u64,

    /// The outputs of the CPU after the last clock edge.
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
    printer: Option<Pc8023>,
}

impl Board {
    /// Returns a board that was just powered on, with the given contents in its ROM sockets and in its character
    /// generator.
    ///
    /// The ROM sockets take up the lower half of the memory map. The upper half is made for two banks of RAM, of which
    /// the base model only has the one at the top (schematic, p. 3). The sockets of the other one (RAM1-8), from address
    /// 8000, are empty unless the machine has 32 KB.
    ///
    /// The contents of memory and the state of the output latches, which are not reset, are unknown on a real machine
    /// until they are first written to. They start out as zeros here.
    pub fn new(
        roms: [Option<MemoryChip>; ROM_SOCKETS],
        characters: &[u8; CHARACTER_ROM_SIZE],
        configuration: Configuration,
    ) -> Self {
        let mut memory = MemoryController::new();
        memory.on_read_out_of_bounds = Box::new(|_| FLOATING_BUS);

        for ((address, name), rom) in (0..).step_by(ROM_SIZE).zip(ROM_NAMES).zip(roms) {
            if let Some(rom) = rom {
                memory.chips.insert(name, rom);
                memory.map.insert(address..=address + (ROM_SIZE as u16 - 1), name);
            }
        }
        let banks = match configuration.ram {
            Ram::Kb16 => 1,
            Ram::Kb32 => 2,
        };
        // The base model has the bank at the top, which is the last one.
        for (index, name) in RAM_NAMES.into_iter().enumerate().skip(RAM_NAMES.len() - banks) {
            let address = RAM_ADDRESS + (index * RAM_SIZE) as u16;
            memory.chips.insert(name, MemoryChip::new(RAM_SIZE));
            memory.map.insert(address..=address + (RAM_SIZE as u16 - 1), name);
        }

        let mut board = Self {
            memory,
            dmac: dma::I8257::default(),
            crtc: crtc::Upd3301::default(),
            video: Video::new(characters),
            monitor: Monitor::new(),
            serial: SerialInterface::default(),
            calendar: calendar::Upd1990::default(),
            keyboard: Keyboard::default(),
            reset: ResetCircuit::default(),
            video_clock: Clock::video(),
            calendar_clock: Clock::calendar(),
            speaker: Speaker::new(Clock::CPU_EDGES_PER_SECOND, super::SAMPLE_RATE),
            serial_edges: 2 * (Divider::PERIOD - 1),
            is_speaker_on: false,
            speaker_edges: 0,
            elapsed_edges: 0,
            cpu: CpuOutputs::default(),
            wait: false,
            dma_request: false,
            dma_upper_address: 0,
            printer_data: 0,
            settings: 0,
            control: 0,
            is_printer_waiting: false,
            printer: None,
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
        self.video.advance(self.video_clock.tick(), &mut self.crtc, &mut self.monitor);
        for _ in 0..self.calendar_clock.tick() {
            self.calendar.tick();
        }

        let previous = std::mem::replace(&mut self.cpu, pins.into());
        self.update_reset(!previous.m1 && self.cpu.m1);
        self.update_dma();
        // The flip-flop that requests WAIT states is held in reset outside of read cycles.
        self.wait &= self.cpu.rd;

        if pins.mreq.get() && pins.rd.get() {
            // Neither the address nor the contents of memory change during a read cycle.
            if !previous.rd {
                pins.data.set(self.read_memory(self.cpu.address));
            }
        } else if pins.mreq.get() && pins.wr.get() {
            self.memory.write_byte(self.cpu.address, self.cpu.data);
        } else if self.cpu.io_read {
            self.read_port(pins, !previous.io_read);
        } else if pins.iorq.get() && pins.m1.get() {
            // There is no interrupting device without an expansion.
            pins.data.set(FLOATING_BUS);
        }
        if previous.io_read && !self.cpu.io_read {
            self.end_port_read(&previous);
        }
        self.write_port(&previous);

        if let Some(printer) = &mut self.printer {
            let was_acknowledging = printer.is_acknowledging();
            printer.tick(self.printer_data, self.control & control::PRINTER_STROBE == 0);
            // The flip-flop is cleared when the ACK signal begins, unless the strobe signal is still active.
            if printer.is_acknowledging() && !was_acknowledging {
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
            self.update_speaker();
            self.is_speaker_on = is_speaker_on;
        }

        pins.busrq.set(self.dmac.outputs().hrq);
        pins.wait.set(self.wait);
        pins.reset.set(self.reset.is_active());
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
        let is_upper_half = self.cpu.address & 0x8000 != 0;
        self.wait = !self.wait && self.cpu.rd && (self.cpu.m1 || !is_upper_half);

        self.dma_request = self.crtc.drq();
        // READY is always active.
        self.dmac.rising_edge(true);
    }

    /// Updates synchronous circuits on a falling edge.
    fn falling_edge(&mut self) {
        // Only channel 2 is used.
        self.dmac.falling_edge([false, false, self.dma_request, false], self.cpu.busack);

        // The divider of the serial interface changes at the end of each of its periods.
        if self.elapsed_edges == self.serial_edges {
            self.serial_edges += 2 * Divider::PERIOD;
            self.serial.set_divider(Divider::value(self.elapsed_edges / 2));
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
    /// Transfers in the other direction are not possible, since the memory write output of the DMA controller is not
    /// connected.
    fn transfer_byte(&mut self) {
        let outputs = self.dmac.outputs();
        if let Some(lower_address) = outputs.address.filter(|_| outputs.memr) {
            let address = u16::from_be_bytes([self.dma_upper_address, lower_address]);
            self.crtc.write_dma(self.memory.read_byte(address));
        }
    }

    /// Updates the reset circuit, and the peripherals that it is connected to. The CRT controller does not have
    /// a reset input, and the output latches do not make use of theirs.
    fn update_reset(&mut self, is_fetch_starting: bool) {
        self.reset.clock_edge(is_fetch_starting);

        if self.reset.is_active() {
            self.dmac.reset();
            self.serial.usart.reset();
            self.is_printer_waiting = false;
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
        let value = match Port::from(self.cpu.address) {
            Port::Keyboard => self.keyboard.read(address),
            Port::Control => self.status(),
            Port::Usart if is_starting => self.serial.usart.read(address),
            Port::Crtc if is_starting => self.crtc.start_read(address),
            Port::Dmac if is_starting => self.dmac.start_read(address),
            Port::Usart | Port::Crtc | Port::Dmac => return,
            Port::PrinterData | Port::Settings | Port::Expansion => FLOATING_BUS,
        };
        pins.data.set(value);
    }

    /// Applies the effects of an I/O read cycle that has just ended, given the outputs that the CPU had during it.
    fn end_port_read(&mut self, previous: &CpuOutputs) {
        let address = previous.address as u8;
        match Port::from(previous.address) {
            Port::Crtc => self.crtc.end_read(address),
            Port::Dmac => self.dmac.end_read(address),
            _ => {}
        }
    }

    /// Applies the effects of an I/O write cycle.
    ///
    /// Most peripherals take the data at the end of the write signal. Only port 10 is made of transparent latches, which
    /// follow the data bus for as long as it is active.
    fn write_port(&mut self, previous: &CpuOutputs) {
        if self.cpu.io_write {
            if Port::from(self.cpu.address) == Port::PrinterData {
                self.printer_data = self.cpu.data;
                self.update_calendar();
            }
            return;
        }
        if !previous.io_write {
            return;
        }

        let &CpuOutputs { address, data, .. } = previous;
        match Port::from(address) {
            Port::Usart => self.serial.usart.write(address as u8, data),
            Port::Settings => {
                self.settings = data;
                self.serial.set_settings(data);
                self.update_video();
            }
            Port::Control => {
                self.control = data;
                self.update_printer();
                self.update_calendar();
                self.update_video();
            }
            Port::Crtc => self.crtc.write(address as u8, data),
            Port::Dmac => self.dmac.write(address as u8, data),
            Port::Keyboard | Port::PrinterData | Port::Expansion => {}
        }
    }

    /// Returns the status signals that are read from port 40.
    fn status(&self) -> u8 {
        let signals = [
            // The input of the buffer is left floating when there is no printer, which makes it high.
            (status::PRINTER_BUSY, self.printer.as_ref().is_none_or(Pc8023::is_busy)),
            (status::PRINTER_WAITING, self.is_printer_waiting),
            (status::CARRIER, self.serial.carrier()),
            // A resistor pulls the line up when there is no expansion unit (p. 2).
            (status::EXPANSION, true),
            (status::CALENDAR_DATA, self.calendar.data_out()),
            (status::VERTICAL_RETRACE, self.is_vertical_retrace()),
            (status::UNUSED, FLOATING_BUS != 0),
        ];

        signals.iter().filter(|(_, is_set)| *is_set).fold(0, |status, (signal, _)| status | signal)
    }

    /// Updates the inputs of the calendar, which shares the data lines of the printer (IC33, p. 4).
    /// It is always selected, and its output is always enabled.
    fn update_calendar(&mut self) {
        self.calendar.set_inputs(calendar::Inputs {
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
        self.video.set_settings(settings, &self.crtc, &mut self.monitor);
    }

    pub fn read_memory(&self, address: u16) -> u8 {
        self.memory.read_byte(address)
    }

    pub fn is_vertical_retrace(&self) -> bool {
        self.crtc.outputs().vrtc
    }

    pub fn elapsed_edges(&self) -> u64 {
        self.elapsed_edges
    }

    pub fn monitor(&self) -> &Monitor {
        &self.monitor
    }

    pub fn connect_printer(&mut self) {
        // The printer is not selected when it is turned on, until its SEL switch is pressed.
        let mut printer = Pc8023::new(Clock::CPU_EDGES_PER_SECOND);
        printer.press_select();
        self.printer = Some(printer);
    }

    /// Returns the contents of the RAM, one bank after the other in the order of their addresses.
    #[cfg(feature = "state")]
    pub fn ram(&self) -> Vec<u8> {
        let banks = RAM_NAMES.iter().filter_map(|name| self.memory.chips.get(name));
        banks.flat_map(|bank| bank[0..RAM_SIZE].to_vec()).collect()
    }

    /// Returns a number that identifies the contents of the ROM sockets, so that a saved state is only restored with
    /// the ROMs that it was made with. It is an FNV-1a hash of the contents of each socket in turn.
    #[cfg(feature = "state")]
    pub fn rom_checksum(&self) -> u64 {
        let mut checksum = 0xCBF2_9CE4_8422_2325u64;
        let mut add =
            |byte: u8| checksum = (checksum ^ u64::from(byte)).wrapping_mul(0x0100_0000_01B3);
        for name in ROM_NAMES {
            match self.memory.chips.get(name) {
                Some(rom) => rom[0..ROM_SIZE].iter().for_each(|byte| add(*byte)),
                None => add(0),
            }
        }
        checksum
    }

    /// Takes the state of another board and the given contents of the RAM, and keeps its own ROMs.
    #[cfg(feature = "state")]
    pub fn restore(&mut self, mut state: Self, ram: &[u8]) {
        std::mem::swap(&mut state.memory, &mut self.memory);
        state.video.set_characters(self.video.characters());
        let mut contents = ram.chunks_exact(RAM_SIZE);
        for name in RAM_NAMES {
            if let Some(bank) = state.memory.chips.get_mut(name) {
                bank[0..RAM_SIZE].copy_from_slice(contents.next().unwrap_or(&[0; RAM_SIZE]));
            }
        }
        *self = state;
    }

    pub fn disconnect_printer(&mut self) {
        self.printer = None;
    }

    pub fn printer(&mut self) -> Option<&mut Pc8023> {
        self.printer.as_mut()
    }

    pub fn set_serial_inputs(&mut self, inputs: SerialInputs) {
        self.serial.set_connector(inputs);
    }

    pub fn serial_outputs(&self) -> SerialOutputs {
        self.serial.connector_outputs()
    }

    pub fn set_serial_rate(&mut self, rate: SerialRate) {
        self.serial.set_connector_rate(rate);
    }

    pub fn tape_output(&self) -> bool {
        self.serial.tape_output()
    }

    pub fn set_tape_input(&mut self, level: bool) {
        self.serial.set_tape_input(level);
    }

    pub fn is_tape_motor_on(&self) -> bool {
        self.serial.is_motor_on()
    }

    pub fn speaker(&mut self) -> &mut Speaker {
        self.update_speaker();
        &mut self.speaker
    }

    /// Tells the speaker about its input since the last time. This is only done when the input changes, or when
    /// the speaker is accessed, since it changes far less often than the clock.
    fn update_speaker(&mut self) {
        self.speaker.drive(self.is_speaker_on, self.elapsed_edges - self.speaker_edges);
        self.speaker_edges = self.elapsed_edges;
    }

    pub fn is_picture_complete(&self) -> bool {
        self.video.is_vertical_retrace()
    }

    pub fn keyboard(&mut self) -> &mut Keyboard {
        &mut self.keyboard
    }

    pub fn set_reset_button(&mut self, is_pressed: bool) {
        self.reset.set_button(is_pressed);
    }
}
