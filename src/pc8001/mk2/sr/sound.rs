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
//! - An amplifier adds up the output of the FM part, which a YM3014 converts, those of the SSG and the tone of the
//!   speaker. No schematic of this circuit was found, and a photograph of the board does not show the values of its
//!   resistors (<https://posfie.com/@mucom88/p/eSimK9I?page=9>). They are taken from the PC-8801mkIISR (TM). The
//!   amplifier of that machine also attenuates frequencies above 7.2 kHz (R11 and C12), which is not emulated.
//! - The pins of the two I/O ports of the chip are open, which makes them high. The general-purpose port of the
//!   PC-8801mkIISR is there (PC-8801mkIISR テクニカルメモ, pp. 166 to 168), but this machine does not have it, and
//!   BASIC never reads these ports.

use super::super::super::clock::CPU_EDGE;
use super::super::super::expansion::BusOutputs;
use crate::clock::Duration;
use crate::fm::{Ym2203, Ym3014};
use crate::speaker::Speaker;
use std::ops::RangeInclusive;

/// The ports of the chip.
const PORTS: RangeInclusive<u8> = 0x44..=0x45;
/// The period of its clock.
const PERIOD: Duration = 2 * CPU_EDGE;

/// What a volt of each part of the chip adds to the output of the amplifier, where the tone of the speaker goes from 0
/// to 1. The amplifier (IC14) adds up the currents that its sources send into it, each through a capacitor and
/// a resistor. The values below are in V, kΩ and mA.
mod gain {
    /// The difference between the currents of the two levels of the tone. An open-collector gate (IC4) makes this
    /// signal, with 5.1 kΩ to 10 V (R5) and 7 kΩ to ground (R6), and sends it through 10 kΩ (R12). The first two only
    /// add to this resistance while the signal is high. As the same charge goes through the capacitor in both halves of
    /// a period, the difference depends on the average resistance.
    const TONE: f32 = 10.0 * 7.0 / (5.1 + 7.0) / (10.0 + 5.1 * 7.0 / (5.1 + 7.0) / 2.0);
    /// The output of the converter (IC13) goes through a buffer and 1.6 kΩ (R13).
    pub const FM: f32 = 1.0 / 1.6 / TONE;
    /// The outputs of the SSG are joined through 1 kΩ each (R18 to R20), with 470 Ω to ground (R10) and 1.2 kΩ to the
    /// amplifier (R14). Their voltages are those with a load of 1 kΩ, so a volt sends 1 mA into this node, which all of
    /// these resistors share. The outputs themselves have about 200 Ω, since their voltages are 17% higher with a load
    /// of 10 kΩ (jotego, see [`crate::fm`]).
    pub const SSG: f32 = 1.0 / 1.2 / (3.0 / (1.0 + 0.2) + 1.0 / 0.47 + 1.0 / 1.2) / TONE;
}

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
        speaker: &mut Speaker,
    ) -> bool {
        let is_accessed = |bus: &BusOutputs| bus.cpu.iorq && PORTS.contains(&bus.cpu.port());
        let is_changing = is_accessed(bus) != is_accessed(previous) || bus.reset != previous.reset;
        let is_irq_due = time >= self.next_irq_time;
        // A reset begins on a rising edge, with an opcode fetch. The chip only acts on it from the next cycle on, when
        // the clock of the FM part also restarts in nukeykt's model (see [`crate::fm`]). The second word after it can
        // include one more slot than in this model.
        let is_reset_starting = bus.reset && !previous.reset;
        let time = time + u64::from(is_reset_starting);
        (is_changing || is_irq_due) && self.update_chip(time, bus, is_masked, speaker)
    }

    /// Lets the chip catch up with the CPU, then gives it the levels of its inputs. Returns whether the interrupt
    /// signal becomes active.
    ///
    /// It is not inlined, as inlining it slows down the PC-8001mkII and the PC-8001mkIISR by 2 to 3%.
    #[inline(never)]
    fn update_chip(
        &mut self,
        time: u64,
        bus: &BusOutputs,
        is_masked: bool,
        speaker: &mut Speaker,
    ) -> bool {
        self.run(time, speaker);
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

    /// Lets the chip catch up with the CPU, given the number of clock cycles that have elapsed, and drives the second
    /// channel of the speaker with its sound.
    pub fn run(&mut self, time: u64, speaker: &mut Speaker) {
        while self.time < time {
            let fm = Ym3014::new(5.0).output(self.chip.fm_output());
            let ssg: f32 = self.chip.analog_outputs().iter().sum();
            let periods = self.chip.run(time - self.time);
            speaker.drive(1, gain::FM * fm + gain::SSG * ssg, periods * PERIOD);
            self.time += periods;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cpu::io::Outputs;
    use crate::pc8001::SAMPLE_RATE;

    /// Leaving the chip behind has no effect on what it drives, which is the same as when it goes through every clock
    /// cycle in turn.
    #[test]
    fn late_chip() {
        let mut random = 1u32;
        let mut next = |limit: u32| {
            random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (random >> 16) % limit
        };
        let [mut late, mut punctual] =
            [(); 2].map(|()| (Sound::default(), Speaker::new(SAMPLE_RATE, 2)));
        let mut previous = BusOutputs::default();
        let (mut edges, mut interrupts) = (0, 0);
        let mut values = Vec::new();
        for access in 0..3000 {
            // Most writes set the volume of a channel of the SSG, or start the timers with a short period.
            let is_read = next(4) == 0;
            let address = if access % 100 == 99 { 0x46 } else { 0x44 + access % 2 };
            let data = match next(4) {
                0 => next(0x100) as u8,
                _ if address == 0x44 => [0x08, 0x24, 0x26, 0x27][next(4) as usize],
                _ => 0xE0 | next(0x20) as u8,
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
                let results = [&mut late, &mut punctual].map(|(sound, speaker)| {
                    let is_requesting =
                        sound.clock_edge(edges / 2, &bus, &previous, false, speaker);
                    (sound.chip.read(), is_requesting)
                });
                punctual.0.run(edges / 2, &mut punctual.1);
                assert_eq!(results[1], results[0], "access {access}, edge {edge}");
                let irqs = [late.0.is_interrupting, punctual.0.chip.irq()];
                assert_eq!(irqs[1], irqs[0], "access {access}, edge {edge}");
                values.extend(results[0].0);
                interrupts += u32::from(results[0].1);
                previous = bus;
            }
        }
        values.sort_unstable();
        values.dedup();
        assert!(values.len() > 100, "the chip only gives {} values", values.len());
        assert!(interrupts > 20, "the chip only requests {interrupts} interrupts");

        late.0.run(edges / 2, &mut late.1);
        let [late, punctual] = [late, punctual].map(|(_, mut speaker)| speaker.take_samples());
        assert_eq!(late.len(), punctual.len());
        assert!(late.iter().zip(&punctual).all(|(a, b)| (a - b).abs() < 1e-5));
        assert!(late.iter().any(|sample| *sample > 0.1));
    }

    /// A reset that begins in the middle of a clock cycle acts from the next one on. The clock of the FM part restarts
    /// then, which sets the times at which the converter takes the words.
    #[test]
    fn reset() {
        let (mut sound, mut chip) = (Sound::default(), Ym2203::default());
        let mut speaker = Speaker::new(SAMPLE_RATE, 2);
        let mut previous = BusOutputs::default();
        let mut words = Vec::new();
        for edge in 1..1000 {
            let bus = BusOutputs { reset: edge > 20 && edge < 200, ..BusOutputs::default() };
            if edge % 2 == 0 {
                chip.run(1);
            }
            chip.set_reset(bus.reset && previous.reset);
            sound.clock_edge(edge / 2, &bus, &previous, false, &mut speaker);
            sound.run(edge / 2, &mut speaker);
            assert_eq!(chip.fm_output(), sound.chip.fm_output(), "edge {edge}");
            words.push(chip.fm_output());
            previous = bus;
        }
        words.dedup();
        assert_eq!(3, words.len());
    }
}
