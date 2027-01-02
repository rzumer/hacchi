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
//! The bit is 0 to enable it, and 1 to give the ROM back, as the listing of a program for the PC-8012 says
//! (インターフェース, July 1981, frame 95 at the same library, read in its excerpts). The loader of NEC's CP/M 2.2 for the
//! PC-8001A writes 1 as well. Enri's page on the PC-8001 agrees, unlike the one on the PC-8012. The PROM gives way to
//! the RAM of a card, whose ROMKILL signal turns it off (Enri).
//!
//! Jumper CN2 chooses whether power-on and a reset select the ROM, on pins 1 and 2, or the PROM, on pins 2 and 3 (堀口,
//! pp. 132-133). The following is assumed:
//! - CN2 is set for what the socket holds, as a PROM at the address where the CPU starts is there to start the machine.
//! - The bus floats at 0800-1FFF while the PROM is enabled, as the memory map of the magazine has the PROM at 0000-07FF
//!   only. No source says whether it repeats up to 1FFF.
//!
//! Of the cards, only those that add RAM are emulated (see [`super::ram_card`]). The interrupt controller is as well
//! (see [`crate::circuits::interrupts`]).
//!
//! The port for a disk unit is the circuit of the PC-8033 (月刊マイコン, May 1981, p. 127; see [`super::pc8033`]). It
//! grounds EXTON, so that N-BASIC looks for a disk unit (PC-8001マシン語活用ハンドブック, p. 198). Both sources name
//! the PC-8012, and the PC-8013 is taken to be the same.

use super::{BusInputs, Device};
use crate::circuits::bus::BusOutputs;
use crate::circuits::disk_port::DiskPort;
use crate::circuits::interrupts::InterruptController;
use crate::circuits::ram_card::{RamCard, RamCards};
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
