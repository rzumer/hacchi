//! The circuits that connect the CPU to memory and peripherals (K88 pp. 236-251, 259, 260 and 266).

use super::graphics;
use super::keyboard::Keyboard;
use super::memory::Memory;
use super::video::{Settings, Video};
use super::{Basic, Configuration, Roms};
use crate::calendar::{self, Upd1990};
use crate::circuits::bus::{BusOutputs, FLOATING_BUS};
use crate::circuits::clock::{Divider, CPU_EDGE};
use crate::circuits::disk_port::DiskPort;
use crate::circuits::interrupts::InterruptController;
use crate::circuits::kanji_rom::KanjiRom;
use crate::circuits::printer_port::PrinterPort;
use crate::circuits::reset::ResetCircuit;
use crate::circuits::serial::{self, SerialInterface};
use crate::circuits::slots::{Card, Slots};
use crate::clock::{Domain, Duration, MILLISECOND};
use crate::cpu::io::{Outputs, PinSet};
use crate::crtc::Upd3301;
use crate::dma::I8257;
use crate::monitor::{Monitor, ScanRate};
use crate::pcg::{self, Pcg8100};
use crate::speaker::{Speaker, SAMPLE_RATE};

/// The duration of the reset when the machine is powered on.
///
/// A resistor of 50 kΩ charges a capacitor of 10 µF until a comparator (µPC311) finds it above half of the supply
/// voltage, which two more resistors of 50 kΩ make (p. 237). This takes ln(2) times 0.5 s.
const POWER_ON_RESET: Duration = 347 * MILLISECOND;

/// The ports, which decoders select from the upper bits of the address (pp. 242, 246, 259 and 260). Most of them are
/// repeated as a result.
enum Port {
    /// 00-0F: the rows of the keyboard, for reads.
    Keyboard,
    /// 10-1F: the data sent to the printer and to the calendar, for writes.
    PrinterData,
    /// 20-2F: the USART.
    Usart,
    /// Even addresses of 30-3F: the settings of the text and of the serial interface, or the first DIP switches.
    Settings,
    /// Odd addresses of 30-3F: the settings of the memory and of the graphics, or the other DIP switches.
    Mode,
    /// 40-4F: various control signals for writes, and status signals for reads.
    Control,
    /// 50 and 51: the CRT controller.
    Crtc,
    /// 52: the colors of the background and of the border, for writes.
    Colors,
    /// 53: the parts of the picture that are hidden, for writes.
    Layers,
    /// 54-5B: the colors of the palette, for writes.
    Palette,
    /// 5C-5F: the planes of the graphics RAM, then the main RAM, which writing any value selects. Reads give the plane.
    Plane,
    /// 60-6F: the DMA controller.
    Dmac,
    /// Even addresses of 70-77: the page of the window on the main RAM.
    WindowPage,
    /// Odd addresses of 70-77: the 4th ROM.
    FourthRom,
    /// 78-7F: moves the window to the next page when any value is written.
    NextWindowPage,
    /// E6: the interrupts that are enabled, for writes. The interrupt controller has the first bit, and port E4.
    InterruptMask,
    /// FC-FF: the 8255 for the disk unit.
    DiskUnit,
    /// Those that the board does not decode. The kanji ROM and the cards in the slots can have them.
    External,
}

impl Port {
    fn new(address: u8) -> Self {
        let is_even = address & 1 == 0;
        match address {
            0x00..=0x0F => Self::Keyboard,
            0x10..=0x1F => Self::PrinterData,
            0x20..=0x2F => Self::Usart,
            0x30..=0x3F if is_even => Self::Settings,
            0x30..=0x3F => Self::Mode,
            0x40..=0x4F => Self::Control,
            0x50 | 0x51 => Self::Crtc,
            0x52 => Self::Colors,
            0x53 => Self::Layers,
            0x54..=0x5B => Self::Palette,
            0x5C..=0x5F => Self::Plane,
            0x60..=0x6F => Self::Dmac,
            0x70..=0x77 if is_even => Self::WindowPage,
            0x70..=0x77 => Self::FourthRom,
            0x78..=0x7F => Self::NextWindowPage,
            0xE6 => Self::InterruptMask,
            0xFC..=0xFF => Self::DiskUnit,
            _ => Self::External,
        }
    }
}

/// The signals controlled by port 30 (IC109). The others belong to the serial interface.
mod settings {
    pub const COLUMNS_80: u8 = 1 << 0;
    pub const COLOR: u8 = 1 << 1; // Active low
}

