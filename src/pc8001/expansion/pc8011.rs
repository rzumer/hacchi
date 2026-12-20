//! The PC-8011, NEC's first expansion unit. Its catalogue (Cat. No. J74005) and its reference manual (PC-8011B
//! Expansion Unit Reference Manual) list its contents: the port for a mini disk unit, an area of 8 KB for 2716
//! PROMs, sockets for 32 KB of RAM, two serial ports, parallel ports, an IEEE-488
//! interface and an interrupt controller with a real-time interrupt.
//!
//! Its memory replaces that of the PC-8001 in one of four modes (pp. 2-1 to 2-3):
//! - Mode 0 leaves the memory of the PC-8001 as it is.
//! - Mode 1 puts the PROM area at 0000-1FFF, in the place of the first ROM of the PC-8001.
//! - Mode 2 puts the RAM at 0000-7FFF, in the place of all the ROM.
//! - Mode 3 puts the PROM area at 6000-7FFF, in the place of the fourth ROM, the expansion ROM.
//!
//! The RAM takes the writes to 0000-7FFF in every mode (note on p. 2-2; 月刊マイコン, June 1981, p. 127). An OUT to
//! port E0, E1, E2 or E3 selects mode 0, 1, 2 or 3, whatever its data. The two switches of SW1, on the front of the
//! unit, choose the mode that a power-up or a reset gives ([`ModeSwitch`]).
//!
//! The Japanese unit comes without RAM, and takes up to 32 KB of it from the PC-8006 (catalogue), a memory pack of
//! eight µPD416 for 16 KB that the PC-8001 takes as well. The exported PC-8011B of the manual has the 32 KB (p. 1-1).
//! A single pack is taken to be at 0000-3FFF, as nothing says where it is.
//!
//! The PROM area has four sockets (p. 1-1). An empty one leaves the bus floating. NEC sold two PROMs for them in the
//! PC-8097, which adds statements for the IEEE-488 interface to N-BASIC (Cat. No. J74013). In mode 3 the area takes the
//! place of the free ROM socket of the PC-8001, where N-BASIC 1.1 calls 6002 when it starts if 6000 and 6001 hold 41
//! and 42 (17A1). Versions 1.01 and 1.02 meant to do so, but compare the first byte twice, and never call it.
//!
//! Of the rest, the interrupt controller is emulated, with the real-time interrupt (see
//! [`super::interrupts`]). The unit grounds EXTON, so that N-BASIC looks for a disk unit
//! (PC-8001マシン語活用ハンドブック, p. 198). No schematic of it was found, so the 8255 of the disk port is taken to
//! be selected as in the PC-8033.

use super::interrupts::InterruptController;
use super::{BusInputs, BusOutputs, Device, DiskPort, PROM_SIZE};

/// The size of the RAM of a PC-8006, and how many of them the unit takes.
const MEMORY_PACK_SIZE: usize = 0x4000;
pub const MAX_MEMORY_PACKS: usize = 2;
/// The number of sockets for PROMs, and the size of the area that they fill.
const PROM_SOCKETS: usize = 4;
pub const PROM_AREA_SIZE: usize = PROM_SOCKETS * PROM_SIZE;
/// The first of the ports that select the modes.
const MODE_PORT: u8 = 0xE0;

/// The DIP switch SW1, which holds two small switches, numbered 1 and 2. They choose the memory mode after a power-up or
/// a reset (table 2-1), and have no effect until then. SW2, beside it on the front of the unit, is another DIP switch,
/// for the rates of the serial channels (p. 3-4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct ModeSwitch {
    pub is_1_on: bool,
    pub is_2_on: bool,
}

impl Default for ModeSwitch {
    /// Returns the setting for mode 0, which leaves the memory of the PC-8001 as it is.
    fn default() -> Self {
        Self { is_1_on: true, is_2_on: true }
    }
}

impl ModeSwitch {
    /// Returns the mode that the switches choose.
    ///
    /// With 1 on and 2 off, a reset gives mode 1, but the mode after a power-up is undefined. It is taken to be mode 1
    /// as well.
    fn mode(self) -> MemoryMode {
        match (self.is_1_on, self.is_2_on) {
            (true, true) => MemoryMode::Mode0,
            (false, true) | (true, false) => MemoryMode::Mode1,
            (false, false) => MemoryMode::Mode3,
        }
    }
}

