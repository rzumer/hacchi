//! The expansion bus of the PC-8001, a 50-pin connector at the back of the machine that carries the bus of the CPU.
//!
//! NEC's expansion units connect to it with a flat cable (PC-8011B Expansion Unit Reference Manual, p. B-1). No NEC
//! table of its pins was found, only Enri's (<http://cmpslv3.stars.ne.jp/Pc80/EnrPc.htm>). The signals themselves
//! appear on the schematic (pp. 2 to 4), and NEC describes most of them for the PC-8011 (pp. 6-3 to 6-5).
//!
//! The CPU reaches the connector through buffers that are only disabled while the DMA controller has the bus (IC21 for
//! data, IC38 for the control signals, schematic p. 2). The data bus of the connector is also that of the board: the
//! buffer points towards the CPU during every read cycle and interrupt acknowledge cycle, so a device can answer reads
//! of memory and I/O ports, and provide the vector of an interrupt. The schematic swaps the pin numbers of the enable
//! and direction inputs of IC21, a 74LS245 according to the parts list, but only its labels let the CPU write to
//! the memory and ports of the board.
//!
//! The lines that devices drive have pull-up resistors (IC5, p. 2), so they are inactive when nothing is connected.

mod disk_port;
mod interrupts;
mod pc8011;
mod pc8012;
mod pc8033;
mod ram_card;

use super::serial::SerialRate;

pub use disk_port::DiskPort;
pub use pc8011::{
    ModeSwitch, ParallelInputs, ParallelOutputs, Pc8011,
    MAX_MEMORY_PACKS as PC8011_MAX_MEMORY_PACKS, PROM_AREA_SIZE as PC8011_PROM_AREA_SIZE,
    SERIAL_CHANNELS,
};
pub use pc8012::Pc8012;
pub use pc8033::Pc8033;
pub use ram_card::{RamCard, BANKS as RAM_CARD_BANKS};

/// The size of a 2716, the PROM that the sockets of the expansion units take.
pub const PROM_SIZE: usize = 0x800;
/// The number of free slots of the PC-8012 and of the PC-8013.
pub const PC8012_SLOTS: usize = 7;
pub const PC8013_SLOTS: usize = 6;

/// An expansion unit that can be connected to the expansion bus.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Expansion {
    /// An I/O port for a floppy disk unit, without the disk unit.
    Pc8033,
    /// An expansion unit with serial and parallel ports, with its mode-setting switch configuration, a number of
    /// optional PC-8006 memory packs of 16 KB, up to [`PC8011_MAX_MEMORY_PACKS`], and the rates of its serial channels
    /// that its switch SW2 chooses.
    Pc8011 {
        mode_switch: ModeSwitch,
        memory_packs: usize,
        serial_rates: [SerialRate; SERIAL_CHANNELS],
    },
    /// An I/O unit with expansion card slots, which only support PC-8012-02 RAM cards of 32 KB for now.
    Pc8012 { ram_cards: [Option<RamCard>; PC8012_SLOTS] },
    /// A PC-8012 that comes with a PC-8012-02 card, `ram_card`. More of them can be added in its other slots.
    Pc8013 { ram_card: RamCard, ram_cards: [Option<RamCard>; PC8013_SLOTS] },
}

/// The signals that the PC-8001 drives on the expansion bus, with active signals as `true` whatever their level.
///
/// The memory and I/O strobes only come from the CPU: while the DMA controller has the bus, IC38 leaves them inactive,
/// so devices do not take part in its transfers.
///
/// The bus also carries the timing signals of the dynamic RAM of the board (RAS0, RAS1, MUX and WE, p. 3), for
/// additional memory to share. They are left out, as no source describes how an expansion unit uses them, and a device
/// can find the cycles that they time from the other signals.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct BusOutputs {
    /// AB0-AB15.
    pub address: u16,
    /// DB0-DB7, which only hold data from the CPU during a write cycle.
    pub data: u8,
    pub m1: bool,
    pub mreq: bool,
    pub iorq: bool,
    pub rd: bool,
    pub wr: bool,
    pub rfsh: bool,
    pub reset: bool,
    /// φ, the CPU clock (3.9936 MHz).
    pub clock: bool,
    /// SCLOCK, a clock of 76.8 kHz with a duty cycle of 50%, which NEC suggests for baud rates (PC-8011B manual,
    /// p. 6-5). Its expansion units divide it down to 600 Hz for interrupts (月刊マイコン, June 1981, p. 123).
    pub sclock: bool,
}