/// The signals controlled by port 31 (IC24).
mod mode {
    pub const LINES_200: u8 = 1 << 0;
    pub const RAM: u8 = 1 << 1;
    pub const N_BASIC: u8 = 1 << 2;
    pub const GRAPHICS: u8 = 1 << 3;
    pub const COLOR_GRAPHICS: u8 = 1 << 4;
    pub const ROWS_25: u8 = 1 << 5;
}

/// The signals controlled by port 40 (IC142). The others go to the cassette connector.
mod control {
    pub const PRINTER_STROBE: u8 = 1 << 0; // Active low
    pub const CALENDAR_STROBE: u8 = 1 << 1;
    pub const CALENDAR_CLOCK: u8 = 1 << 2;
    pub const CHARACTER_CLOCK_SYNC: u8 = 1 << 3;
    pub const FLASHING: u8 = 1 << 4;
    pub const SPEAKER: u8 = 1 << 5;
}

/// The signals read from port 40 (IC21). The buffer only has 6 outputs, so the last two bits are left floating.
mod status {
    pub const PRINTER_BUSY: u8 = 1 << 0;
    pub const KHZ_15: u8 = 1 << 1;
    pub const CARRIER: u8 = 1 << 2;
    pub const DISK_UNIT: u8 = 1 << 3; // Active low
    pub const CALENDAR_DATA: u8 = 1 << 4;
    pub const VERTICAL_RETRACE: u8 = 1 << 5;
    pub const UNUSED: u8 = 0b1100_0000;
}

/// The bits of port E6. Bit 0 belongs to the interrupt controller.
mod interrupt_mask {
    pub const VERTICAL_RETRACE: u8 = 1 << 1;
    pub const SERIAL: u8 = 1 << 2;
}

/// The levels of the interrupts, 0 for the highest. The slots have the others (p. 245).
mod level {
    pub const SERIAL: u8 = 0;
    pub const VERTICAL_RETRACE: u8 = 1;
    pub const TIMER: u8 = 2;
}

/// The board of a PC-8801, excluding the CPU.
pub struct Board {
    pub memory: Memory,
    dmac: I8257,
    crtc: Upd3301,
    pub video: Video,
    pub monitor: Monitor,
    pub serial: SerialInterface,
    /// The calendar, whose oscillator has its own crystal.
    pub calendar: Domain<Upd1990>,
    pub keyboard: Keyboard,
    pub reset: ResetCircuit,
    interrupts: InterruptController,
    pub disk_port: DiskPort,
    pub printer_port: PrinterPort,
    pub slots: Slots,
    pub pcg: Option<Box<Pcg8100>>,
    pub kanji_rom: KanjiRom,
    divider: Divider,
    speaker: Speaker,
    pub elapsed_edges: u64,
    /// The input of the speaker.
    is_speaker_on: bool,
    /// The number of clock edges that had elapsed when the speaker last received it.
    last_speaker_edge: u64,

    /// The signals of the slots after the last clock edge.
    bus: BusOutputs,
    /// The request for a WAIT state (IC153).
    wait: bool,
    /// Whether the board is writing to a port (IC150).
    is_writing_port: bool,
    /// The upper byte of the DMA address, which latches hold once the address strobe is over.
    dma_upper_address: u8,
    /// The values of the DIP switches at ports 30 and 31.
    switches: [u8; 2],
    /// The last value written to port 10 (IC38).
    printer_data: u8,
    /// The last value written to port 30 (IC109).
    settings: u8,
    /// The last value written to port 31 (IC24).
    mode: u8,
    /// The last value written to port 40 (IC142).
    control: u8,
    /// The last value written to port 52 (IC3).
    colors: u8,
    /// The last value written to port 53 (IC22).
    layers: u8,
    /// The last value written to port E6.
    interrupt_mask: u8,
    /// Whether the vertical retrace was under way after the previous edge.
    was_vertical_retrace: bool,
    /// The flip-flop that holds the interrupt of the vertical retrace until it is acknowledged (IC112).
    is_retrace_requesting: bool,
}