/// The memory modes of the PC-8011.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
enum MemoryMode {
    /// The memory of the PC-8001.
    Mode0,
    /// The PROM area at 0000-1FFF.
    Mode1,
    /// The RAM at 0000-7FFF.
    Mode2,
    /// The PROM area at 6000-7FFF.
    Mode3,
}

impl MemoryMode {
    const ALL: [Self; 4] = [Self::Mode0, Self::Mode1, Self::Mode2, Self::Mode3];

    /// Returns which ROM sockets of the PC-8001 the mode turns off.
    fn rom_disable(self) -> [bool; 4] {
        match self {
            Self::Mode0 => [false; 4],
            Self::Mode1 => [true, false, false, false],
            Self::Mode2 => [true; 4],
            Self::Mode3 => [false, false, false, true],
        }
    }

    /// Returns the address of the PROM area, if the mode turns it on.
    fn prom_address(self) -> Option<usize> {
        match self {
            Self::Mode1 => Some(0x0000),
            Self::Mode3 => Some(0x6000),
            Self::Mode0 | Self::Mode2 => None,
        }
    }
}

/// A PC-8011.
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Pc8011 {
    pub(super) disk_port: DiskPort,
    interrupts: InterruptController,
    /// The RAM of the memory packs, from address 0000.
    ram: Vec<u8>,
    /// The contents of the PROMs, from the first socket. The sockets after them are empty.
    #[cfg_attr(feature = "state", serde(skip))]
    pub(super) proms: Vec<u8>,
    /// SW1, and the current mode.
    pub(super) mode_switch: ModeSwitch,
    mode: MemoryMode,
    /// The state of the bus after the previous edge.
    previous: BusOutputs,
}

impl Pc8011 {
    /// Returns a unit with the given setting of SW1 and number of PC-8006 memory packs, up to [`MAX_MEMORY_PACKS`].
    pub fn new(mode_switch: ModeSwitch, memory_packs: usize) -> Self {
        assert!(memory_packs <= MAX_MEMORY_PACKS, "a PC-8011 takes two memory packs");
        Self {
            disk_port: DiskPort::default(),
            interrupts: InterruptController::pc8011(),
            ram: vec![0; memory_packs * MEMORY_PACK_SIZE],
            proms: Vec::new(),
            mode_switch,
            mode: mode_switch.mode(),
            previous: BusOutputs::default(),
        }
    }

    #[cfg(feature = "state")]
    pub fn memory_packs(&self) -> usize {
        self.ram.len() / MEMORY_PACK_SIZE
    }
}

impl Device for Pc8011 {
    fn clock_edge(&mut self, bus: &BusOutputs) -> BusInputs {
        if bus.reset {
            self.mode = self.mode_switch.mode();
        }
        // The mode changes at the end of the write cycle, as the register of an output port takes its data.
        let is_writing = |bus: &BusOutputs| bus.iorq && bus.wr;
        if is_writing(&self.previous) && !is_writing(bus) {
            let port = (self.previous.address as u8).wrapping_sub(MODE_PORT);
            if let Some(mode) = MemoryMode::ALL.get(usize::from(port)) {
                self.mode = *mode;
            }
        }
        self.previous = *bus;

        let mut data = self.disk_port.clock_edge(bus, |bus| bus.address as u8 & 0xFC == 0xFC);
        let address = usize::from(bus.address);
        if bus.mreq {
            if let Some(byte) = self.ram.get_mut(address) {
                if bus.wr {
                    *byte = bus.data;
                }
                if bus.rd && self.mode == MemoryMode::Mode2 {
                    data = Some(*byte);
                }
            }
        }
        if bus.mreq && bus.rd {
            let offset = self.mode.prom_address().and_then(|start| address.checked_sub(start));
            if let Some(byte) = offset.and_then(|offset| self.proms.get(offset)) {
                data = Some(*byte);
            }
        }
        let (vector, int) = self.interrupts.clock_edge(bus);
        BusInputs {
            data: vector.or(data),
            int,
            exton: true,
            rom_disable: self.mode.rom_disable(),
            ..BusInputs::default()
        }
    }
}
