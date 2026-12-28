//! The circuits that set the machines of the PC-8001 series apart from others, and from each other.
//!
//! The numbers of parts and pages are those of the schematic of the PC-8001 (see [`super`]). The sources on the
//! PC-8001mkII are abbreviated as in [`super::mk2`].

use super::expansion::{Device, DiskPort, Unit};
use super::memory::Memory;
use super::mk2::Mk2;
use super::{Model, Ram, ROM_SIZE, ROM_SOCKETS};
use crate::board::{
    self, BusInputs, BusOutputs, CassetteRate, Circuits, Divider, Mixer, Port, SerialInterface,
    Text, Video, FLOATING_BUS,
};
use crate::calendar::Upd1990;
use crate::cpu::io::Outputs;
use crate::crtc;
use crate::disk_unit::Pc8031;
use crate::monitor::Monitor;
use crate::speaker::Speaker;

/// The memory of a PC-8001, a PC-8001mkII or a PC-8001mkIISR, with the device on the expansion bus or the circuits that
/// the PC-8001mkII adds. This machine has slots instead of the bus. Both see the same signals of the board and drive
/// the same ones.
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Pc8001Circuits {
    pub memory: Memory,
    pub expansion: Option<Unit>,
    pub mk2: Option<Box<Mk2>>,
}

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

impl Model {
    /// Returns the parts of the board that depend on the model.
    pub(super) fn variant(self) -> board::Variant {
        let (is_mk2, is_sr, second_rate) = match self {
            Self::Pc8001(_) => (false, false, CassetteRate::Baud300),
            Self::Pc8001Mk2(_) => (true, false, CassetteRate::Baud1200),
            Self::Pc8001Mk2Sr(_) => (true, true, CassetteRate::Baud600),
        };
        board::Variant {
            pcg: self.pcg(),
            calendar: if is_mk2 { Upd1990::with_battery() } else { Upd1990::default() },
            serial: SerialInterface::new(is_mk2, second_rate),
            divider: Divider::new(is_mk2),
            // The second channel is for the YM2203.
            speaker_channels: if is_sr { 2 } else { 1 },
            has_write_wait: is_sr,
            has_transparent_latches: !is_mk2,
        }
    }
}