impl BusOutputs {
    /// Returns whether the CPU reads an I/O port: IORQ and RD.
    fn is_io_read(&self) -> bool {
        self.iorq && self.rd
    }

    /// Returns whether the CPU writes an I/O port: IORQ and WR.
    fn is_io_write(&self) -> bool {
        self.iorq && self.wr
    }

    /// Returns the address of an I/O port, of which the expansion units only decode the lower byte.
    fn port(&self) -> u8 {
        self.address as u8
    }

    /// Returns the I/O port that was written and its data, if the write cycle has just ended, given the state of the
    /// bus after the previous edge. This is when registers take their data.
    fn ended_io_write(&self, previous: &Self) -> Option<(u8, u8)> {
        (previous.is_io_write() && !self.is_io_write()).then_some((previous.port(), previous.data))
    }
}

/// The signals that devices on the expansion bus drive, with active signals as `true` whatever their level.
///
/// The default value is what the board sees when nothing is connected.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct BusInputs {
    /// The value that a device puts on DB0-DB7, during a read cycle or an interrupt acknowledge cycle.
    pub data: Option<u8>,
    /// INT, which goes straight to the CPU. The board has no source of interrupts of its own.
    pub int: bool,
    /// NMI, which goes straight to the CPU.
    pub nmi: bool,
    /// WAIT, which is combined with the WAIT signal of the board (IC9). NEC warns that the dynamic RAM is not refreshed
    /// during WAIT states, and may lose its contents if they last too long (PC-8011B manual, p. 6-4).
    pub wait: bool,
    /// EXTON, which expansion units activate to tell N-BASIC that they are there. It is read from bit 3 of port 40.
    pub exton: bool,
    /// ROMDS0-ROMDS3, each of which disables one of the ROM sockets, in the order of their addresses (IC6, p. 4). This
    /// lets a device answer reads from the addresses of that socket instead.
    pub rom_disable: [bool; super::ROM_SOCKETS],
}

/// A device on the expansion bus.
pub(super) trait Device {
    /// Updates the device after an edge of the CPU clock, given the new state of the bus, and returns the signals that
    /// it drives until the next one. The board takes those that select memory or provide data as soon as they change,
    /// as their delays are shorter than a clock cycle.
    fn clock_edge(&mut self, bus: &BusOutputs) -> BusInputs;
}

/// A device on the expansion bus, with its state. [`Expansion`] only names the units that a machine can be configured
/// with, as a value that its configuration holds, while the board holds the unit itself, which tests can replace with
/// a device that drives the bus.
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub enum Unit {
    Pc8033(Pc8033),
    Pc8011(Pc8011),
    Pc8012(Pc8012),
    /// A PC-8013, which is a PC-8012 that comes with a RAM card.
    Pc8013(Pc8012),
    /// A device that tests the bus, by driving the signals that it is given.
    #[cfg(test)]
    Test(tests::Driver),
}

impl Unit {
    pub(super) fn new(expansion: Expansion) -> Self {
        match expansion {
            Expansion::Pc8033 => Unit::Pc8033(Pc8033::default()),
            Expansion::Pc8011 { mode_switch, memory_packs, serial_rates } => {
                Unit::Pc8011(Pc8011::new(mode_switch, memory_packs, serial_rates))
            }
            Expansion::Pc8012 { ram_cards } => {
                Unit::Pc8012(Pc8012::new(ram_cards.into_iter().flatten()))
            }
            Expansion::Pc8013 { ram_card, ram_cards } => Unit::Pc8013(Pc8012::new(
                std::iter::once(ram_card).chain(ram_cards.into_iter().flatten()),
            )),
        }
    }