impl Board {
    /// Returns a board that was just powered on.
    ///
    /// The contents of the RAM and of the output latches that a reset does not clear are unknown until they are first
    /// written to. They are taken to be zeros, as on the PC-8001.
    pub fn new(roms: &Roms, configuration: Configuration) -> Self {
        let Configuration { scan_rate, switches, cards } = configuration;
        let has_pcg = cards.contains(&Some(Card::Pcg8200));
        let mut board = Self {
            memory: Memory::new(roms),
            dmac: I8257::default(),
            crtc: Upd3301::default(),
            video: Video::new(roms.characters, scan_rate),
            monitor: Monitor::new(scan_rate),
            serial: SerialInterface::new(serial::Circuit::PC8801),
            calendar: Domain::new(Upd1990::with_battery()),
            keyboard: Keyboard::default(),
            reset: ResetCircuit::new(POWER_ON_RESET),
            interrupts: InterruptController::new(1, level::TIMER),
            disk_port: DiskPort::default(),
            printer_port: PrinterPort::default(),
            slots: Slots::new(cards.into_iter().flatten()),
            pcg: has_pcg.then(|| Box::new(Pcg8100::new(pcg::Model::Pcg8200))),
            kanji_rom: KanjiRom::default(),
            divider: Divider::new(true),
            speaker: Speaker::new(SAMPLE_RATE, 1),
            elapsed_edges: 0,
            is_speaker_on: false,
            last_speaker_edge: 0,
            bus: BusOutputs::default(),
            wait: false,
            is_writing_port: false,
            dma_upper_address: 0,
            switches: switches.ports(),
            printer_data: 0,
            settings: 0,
            mode: 0,
            control: 0,
            colors: 0,
            layers: 0,
            interrupt_mask: 0,
            was_vertical_retrace: false,
            is_retrace_requesting: false,
        };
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
        self.video.advance(&mut self.crtc, &self.memory, self.pcg.as_deref(), &mut self.monitor);
        self.calendar.elapse(CPU_EDGE);

        let previous = self.bus;
        self.bus.cpu = pins.into();
        if let Some(pcg) = &mut self.pcg {
            pcg.clock_edge(pins, &self.video.characters);
        }
        self.update_reset(!previous.cpu.m1 && self.bus.cpu.m1);
        self.update_dma();
        // The flip-flop that requests WAIT states is held in reset outside of read cycles.
        self.wait &= self.bus.cpu.rd;
        self.bus.reset = self.reset.is_active();
        self.bus.clock = pins.clk.get();
        self.bus.sclock = self.divider.sclock();
        let (vector, int) = self.update_interrupts(&previous);
        let disk_unit_data = self.disk_port.clock_edge(&self.bus, &previous);
        let card_data = self.slots.clock_edge(&self.bus, &previous);
        pins.wait.set(self.wait);
        pins.int.set(int);
        let previous = &previous.cpu;

        if self.bus.cpu.mreq && self.bus.cpu.rd {
            // Neither the address nor the contents of memory change during a read cycle, but the display can take the
            // graphics RAM.
            if !previous.rd || self.memory.plane.is_some() {
                pins.data.set(if self.is_rom_killed() {
                    card_data.unwrap_or(FLOATING_BUS)
                } else if self.is_display_using_plane() {
                    FLOATING_BUS
                } else {
                    self.memory.read(self.bus.cpu.address)
                });
            }
        } else if self.bus.cpu.mreq && self.bus.cpu.wr {
            if !self.is_display_using_plane() && !self.is_rom_killed() {
                self.memory.write(self.bus.cpu.address, self.bus.cpu.data);
            }
        } else if self.bus.cpu.is_io_read() {
            self.read_port(pins, !previous.is_io_read(), disk_unit_data.or(card_data));
        } else if self.bus.cpu.iorq && self.bus.cpu.m1 {
            pins.data.set(vector.unwrap_or(FLOATING_BUS));
        }
        if previous.is_io_read() && !self.bus.cpu.is_io_read() {
            self.end_port_read(previous);
        }
        if !pins.clk.get() {
            let is_writing_port = self.bus.cpu.is_io_write();
            if is_writing_port && !self.is_writing_port {
                self.begin_port_write();
            }
            self.is_writing_port = is_writing_port;
        }
        self.end_port_write(previous);

        // The printer port has no ACK signal (p. 243).
        let is_strobe_active = self.control & control::PRINTER_STROBE == 0;
        self.printer_port.clock_edge(self.printer_data, is_strobe_active);

        // The speaker has the same circuit as that of the PC-8001 (p. 247).
        let is_speaker_on = self.control & control::SPEAKER != 0 && self.divider.tone();
        if is_speaker_on != self.is_speaker_on {
            self.update_speaker();
            self.is_speaker_on = is_speaker_on;
        }

        let is_display_requesting =
            self.memory.plane.is_some() && self.video.graphics.is_requesting_bus();
        pins.busrq.set(self.dmac.outputs().hrq || is_display_requesting);
        pins.reset.set(self.bus.reset);
    }

