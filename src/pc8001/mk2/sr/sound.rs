//! The YM2203 of the PC-8001mkIISR, which is its synthesizer and has two timers.
//!
//! The sources are those of the [parent module](super) and of the [PC-8001mkII](super::super), and NEC's N80SR-BASIC
//! Reference Manual (1985), RM below:
//! - Port 44 takes the address of a register and gives the status, and port 45 takes and gives data (ROM 5D55, KK).
//! - The clock of the chip has the frequency of the CPU clock, 3.9936 MHz. The envelopes of the SSG count half of it,
//!   1.9968 MHz (RM p. 2-150), and BASIC has the closest periods and F-numbers for 12 notes with this clock (ROM 2409
//!   and 2421).
//! - Its interrupt has level 4 (ROM 7F08), and bit 1 of port 33 masks it (KK). BASIC changes this bit in port 32
//!   instead (ROM 5CEA and 5D09), which has no function here. This is taken to be a mistake, since a demonstration on
//!   NEC's system disk of January 1985 has a copy of the second routine that uses port 33.
//!
//! The following is assumed:
//! - The two clocks are in phase. On the PC-8801mkIISR, the chip receives the signal CLK (TM pp. 236-237, reproduced at
//!   <https://ktjdragon.com/nb/misc/atari_pc88>), which is the name of the CPU clock on the PC-8801mkII (TK2 p. 306).
//! - The chip has no other addresses, as on the PC-8801FH, and its accesses have no WAIT states, as measured on
//!   a PC-8801MA at 4 MHz (<https://github.com/MiSTer-devel/PC88_MiSTer/pull/94>).
//! - The mask is a gate between the chip and the interrupt controller, like that of the PC-8801mkIISR (TM, IC24). The
//!   controller has a flip-flop that is set when this signal becomes active, and that requests the interrupt until it
//!   is acknowledged, like those of the slots on the first PC-8801 (K88 p. 245) and on the PC-8801mkII (TK2 p. 270).
//!   There is thus a single interrupt for as long as the signal stays active, and one when a mask ends while the chip
//!   requests it.

use super::super::super::expansion::BusOutputs;
use crate::fm::Ym2203;
use std::ops::RangeInclusive;

/// The ports of the chip.
const PORTS: RangeInclusive<u8> = 0x44..=0x45;

/// The YM2203, which does not run on every clock edge. It is left behind until an access or a reset begins or ends, or
/// until IRQ can change, and then catches up at once.
#[derive(Default)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Sound {
    pub chip: Ym2203,
    /// The number of clock cycles that the chip has gone through, and that after which IRQ can change next.
    time: u64,
    next_irq_time: u64,
    /// Whether IRQ is active and not masked.
    is_interrupting: bool,
}

impl Sound {
    /// Updates the chip after an edge of the CPU clock, given the number of clock cycles that have elapsed, the state
    /// of the bus after this edge and after the previous one, and whether the interrupt is masked. Returns whether the
    /// interrupt signal becomes active.
    ///
    /// Clock cycles begin with a falling edge here, like the periods of the chip. An access begins on the rising edge
    /// of T2, and the chip then goes through the cycle in progress and the next two before it ends.
    pub fn clock_edge(
        &mut self,
        time: u64,
        bus: &BusOutputs,
        previous: &BusOutputs,
        is_masked: bool,
    ) -> bool {
        let is_accessed = |bus: &BusOutputs| bus.cpu.iorq && PORTS.contains(&bus.cpu.port());
        let is_changing = is_accessed(bus) != is_accessed(previous) || bus.reset != previous.reset;
        let is_irq_due = time >= self.next_irq_time;
        // A reset begins on a rising edge, with an opcode fetch. The chip only acts on it from the next cycle on, when
        // the clock of the FM part also restarts in nukeykt's model (see [`crate::fm`]). The second word after it can
        // include one more slot than in this model.
        let is_reset_starting = bus.reset && !previous.reset;
        let time = time + u64::from(is_reset_starting);
        (is_changing || is_irq_due) && self.update_chip(time, bus, is_masked)
    }

    /// Lets the chip catch up with the CPU, then gives it the levels of its inputs. Returns whether the interrupt
    /// signal becomes active.
    ///
    /// It is not inlined, as inlining it slows down the PC-8001mkII and the PC-8001mkIISR by 2 to 3%.
    #[inline(never)]
    fn update_chip(&mut self, time: u64, bus: &BusOutputs, is_masked: bool) -> bool {
        while self.time < time {
            self.time += self.chip.run(time - self.time);
        }
        self.chip.set_bus(bus.access(PORTS));
        self.chip.set_reset(bus.reset);
        self.next_irq_time = self.chip.time_to_irq().map_or(u64::MAX, |periods| time + periods);
        self.update_interrupt(is_masked)
    }

    /// Updates the interrupt signal after a change of IRQ or of the mask, and returns whether it becomes active.
    pub fn update_interrupt(&mut self, is_masked: bool) -> bool {
        let was_interrupting = self.is_interrupting;
        self.is_interrupting = self.chip.irq() && !is_masked;
        self.is_interrupting && !was_interrupting
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cpu::io::Outputs;

    /// Leaving the chip behind has no effect on what it drives, which is the same as when it goes through every clock
    /// cycle in turn.
    #[test]
    fn late_chip() {
        let mut random = 1u32;
        let mut next = |limit: u32| {
            random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (random >> 16) % limit
        };
        let (mut sound, mut punctual) = (Sound::default(), Ym2203::default());
        let mut previous = BusOutputs::default();
        let (mut edges, mut interrupts) = (0, 0);
        let mut values = Vec::new();
        for access in 0..3000 {
            // Most of the data starts the timers with a short period.
            let is_read = next(4) == 0;
            let address = if access % 100 == 99 { 0x46 } else { 0x44 + access % 2 };
            let data = match next(4) {
                0 => next(0x100) as u8,
                _ if address == 0x44 => [0x24, 0x26, 0x27, 0x27][next(4) as usize],
                _ => 0xF0 | next(0x10) as u8,
            };
            // Some accesses come after a reset, or after a long time.
            let is_reset = access % 200 == 0;
            let delay = if access % 100 == 0 { 200_000 } else { 160 + 2 * next(2000) };
            // An access lasts from the rising edge of T2 to the falling edge of T3, which comes after a WAIT state.
            for edge in 1..=delay + 6 {
                let is_active = edge > delay && edge < delay + 6;
                let cpu = Outputs {
                    address: address as u16,
                    data,
                    iorq: is_active,
                    rd: is_active && is_read,
                    wr: is_active && !is_read,
                    ..Outputs::default()
                };
                let bus =
                    BusOutputs { cpu, reset: is_reset && edge < 160, ..BusOutputs::default() };

                edges += 1;
                if edges % 2 == 0 {
                    punctual.run(1);
                }
                punctual.set_bus(bus.access(PORTS));
                // A reset that begins in the middle of a cycle only acts from the next one on.
                punctual.set_reset(bus.reset && previous.reset);
                interrupts += u32::from(sound.clock_edge(edges / 2, &bus, &previous, false));
                assert_eq!(punctual.read(), sound.chip.read(), "access {access}, edge {edge}");
                assert_eq!(punctual.irq(), sound.chip.irq(), "access {access}, edge {edge}");
                values.extend(sound.chip.read());
                previous = bus;
            }
        }
        values.sort_unstable();
        values.dedup();
        assert!(values.len() > 100, "the chip only gives {} values", values.len());
        assert!(interrupts > 50, "the chip only requests {interrupts} interrupts");
    }
}