    /// Returns the configuration that gives this unit, or nothing for a device that only tests the bus.
    #[cfg(feature = "state")]
    pub(super) fn configuration(&self) -> Option<Expansion> {
        match self {
            Unit::Pc8033(_) => Some(Expansion::Pc8033),
            Unit::Pc8011(unit) => Some(Expansion::Pc8011 {
                mode_switch: unit.mode_switch,
                memory_packs: unit.memory_packs(),
                serial_rates: unit.serial_rates(),
            }),
            Unit::Pc8012(unit) => {
                let mut ram_cards = [None; PC8012_SLOTS];
                for (slot, card) in ram_cards.iter_mut().zip(&unit.ram_cards) {
                    *slot = Some(card.jumpers);
                }
                Some(Expansion::Pc8012 { ram_cards })
            }
            Unit::Pc8013(unit) => {
                let mut ram_cards = [None; PC8013_SLOTS];
                for (slot, card) in ram_cards.iter_mut().zip(&unit.ram_cards[1..]) {
                    *slot = Some(card.jumpers);
                }
                Some(Expansion::Pc8013 { ram_card: unit.ram_cards[0].jumpers, ram_cards })
            }
            #[cfg(test)]
            Unit::Test(_) => None,
        }
    }

    /// Puts PROMs with the given contents in the sockets of the unit, from the first one, if it has them.
    pub(super) fn set_proms(&mut self, contents: &[u8]) {
        let (proms, size) = match self {
            Unit::Pc8011(unit) => (&mut unit.proms, PC8011_PROM_AREA_SIZE),
            Unit::Pc8012(unit) | Unit::Pc8013(unit) => (&mut unit.prom, PROM_SIZE),
            _ => return,
        };
        assert!(contents.len() <= size, "the contents of the PROMs are too large");
        *proms = contents.to_vec();
    }

    /// Returns the contents of the PROMs of the unit, which are empty if it has none.
    #[cfg(feature = "state")]
    pub(super) fn proms(&self) -> &[u8] {
        match self {
            Unit::Pc8011(unit) => &unit.proms,
            Unit::Pc8012(unit) | Unit::Pc8013(unit) => &unit.prom,
            _ => &[],
        }
    }

    /// Returns the port of the unit for a mini disk unit, if it has one.
    pub(super) fn disk_port(&mut self) -> Option<&mut DiskPort> {
        match self {
            Unit::Pc8033(pc8033) => Some(&mut pc8033.disk_port),
            Unit::Pc8011(unit) => Some(&mut unit.disk_port),
            Unit::Pc8012(unit) | Unit::Pc8013(unit) => Some(&mut unit.disk_port),
            #[cfg(test)]
            Unit::Test(_) => None,
        }
    }

    #[cfg(feature = "state")]
    pub(super) fn disk_port_ref(&self) -> Option<&DiskPort> {
        match self {
            Unit::Pc8033(pc8033) => Some(&pc8033.disk_port),
            Unit::Pc8011(unit) => Some(&unit.disk_port),
            Unit::Pc8012(unit) | Unit::Pc8013(unit) => Some(&unit.disk_port),
            #[cfg(test)]
            Unit::Test(_) => None,
        }
    }

    fn device(&mut self) -> &mut dyn Device {
        match *self {
            Unit::Pc8033(ref mut device) => device,
            Unit::Pc8011(ref mut device) => device,
            Unit::Pc8012(ref mut device) | Unit::Pc8013(ref mut device) => device,
            #[cfg(test)]
            Unit::Test(ref mut device) => device,
        }
    }
}

impl Device for Unit {
    fn clock_edge(&mut self, bus: &BusOutputs) -> BusInputs {
        self.device().clock_edge(bus)
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// Drives the given signals, and records the state of the bus after each edge.
    #[derive(Default)]
    #[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
    pub struct Driver {
        pub inputs: BusInputs,
        pub outputs: Vec<BusOutputs>,
    }

    impl Device for Driver {
        fn clock_edge(&mut self, bus: &BusOutputs) -> BusInputs {
            self.outputs.push(*bus);
            self.inputs
        }
    }
}