    /// Returns whether a RAM card in a slot takes the place of the memory of the board at the address of the CPU. Its
    /// ROMKILL signal disables the ROMs for reads and the main RAM for writes (pp. 238 and 241).
    fn is_rom_killed(&self) -> bool {
        self.bus.cpu.address < 0x8000 && self.slots.is_rom_killed()
    }

    /// Returns whether the CPU addresses a plane of the graphics RAM whose chips are connected to the display (p. 254,
    /// SEL2). This only happens if the horizontal retrace is too short for the CPU to stop in time. Its writes are then
    /// lost, and its reads are taken to give a floating bus, although they can also give a byte that is displayed.
    fn is_display_using_plane(&self) -> bool {
        self.memory.plane_at(self.bus.cpu.address).is_some() && self.video.graphics.is_using_ram()
    }

    /// Updates synchronous circuits on a rising edge.
    fn rising_edge(&mut self) {
        // A flip-flop inserts a WAIT state in opcode fetches, and in the other reads that select the 4th ROM (p. 239).
        // These include I/O reads, whose address has the A or the B register in its upper half, as the circuit receives
        // the RD output of the CPU and ignores MREQ. A program in machine code takes 51.95 s on a real machine at
        // 24 kHz, and 38.97 s without the display, as here
        // (<http://web.archive.org/web/20040705001521/http://cdlmaster.ld.infoseek.co.jp:80/data88/bench88.htm>, 1-b).
        let has_wait = self.bus.cpu.m1 || self.memory.is_fourth_rom_addressed(self.bus.cpu.address);
        self.wait = !self.wait && self.bus.cpu.rd && has_wait;
        // READY is always active.
        self.dmac.rising_edge(true);
    }

    /// Updates synchronous circuits on a falling edge.
    fn falling_edge(&mut self) {
        // The request of the CRT controller has no flip-flop, unlike on the PC-8001 (p. 266). Channels 0 and 1 belong
        // to the slots. The CPU may also have released the bus for the display. A gate then keeps HLDA inactive, which
        // makes no difference to the controller, as it ignores HLDA unless it requests the bus.
        self.dmac.falling_edge([false, false, self.crtc.drq(), false], self.bus.cpu.busack);

        self.serial.follow_tape(self.elapsed_edges / 2);
        if let Some(value) = self.divider.falling_edge() {
            self.serial.set_divider(value, self.elapsed_edges / 2);
        }
    }

    /// Updates the circuits that depend on the outputs of the DMA controller.
    fn update_dma(&mut self) {
        let outputs = self.dmac.outputs();
        if outputs.adstb {
            self.dma_upper_address = outputs.data.unwrap_or(FLOATING_BUS);
        }
        self.crtc.set_dack(outputs.dack[2]);
    }

    /// Completes the transfer of a byte from memory to the CRT controller.
    fn transfer_byte(&mut self) {
        let outputs = self.dmac.outputs();
        if let Some(lower_address) = outputs.address.filter(|_| outputs.memr) {
            let address = u16::from_be_bytes([self.dma_upper_address, lower_address]);
            self.crtc.write_dma(self.memory.read_dma(address));
        }
    }

    /// Updates the reset circuit, and the circuits that it is connected to. Ports 10 and 30 keep their values, as the
    /// clear inputs of their latches are pulled up (pp. 242 and 243).
    fn update_reset(&mut self, is_fetch_starting: bool) {
        self.reset.clock_edge(is_fetch_starting);

        if self.reset.is_active() {
            self.dmac.reset();
            self.serial.usart.reset();
            self.memory.reset();
            self.interrupt_mask = 0;
            if self.mode | self.control | self.colors | self.layers != 0 {
                (self.mode, self.control, self.colors, self.layers) = (0, 0, 0, 0);
                self.update_calendar();
                self.update_video();
            }
        }
    }

