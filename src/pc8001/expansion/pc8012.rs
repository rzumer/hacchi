//! The PC-8012 and the PC-8013, NEC's I/O units with slots for cards. NEC's catalogues give their contents
//! (PC-8012, Cat. No. J74009; PC-8013, June 1982):
//! - The PC-8012 has 7 free slots. The PC-8013 has 6, beside a PC-8012-02 card of 32 KB of RAM that comes with it.
//! - Both have the port for a mini disk unit, a socket for a 2716 PROM of 2 KB, and an interrupt controller with a
//!   real-time interrupt every 1.67 ms.
//!
//! Of the cards, only the PC-8012-02 is emulated. The PROM is left out: 月刊マイコン (June 1981, p. 127) has bit 0 of
//! port E7 put it at 0000-07FF, but Enri gives that bit both polarities, and the socket comes empty. The interrupt
//! controller is left out as well.
//!
//! Both units ground EXTON, so that N-BASIC looks for a disk unit (PC-8001マシン語活用ハンドブック, p. 198, which names
//! the PC-8012). No schematic of either
//! was found, so the 8255 of the disk port is taken to be selected as in the PC-8033.

use super::ram_card::{RamCard, RamCardSlot};
use super::{BusInputs, BusOutputs, Device, DiskPort};

/// A PC-8012 or a PC-8013, with the cards in its slots.
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Pc8012 {
    pub(super) disk_port: DiskPort,
    pub(super) ram_cards: Vec<RamCardSlot>,
    /// The state of the bus after the previous edge.
    previous: BusOutputs,
}

impl Pc8012 {
    /// Returns a unit with PC-8012-02 cards that have the given jumpers.
    pub fn new(ram_cards: impl IntoIterator<Item = RamCard>) -> Self {
        Self {
            disk_port: DiskPort::default(),
            ram_cards: ram_cards.into_iter().map(RamCardSlot::new).collect(),
            previous: BusOutputs::default(),
        }
    }
}

impl Device for Pc8012 {
    fn clock_edge(&mut self, bus: &BusOutputs) -> BusInputs {
        // The cards and the 8255 share the data bus, where a low output wins.
        let port_data = self.disk_port.clock_edge(bus, |bus| bus.address as u8 & 0xFC == 0xFC);
        let mut data = port_data;
        let mut is_rom_killed = false;
        for card in &mut self.ram_cards {
            if let Some(value) = card.clock_edge(bus, &self.previous) {
                data = Some(data.unwrap_or(0xFF) & value);
            }
            is_rom_killed |= card.is_rom_killed();
        }
        self.previous = *bus;
        BusInputs { data, exton: true, rom_disable: [is_rom_killed; 4], ..BusInputs::default() }
    }
}
