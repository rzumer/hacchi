//! The PC-8012 and the PC-8013, NEC's I/O units with slots for cards. NEC's catalogs give their contents
//! (PC-8012, Cat. No. J74009; PC-8013, June 1982):
//! - The PC-8012 has 7 free slots. The PC-8013 has 6, beside a PC-8012-02 card of 32 KB of RAM that comes with it.
//! - Both have the port for a mini disk unit, a socket for a 2716 PROM of 2 KB, and an interrupt controller with a
//!   real-time interrupt every 1.67 ms.
//!
//! The PROM is at 0000-07FF when bit 0 of port E7 enables it (月刊マイコン, June 1981, pp. 126 and 127, which calls this
//! mode 1, and mode 0 the one with the ROM). The first ROM of the PC-8001 is then disabled as a whole, at 0000-1FFF
//! (堀口勉 of NEC, "PC-8001用拡張ユニットPC-8012の概要と使い方", インターフェース, September 1980, pp. 134-135, read in
//! the excerpts of the National Diet Library).
//!
//! The bit is 0 to enable it, and 1 to give the ROM back, according to the list of ports on Enri's page on the PC-8001.
//! The page on the PC-8012 has it the other way round, but two programs agree with the list, as they write 1 to port
//! E7 and go on with the ROM in place: the loader of NEC's CP/M 2.2 for the PC-8001A, and one that copies N-BASIC to
//! the RAM of a PC-8012-02 (パソコンPCシリーズ 8001・6001 ハンドブック, p. 77). The PROM gives way to the RAM of a card,
//! whose ROMKILL signal turns it off (Enri). The following is assumed:
//! - Power-on and a reset enable the PROM if its socket has one. According to the magazine, a switch chooses the mode
//!   then. It is taken to be the jumper CN2, which Enri relates to the PROM, as the board has no other switch, and its
//!   other jumpers concern interrupts (see [`super::interrupts`]). A PC-8012A with an empty socket and CN2 on pins 1
//!   and 2 starts N-BASIC, so that this position leaves the PROM disabled
//!   (<https://forum.vcfed.org/index.php?threads/searching-for-nec-pc-8001a-software-hardware.36037/>, post 16). Its
//!   other position, on pins 2 and 3, is then the one that enables the PROM. Enri's page on the PC-8012 has this the
//!   other way round as well. The jumper is taken to be set for what the socket holds, as a PROM at the address where
//!   the CPU starts is there to start the machine.
//! - The bus floats at 0800-1FFF while the PROM is enabled, as the memory map of the magazine has the PROM at 0000-07FF
//!   only. No source says whether it repeats up to 1FFF.
//!
//! Of the cards, only those that add RAM are emulated (see [`super::ram_card`]). The interrupt controller is as well
//! (see [`super::interrupts`]).
//!
//! The port for a disk unit is the circuit of the PC-8033 (月刊マイコン, May 1981, p. 127; see [`super::pc8033`]). It
//! grounds EXTON, so that N-BASIC looks for a disk unit (PC-8001マシン語活用ハンドブック, p. 198). Both sources name
//! the PC-8012, and the PC-8013 is taken to be the same.

use super::interrupts::InterruptController;
use super::ram_card::{RamCard, RamCards};
use super::{BusInputs, BusOutputs, Device, DiskPort};
use crate::pc8001::ROM_SOCKETS;

/// The port that enables the PROM.
const PROM_PORT: u8 = 0xE7;

/// A PC-8012 or a PC-8013, with the cards in its slots.
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Pc8012 {
    pub(super) disk_port: DiskPort,
    ram_cards: RamCards,
    /// The contents of the PROM, which are empty if its socket is.
    #[cfg_attr(feature = "state", serde(skip))]
    pub(super) prom: Vec<u8>,
    is_prom_enabled: bool,
    interrupts: InterruptController,
}

impl Pc8012 {
    /// Returns a unit with the given cards.
    pub(super) fn new(ram_cards: impl IntoIterator<Item = RamCard>) -> Self {
        Self {
            disk_port: DiskPort::default(),
            ram_cards: RamCards::new(ram_cards),
            prom: Vec::new(),
            is_prom_enabled: false,
            interrupts: InterruptController::new(1, 0),
        }
    }
}

impl Device for Pc8012 {
    fn clock_edge(&mut self, bus: &BusOutputs, previous: &BusOutputs) -> BusInputs {
        let card_data = self.ram_cards.clock_edge(bus, previous);
        let mut data = self.disk_port.clock_edge(bus, previous).or(card_data);
        let is_rom_killed = self.ram_cards.is_rom_killed();

        if let Some((PROM_PORT, data)) = bus.cpu.ended_io_write(&previous.cpu) {
            self.is_prom_enabled = data & 1 == 0;
        }
        if bus.reset {
            self.is_prom_enabled = !self.prom.is_empty();
        }

        let mut rom_disable = [is_rom_killed; ROM_SOCKETS];
        if self.is_prom_enabled && !is_rom_killed {
            rom_disable[0] = true;
            if bus.cpu.mreq && bus.cpu.rd {
                data = self.prom.get(usize::from(bus.cpu.address)).copied();
            }
        }
        let (vector, int) = self.interrupts.clock_edge(bus, previous, 0);
        BusInputs { data: vector.or(data), int, exton: true, rom_disable, ..BusInputs::default() }
    }
}
