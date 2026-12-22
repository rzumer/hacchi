//! The PC-8012 and the PC-8013, NEC's I/O units with slots for cards. NEC's catalogues give their contents
//! (PC-8012, Cat. No. J74009; PC-8013, June 1982):
//! - The PC-8012 has 7 free slots. The PC-8013 has 6, beside a PC-8012-02 card of 32 KB of RAM that comes with it.
//! - Both have the port for a mini disk unit, a socket for a 2716 PROM of 2 KB, and an interrupt controller with a
//!   real-time interrupt every 1.67 ms.
//!
//! The PROM takes the place of the ROM of the PC-8001 at 0000-07FF when bit 0 of port E7 enables it (月刊マイコン, June
//! 1981, pp. 126 and 127, which calls this mode 1, and mode 0 the one with the ROM). The bit is 0 to enable it, and 1
//! to give the ROM back, according to the list of ports on Enri's page on the PC-8001. The page on the PC-8012 has it
//! the other way round, but two programs agree with the list, as they write 1 to port E7 and go on with the ROM in
//! place: the loader of NEC's CP/M 2.2 for the PC-8001A, and one that copies N-BASIC to the RAM of a PC-8012-02
//! (パソコンPCシリーズ 8001・6001 ハンドブック, p. 77). The PROM gives way to the RAM of a card, whose ROMKILL signal
//! turns it off (Enri). The following is assumed:
//! - A power-up or a reset enables the PROM if its socket has one. According to the magazine, a switch chooses the mode
//!   then. It is taken to be the jumper CN2, which Enri relates to the PROM, as the board has no other switch, and its
//!   other jumpers concern interrupts (see [`super::interrupts`]). A PC-8012A with an empty socket and CN2 on pins 1
//!   and 2 starts N-BASIC, so that this position leaves the PROM disabled
//!   (<https://forum.vcfed.org/index.php?threads/searching-for-nec-pc-8001a-software-hardware.36037/>, post 16). Its
//!   other position, on pins 2 and 3, is then the one that enables the PROM. The jumper is taken to be set for what the
//!   socket holds, as a PROM at the address where the CPU starts is there to start the machine.
//! - The ROM of the PC-8001 stays at 0800-1FFF, as the memory map of the magazine has nothing else there, though the
//!   signal that disables it (ROMDS0) acts on the whole of 0000-1FFF. The unit is taken to drive it for the addresses
//!   of the PROM only.
//!
//! Of the cards, only the PC-8012-02 is emulated. The interrupt controller is as well (see [`super::interrupts`]).
//!
//! Both units ground EXTON, so that N-BASIC looks for a disk unit (PC-8001マシン語活用ハンドブック, p. 198, which names
//! the PC-8012). No schematic of either was found, so the 8255 of the disk port is taken to be selected as in the
//! PC-8033.

use super::interrupts::InterruptController;
use super::ram_card::{RamCard, RamCardSlot};
use super::{BusInputs, BusOutputs, Device, DiskPort, PROM_SIZE};

/// The port that enables the PROM.
const PROM_PORT: u8 = 0xE7;

/// A PC-8012 or a PC-8013, with the cards in its slots.
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Pc8012 {
    pub(super) disk_port: DiskPort,
    pub(super) ram_cards: Vec<RamCardSlot>,
    /// The contents of the PROM, which are empty if its socket is.
    #[cfg_attr(feature = "state", serde(skip))]
    pub(super) prom: Vec<u8>,
    is_prom_enabled: bool,
    interrupts: InterruptController,
}

impl Pc8012 {
    /// Returns a unit with PC-8012-02 cards that have the given jumpers.
    pub fn new(ram_cards: impl IntoIterator<Item = RamCard>) -> Self {
        Self {
            disk_port: DiskPort::default(),
            ram_cards: ram_cards.into_iter().map(RamCardSlot::new).collect(),
            prom: Vec::new(),
            is_prom_enabled: false,
            interrupts: InterruptController::pc8012(),
        }
    }
}

impl Device for Pc8012 {
    fn clock_edge(&mut self, bus: &BusOutputs, previous: &BusOutputs) -> BusInputs {
        // The cards and the 8255 share the data bus, where a low output wins.
        let port_data = self.disk_port.clock_edge(bus, previous);
        let mut data = port_data;
        let mut is_rom_killed = false;
        for card in &mut self.ram_cards {
            if let Some(value) = card.clock_edge(bus, previous) {
                data = Some(data.unwrap_or(0xFF) & value);
            }
            is_rom_killed |= card.is_rom_killed();
        }

        if let Some((PROM_PORT, data)) = bus.ended_io_write(previous) {
            self.is_prom_enabled = data & 1 == 0;
        }
        if bus.reset {
            self.is_prom_enabled = !self.prom.is_empty();
        }

        let mut rom_disable = [is_rom_killed; 4];
        let address = usize::from(bus.address);
        if self.is_prom_enabled && !is_rom_killed && address < PROM_SIZE {
            rom_disable[0] = true;
            if bus.mreq && bus.rd {
                data = self.prom.get(address).copied();
            }
        }
        let (vector, int) = self.interrupts.clock_edge(bus, previous, &[]);
        BusInputs { data: vector.or(data), int, exton: true, rom_disable, ..BusInputs::default() }
    }
}