impl Pc8001Circuits {
    /// Returns the circuits of a model that was just powered on, with the given contents in its ROM sockets.
    pub fn new(roms: [Option<&[u8; ROM_SIZE]>; ROM_SOCKETS], model: Model) -> Self {
        let (ram, expansion, mk2) = match model {
            Model::Pc8001(configuration) => (configuration.ram, configuration.expansion, None),
            Model::Pc8001Mk2(configuration) => (Ram::Kb32, None, Some(Mk2::new(configuration))),
            Model::Pc8001Mk2Sr(configuration) => {
                (Ram::Kb32, None, Some(Mk2::with_sr(configuration)))
            }
        };
        Self {
            memory: Memory::new(roms, ram),
            expansion: expansion.map(Unit::new),
            mk2: mk2.map(Box::new),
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
}

impl Mixer for Pc8001Circuits {
    fn load(&mut self, crtc: &crtc::Outputs) {
        if let Some(mk2) = &mut self.mk2 {
            mk2.graphics.load(crtc);
        }
    }

    fn mix(&self, text: &Text, displayed_dots: u8) -> u64 {
        match &self.mk2 {
            Some(mk2) => mk2.graphics.mix(text, displayed_dots),
            None => text.colors(),
        }
    }
}

impl Circuits for Pc8001Circuits {
    /// On the PC-8001, A7 separates internal ports from those of the expansion bus (IC16), and a decoder selects a
    /// peripheral from A4-A6 (IC17). Each one occupies a block of 16 addresses as a result, where its registers are
    /// repeated, except for the keyboard and the DMA controller, which decode A0-A3. PC-8001活用研究 (p. 326) lists all
    /// these images of the documented addresses, and PC-Techknow 8000 (pp. 245-246) those of ports 10 to 40.
    ///
    /// On the PC-8001mkII, the settings are only at the even addresses of 30-3F, and the CRT controller at 50-57. The
    /// PC-8001mkIISR does not repeat ports 30, 40, 50 and 51 (see [`super::mk2::sr`]).
    fn port(&self, address: u8) -> Port {
        let is_mk2 = self.mk2.is_some();
        let is_sr = self.mk2.as_ref().is_some_and(|mk2| mk2.sr.is_some());
        match address >> 4 {
            0x0 => Port::Keyboard,
            0x1 => Port::PrinterData,
            0x2 => Port::Usart,
            0x3..=0x5 if is_sr && !matches!(address, 0x30 | 0x40 | 0x50 | 0x51) => Port::Expansion,
            0x3 if is_mk2 && address & 0x1 != 0 => Port::Expansion,
            0x3 => Port::Settings,
            0x4 => Port::Control,
            0x5 if is_mk2 && address & 0x8 != 0 => Port::Expansion,
            0x5 => Port::Crtc,
            0x6 => Port::Dmac,
            _ => Port::Expansion,
        }
    }

    /// The WAIT line is activated by the first rising edge that follows the beginning of a read cycle, then released
    /// by the next one (IC35, IC43 and IC51, p. 4). This inserts a WAIT state in opcode fetches, and in other read
    /// cycles while A15 is inactive, which is when they come from ROM.
    ///
    /// The circuit does not distinguish I/O read cycles, since it receives the RD output of the CPU (IRD, pp. 2 and
    /// 4) rather than the memory read signal that selects ROMs next to it. The upper half of the address is then
    /// either the A or the B register, so I/O reads also get an additional WAIT state if it is lower than 80h. This
    /// follows from the schematic and from that of ASCII, which also takes IRD from the RD pin of the CPU (December
    /// 1980, p. 131). No measurement of an I/O cycle on a real PC-8001 was found.
    ///
    /// The PC-8001mkII inserts one in opcode fetches, but not in other reads from memory, unless DIP switch 2 adds
    /// it for the sake of slow ROMs (UM p. 12-3). The durations of a program on a real one confirm this, 54.23 s in
    /// machine code and 1930 s in BASIC, as here (54.239 s and 1930.7 s), since the page cuts off the last digits
    /// (<http://web.archive.org/web/20040705001521/http://cdlmaster.ld.infoseek.co.jp:80/data88/bench88.htm>, 1-b
    /// and 1-a).
    /// With the switch on, opcode fetches are assumed to keep a single one, and I/O reads, which the manual does not
    /// mention, to have none in either case. Both were measured on a PC-8801FH at 4 MHz, which has the same switch
    /// and the same WAIT state in opcode fetches (<http://www7b.biglobe.ne.jp/~crazyunit/pc88.html>). On the first
    /// PC-8801, opcode fetches do not get a second one either, but I/O reads would get one, as its circuit receives
    /// the RD output of the CPU like that of the PC-8001 (K88 p. 239).
    ///
    /// The PC-8001mkIISR has another circuit instead.
    fn rising_edge(&mut self, cpu: &Outputs, is_waiting: bool, is_vertical_retrace: bool) -> bool {
        let can_wait = !is_waiting && cpu.rd;
        match &mut self.mk2 {
            None => can_wait && (cpu.m1 || cpu.address & 0x8000 == 0),
            Some(mk2) if mk2.sr.is_some() => mk2.rising_edge(cpu, is_vertical_retrace),
            Some(mk2) => can_wait && (cpu.m1 || mk2.has_memory_wait && cpu.mreq),
        }
    }

    fn has_expansion(&self) -> bool {
        self.expansion.is_some() || self.mk2.is_some()
    }

    fn clock_edge(
        &mut self,
        time: u64,
        bus: &BusOutputs,
        previous: &BusOutputs,
        is_vertical_retrace: bool,
        rxrdy: bool,
        speaker: &mut Speaker,
    ) -> BusInputs {
        if let Some(expansion) = &mut self.expansion {
            expansion.clock_edge(bus, previous)
        } else if let Some(mk2) = &mut self.mk2 {
            mk2.update_sound(time, bus, previous, speaker);
            mk2.clock_edge(bus, previous, is_vertical_retrace, rxrdy)
        } else {
            BusInputs::default()
        }
    }

    /// A ROM socket is selected by A13 and A14 when A15 is low, unless the expansion bus disables it (IC8 and IC6,
    /// p. 4).
    fn read_memory(&self, address: u16, bus: &BusInputs) -> u8 {
        if let Some(value) = self.mk2.as_ref().and_then(|mk2| mk2.read(address)) {
            return value;
        }
        let socket = usize::from(address >> 13);
        if bus.rom_disable.get(socket).copied().unwrap_or(false) {
            return FLOATING_BUS;
        }
        self.memory.read(address).unwrap_or(FLOATING_BUS)
    }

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
    fn read_dma(&self, address: u16, bus: &BusInputs) -> u8 {
        if address < 0x8000 {
            return self.read_memory(address, bus);
        }
        let bank = if self.mk2.is_some() { 0x8000 } else { 0xC000 };
        self.memory.read(address | bank).unwrap_or(FLOATING_BUS)
    }

    fn write_memory(&mut self, address: u16, value: u8) {
        if !self.mk2.as_mut().is_some_and(|mk2| mk2.write(address, value)) {
            self.memory.write(address, value);
        }
    }

    fn write_port(&mut self, address: u8, data: u8, video: &mut Video, monitor: &mut Monitor) {
        let Some(mk2) = &mut self.mk2 else { return };
        // The graphics mode changes from the current dot.
        video.display_elapsed_dots(&mk2.graphics, monitor);
        mk2.write_port(address, data);
        video.has_hiragana = mk2.sr.as_ref().is_some_and(|sr| sr.has_hiragana());
    }

    /// The printer connector of the PC-8001mkII has no ACK pin, and leaves this bit unused (K2 p. 182).
    fn status_bit_1(&self, is_printer_waiting: bool) -> bool {
        is_printer_waiting || self.mk2.is_some()
    }

    /// The joystick is that of the PORT connector of a PC-8001mkIISR.
    fn joystick_keys(&self, row: u8) -> u8 {
        let sr = self.mk2.as_ref().and_then(|mk2| mk2.sr.as_ref());
        sr.map_or(0, |sr| sr.joystick[usize::from(row)])
    }

    fn update_speaker(&mut self, time: u64, speaker: &mut Speaker) {
        if let Some(sr) = self.mk2.as_mut().and_then(|mk2| mk2.sr.as_mut()) {
            sr.sound.run(time, speaker);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::{Board, CHARACTER_ROM_SIZE, CPU_FREQUENCY};
    use crate::cpu::io::PinSet;
    use crate::pc8001::expansion::tests::Driver;
    use crate::pc8001::Configuration;

    /// The bit of port 40 that EXTON clears.
    const EXPANSION: u8 = 1 << 3;

    /// Returns a board with a device that drives the given signals on the expansion bus, and whose first ROM socket
    /// holds the given value everywhere.
    fn board_with(inputs: BusInputs, rom: u8) -> Board<Pc8001Circuits> {
        let roms = [Some(&[rom; ROM_SIZE]), None, None, None];
        let model = Configuration::default().into();
        let circuits = Pc8001Circuits::new(roms, model);
        let mut board = Board::new(circuits, &[0; CHARACTER_ROM_SIZE], model.variant());
        board.circuits.expansion = Some(Unit::Test(Driver { inputs, outputs: Vec::new() }));
        board
    }

    fn driver(board: &Board<Pc8001Circuits>) -> &Driver {
        match &board.circuits.expansion {
            Some(Unit::Test(driver)) => driver,
            _ => unreachable!(),
        }
    }

    /// Goes through a clock cycle with the given outputs of the CPU.
    fn cycle(board: &mut Board<Pc8001Circuits>, pins: &PinSet) {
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
            assert_eq!(!exton, pins.data.get() & EXPANSION != 0);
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