    /// Updates the requests for interrupts after a clock edge, given the state of the bus after the previous one.
    /// Returns the vector that the interrupt controller drives on the data bus, if any, and whether it requests an
    /// interrupt.
    ///
    /// The flip-flop of the vertical retrace is set at its start. Its bit of port E6 holds it in reset while it is 0,
    /// and an interrupt acknowledge cycle clears it (pp. 244-246).
    fn update_interrupts(&mut self, previous: &BusOutputs) -> (Option<u8>, bool) {
        let is_vertical_retrace = self.video.is_vertical_retrace();
        self.is_retrace_requesting |= is_vertical_retrace && !self.was_vertical_retrace;
        self.is_retrace_requesting &= self.interrupt_mask & interrupt_mask::VERTICAL_RETRACE != 0;
        self.was_vertical_retrace = is_vertical_retrace;

        let is_serial_enabled = self.interrupt_mask & interrupt_mask::SERIAL != 0;
        let levels = u8::from(is_serial_enabled && self.serial.usart.rxrdy()) << level::SERIAL
            | u8::from(self.is_retrace_requesting) << level::VERTICAL_RETRACE
            | self.slots.interrupts;
        let (vector, int) = self.interrupts.clock_edge(&self.bus, previous, levels);
        if vector == Some(level::VERTICAL_RETRACE << 1) {
            self.is_retrace_requesting = false;
        }
        if let Some(vector) = vector {
            self.slots.acknowledge(vector);
        }
        (vector, int)
    }

    /// Drives the data bus for an I/O read cycle. As on the PC-8001, the signals that go through simple buffers can
    /// change during the whole cycle, whereas the registers of chips are read once, at the beginning. The 8255 of the
    /// disk unit and the cards in the slots give their outputs as `external_data`.
    fn read_port(&mut self, pins: &PinSet, is_starting: bool, external_data: Option<u8>) {
        let address = self.bus.cpu.port();
        pins.data.set(match Port::new(address) {
            Port::Keyboard => self.keyboard.read(address),
            Port::Settings => self.switches[0],
            Port::Mode => self.switches[1],
            Port::Control => self.status(),
            Port::Plane => {
                let plane = self.memory.plane.map_or(0, |plane| 1 << plane);
                FLOATING_BUS & !0b111 | plane
            }
            Port::WindowPage => self.memory.window_page,
            Port::FourthRom => FLOATING_BUS & !u8::from(self.memory.is_fourth_rom_selected),
            Port::Usart if is_starting => self.serial.usart.read(address),
            Port::Crtc if is_starting => self.crtc.start_read(address),
            Port::Dmac if is_starting => self.dmac.start_read(address).unwrap_or(FLOATING_BUS),
            Port::Usart | Port::Crtc | Port::Dmac => return,
            Port::DiskUnit => external_data.unwrap_or(FLOATING_BUS),
            Port::External => {
                self.kanji_rom.read_port(address).or(external_data).unwrap_or(FLOATING_BUS)
            }
            Port::PrinterData
            | Port::Colors
            | Port::Layers
            | Port::Palette
            | Port::NextWindowPage
            | Port::InterruptMask => FLOATING_BUS,
        });
    }

    /// Applies the effects of an I/O read cycle that has just ended, given the outputs that the CPU had during it.
    fn end_port_read(&mut self, previous: &Outputs) {
        let address = previous.port();
        match Port::new(address) {
            Port::Crtc => self.crtc.end_read(address),
            Port::Dmac => self.dmac.end_read(address),
            _ => {}
        }
    }

    /// Applies the effects of an I/O write cycle that come from the beginning of the write signal. Two flip-flops start
    /// it on the falling edge of T2, later than that of the CPU, but both end on the same edge (p. 237, IC150).
    ///
    /// The gates that make the clocks of ports 31 and 40 are drawn as OR gates, but have the pin numbers of an LS02,
    /// whose gates are NOR (p. 242, IC120). These registers therefore take their values at the beginning of the signal.
    /// The palette and the plane are held by latches, which follow it (p. 259, IC35, and p. 260, IC1 and IC2).
    fn begin_port_write(&mut self) {
        let Outputs { data, .. } = self.bus.cpu;
        let address = self.bus.cpu.port();
        match Port::new(address) {
            Port::Mode => {
                self.mode = data;
                self.memory.is_ram_selected = data & mode::RAM != 0;
                self.memory.basic = if data & mode::N_BASIC != 0 { Basic::N } else { Basic::N88 };
                self.update_video();
            }
            Port::Control => {
                self.control = data;
                self.update_calendar();
                self.update_video();
            }
            Port::Palette => {
                self.video.set_color(address - 0x54, data & 0b111, &mut self.monitor);
            }
            Port::Plane => {
                let plane = usize::from(address & 0b11);
                self.memory.plane = (plane < 3).then_some(plane);
            }
            _ => {}
        }
    }

