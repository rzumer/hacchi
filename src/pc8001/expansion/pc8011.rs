//! The PC-8011, NEC's first expansion unit. Its catalogue (Cat. No. J74005) and its reference manual (PC-8011B
//! Expansion Unit Reference Manual) list its contents: the port for a mini disk unit, an area of 8 KB for 2716
//! PROMs, sockets for 32 KB of RAM that the PC-8006 memory pack fills, two serial ports, parallel ports, an IEEE-488
//! interface and an interrupt controller with a real-time interrupt.
//!
//! Its memory replaces that of the PC-8001 in one of four modes (pp. 2-1 to 2-3):
//! - Mode 0 leaves the memory of the PC-8001 as it is.
//! - Mode 1 puts the PROM area at 0000-1FFF, in the place of the first ROM of the PC-8001.
//! - Mode 2 puts the RAM at 0000-7FFF, in the place of all the ROM.
//! - Mode 3 puts the PROM area at 6000-7FFF, in the place of the fourth ROM, the expansion ROM.
//!
//! The RAM takes the writes to 0000-7FFF in every mode (note on p. 2-2; 月刊マイコン, June 1981, p. 127). An OUT to
//! port E0, E1, E2 or E3 selects mode 0, 1, 2 or 3, whatever its data. Switch SW1 chooses the mode that a power-up or a
//! reset gives, among modes 0, 1 and 3. Its fourth setting gives no defined mode at power-up, and is left out.
//!
//! Only the memory and the disk port are emulated. The PROMs are left out, as no program for them is known beside
//! NEC's optional one for the IEEE-488 interface, so the PROM area reads as empty sockets. The unit grounds EXTON, so
//! that N-BASIC looks for a disk unit (PC-8001マシン語活用ハンドブック, p. 198). No schematic of it was found, so the
//! 8255 of the disk port is taken to be selected as in the PC-8033.

use super::{BusInputs, BusOutputs, Device, DiskPort};

/// The size of the RAM, and of the area for PROMs.
const RAM_SIZE: usize = 0x8000;
/// The first of the ports that select the modes.
const MODE_PORT: u8 = 0xE0;

/// The memory modes of the PC-8011.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub enum MemoryMode {
    /// The memory of the PC-8001.
    #[default]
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
}

/// A PC-8011.
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Pc8011 {
    pub(super) disk_port: DiskPort,
    /// The RAM of the PC-8006, if the unit has one.
    ram: Option<Vec<u8>>,
    /// The mode that SW1 chooses, and the current one.
    pub(super) start_mode: MemoryMode,
    mode: MemoryMode,
    /// The state of the bus after the previous edge.
    previous: BusOutputs,
}

impl Pc8011 {
    /// Returns a unit that starts in the given mode, with a PC-8006 if `has_ram`. Mode 2 cannot be chosen with SW1.
    pub fn new(start_mode: MemoryMode, has_ram: bool) -> Self {
        assert_ne!(MemoryMode::Mode2, start_mode, "SW1 cannot choose mode 2");
        Self {
            disk_port: DiskPort::default(),
            ram: has_ram.then(|| vec![0; RAM_SIZE]),
            start_mode,
            mode: start_mode,
            previous: BusOutputs::default(),
        }
    }

    #[cfg(feature = "state")]
    pub fn has_ram(&self) -> bool {
        self.ram.is_some()
    }
}

impl Device for Pc8011 {
    fn clock_edge(&mut self, bus: &BusOutputs) -> BusInputs {
        if bus.reset {
            self.mode = self.start_mode;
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
        if bus.mreq && address < RAM_SIZE {
            if let Some(ram) = &mut self.ram {
                if bus.wr {
                    ram[address] = bus.data;
                }
                if bus.rd && self.mode == MemoryMode::Mode2 {
                    data = Some(ram[address]);
                }
            }
        }
        // The empty sockets of the PROM area leave the bus floating.
        BusInputs {
            data,
            exton: true,
            rom_disable: self.mode.rom_disable(),
            ..BusInputs::default()
        }
    }
}