    /// Applies the effects of an I/O write cycle that come at its end.
    fn end_port_write(&mut self, previous: &Outputs) {
        let Some((address, data)) = self.bus.cpu.ended_io_write(previous) else {
            return;
        };
        match Port::new(address) {
            Port::PrinterData => {
                self.printer_data = data;
                self.update_calendar();
            }
            Port::Usart => self.serial.usart.write(address, data),
            Port::Settings => {
                self.settings = data;
                self.serial.set_settings(data, self.elapsed_edges / 2);
                self.update_video();
            }
            Port::Crtc => self.crtc.write(address, data),
            Port::Colors => {
                self.colors = data;
                self.update_video();
            }
            Port::Layers => {
                self.layers = data;
                self.update_video();
            }
            Port::Dmac => self.dmac.write(address, data),
            Port::WindowPage => self.memory.window_page = data,
            Port::FourthRom => self.memory.is_fourth_rom_selected = data & 1 == 0,
            Port::NextWindowPage => {
                self.memory.window_page = self.memory.window_page.wrapping_add(1);
            }
            Port::InterruptMask => self.interrupt_mask = data,
            Port::External => self.kanji_rom.write_port(address, data),
            Port::Mode
            | Port::Control
            | Port::Keyboard
            | Port::Palette
            | Port::Plane
            | Port::DiskUnit => {}
        }
    }

    /// Returns the status signals that are read from port 40 (p. 243).
    ///
    /// The connector of the disk unit has an input that tells whether one is connected, EXTON, with a pull-up resistor
    /// (pp. 243 and 246). All the lines of the disk unit other than RESET and those of the 8255 are grounds
    /// (electrelic.com, node 330), so it is taken to be low with any disk unit, even if it is turned off.
    fn status(&mut self) -> u8 {
        let signals = [
            (status::PRINTER_BUSY, self.printer_port.is_busy()),
            (status::KHZ_15, self.monitor.scan_rate() == ScanRate::Khz15),
            (status::CARRIER, self.serial.carrier()),
            (status::DISK_UNIT, self.disk_port.disk_unit.is_none()),
            (status::CALENDAR_DATA, self.calendar.sync().data_out()),
            (status::VERTICAL_RETRACE, self.video.is_vertical_retrace()),
        ];
        signals
            .iter()
            .filter(|(_, is_set)| *is_set)
            .fold(FLOATING_BUS & status::UNUSED, |status, (signal, _)| status | signal)
    }

    /// Updates the inputs of the calendar, which shares the data lines of the printer (p. 246). It is selected while
    /// the machine is on.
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

    /// Updates the settings of the video circuits, which are spread over several ports.
    fn update_video(&mut self) {
        let settings = Settings {
            has_80_columns: self.settings & settings::COLUMNS_80 != 0,
            has_color: self.settings & settings::COLOR == 0,
            has_25_rows: self.mode & mode::ROWS_25 != 0,
            is_synchronizing: self.control & control::CHARACTER_CLOCK_SYNC != 0,
            border_color: self.colors & 0b111,
            background_color: self.colors >> 4 & 0b111,
            is_text_hidden: self.layers & 1 != 0,
            graphics: graphics::Settings {
                is_on: self.mode & mode::GRAPHICS != 0,
                has_color: self.mode & mode::COLOR_GRAPHICS != 0,
                has_200_lines: self.mode & mode::LINES_200 != 0,
                hidden_planes: self.layers >> 1,
                is_flashing: self.control & control::FLASHING != 0,
            },
        };
        self.video.set_settings(settings, &mut self.monitor);
    }

    pub fn speaker(&mut self) -> &mut Speaker {
        self.update_speaker();
        &mut self.speaker
    }

    /// Tells the speaker about its input since the last time. This is only done when it changes, or when the speaker is
    /// accessed, since it changes far less often than the clock.
    fn update_speaker(&mut self) {
        let duration = (self.elapsed_edges - self.last_speaker_edge) * CPU_EDGE;
        self.speaker.drive(0, self.is_speaker_on, duration);
        self.last_speaker_edge = self.elapsed_edges;
    }
}
