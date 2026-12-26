//! The FM part of a YM2203, a pipeline that computes the 12 slots one after the other.

use super::envelope::{EnvelopeClock, EnvelopeGenerator};
use super::operator;
use super::phase::{Frequency, PhaseGenerator};
use super::SLOTS;

/// The slots that modulate each slot of a channel, for the 8 algorithms (manual, figure 3-2, p. 33). As everywhere in
/// this file, the slots are in the order of the pipeline, which is 1, 3, 2, 4 (p. 11).
const MODULATORS: [[u8; 4]; 8] = {
    const S1: u8 = 1 << 0;
    const S3: u8 = 1 << 1;
    const S2: u8 = 1 << 2;
    [
        [0, S2, S1, S3],
        [0, S1 | S2, 0, S3],
        [0, S2, 0, S1 | S3],
        [0, 0, S1, S2 | S3],
        [0, 0, S1, S3],
        [0, S1, S1, S1],
        [0, 0, S1, 0],
        [0, 0, 0, 0],
    ]
};
/// The first algorithm in which each slot is a carrier. It then is one in the next algorithms as well.
const CARRIER_ALGORITHMS: [u8; 4] = [7, 5, 4, 0];

/// The word of a silent sample.
pub const SILENCE: u16 = 0x600;

/// The mode of channel 3 (manual, table 3-1, p. 18).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
enum Mode {
    #[default]
    Normal,
    /// Every slot has its own frequency.
    SlotFrequencies,
    /// The same, and timer A keys the slots on.
    Csm,
}

#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
struct Channel {
    frequency: Frequency,
    feedback: u8,
    algorithm: u8,
    /// The keys of slots 1 to 4, from bit 0.
    keys: u8,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
struct Slot {
    total_level: u8,
    phase: PhaseGenerator,
    envelope: EnvelopeGenerator,
    /// The sum of the outputs of its modulators.
    modulation: i32,
    /// The levels of the envelope and of register 40 in the previous sample.
    levels: [u16; 2],
    /// The last two outputs.
    outputs: [i32; 2],
}

impl Default for Slot {
    fn default() -> Self {
        Self {
            total_level: 0,
            phase: PhaseGenerator::default(),
            envelope: EnvelopeGenerator::default(),
            modulation: 0,
            levels: [0x3FF, 0],
            outputs: [0; 2],
        }
    }
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Synthesizer {
    mode: Mode,
    /// Register 28, which sets the keys of a channel when it reaches the registers.
    key_register: u8,
    channels: [Channel; 3],
    /// Registers A8 to AA, the frequencies of three slots of channel 3.
    slot_frequencies: [Frequency; 3],
    /// The upper bytes of a frequency that software has written last, to registers A4 to A6 and AC to AE. They take
    /// effect along with the lower byte (manual, p. 30).
    upper_bytes: [u8; 2],
    slots: [Slot; SLOTS],

    envelope_clock: EnvelopeClock,
    /// The counter of the envelopes, if their levels change in this sample.
    envelope_counter: Option<u16>,
    /// Whether timer A holds the keys of channel 3 in the CSM mode.
    is_csm_key_on: bool,
    /// The key code of the slot that reaches the envelope generator on the next clock.
    key_code: u8,

    /// The sum of the carriers so far in this sample.
    sum: i32,
    /// The words for the converter of the sample that is being sent and of the next one.
    words: [u16; 2],
}

impl Default for Synthesizer {
    fn default() -> Self {
        Self {
            mode: Mode::default(),
            key_register: 0,
            channels: Default::default(),
            slot_frequencies: Default::default(),
            upper_bytes: [0; 2],
            slots: Default::default(),
            envelope_clock: EnvelopeClock::default(),
            envelope_counter: None,
            is_csm_key_on: false,
            key_code: 0,
            sum: 0,
            words: [SILENCE; 2],
        }
    }
}

impl Synthesizer {
    /// Runs an internal clock during a reset, given the position that it would have without it. A reset clears all
    /// registers (manual, p. 15), and here the levels of the envelopes as well. The first word after it is that of the
    /// lowest sum. The running sum stays, so the second word is that of the sample that the reset interrupts, as in the
    /// model of nukeykt.
    pub fn reset(&mut self, position: usize) {
        // The output that leaves the pipeline is still added. Whether it is that of a carrier depends on the position,
        // which is already 0, so the algorithm applies to it as to the output of a slot 2.
        let slot = (position + SLOTS - 5) % SLOTS;
        self.add_output(slot, 2);
        // The next clock begins a new sum if this one has all slots.
        let sum = if slot == 4 { 0 } else { self.sum };
        *self = Self { sum, words: [self.words[0], 0x1C00], ..Self::default() };
    }

    /// Writes one of the registers below 30.
    pub fn write_mode(&mut self, register: u8, data: u8) {
        match register {
            0x27 => {
                self.mode = match data >> 6 {
                    0b00 => Mode::Normal,
                    0b10 => Mode::Csm,
                    // The manual does not list both bits together, which act like the lower one in the model of
                    // nukeykt.
                    _ => Mode::SlotFrequencies,
                }
            }
            0x28 => self.key_register = data,
            _ => {}
        }
    }

    /// Turns the keys of channel 3 on for a sample in the CSM mode, as timer A begins a period.
    pub fn key_on_csm(&mut self) {
        self.is_csm_key_on = self.mode == Mode::Csm;
    }

    /// Runs one internal clock, given its position in the sample and the register from 30 on that is being written. The
    /// stages of the pipeline work on different slots at the same time. A slot goes through them as follows, where
    /// clock 0 is the one whose position is the number of the slot:
    /// - Clock -1: the outputs of its modulators are added.
    /// - Clock 0: the phase generator.
    /// - Clock 1: the envelope generator, then the registers.
    /// - Clock 2: the operator, which uses the levels of the previous sample.
    /// - Clock 5: the output is added to the sum.
    pub fn clock(&mut self, position: usize, write: Option<(u8, u8)>) {
        if position == 1 {
            self.envelope_counter = self.envelope_clock.run();
        }
        let slot_at =
            |clock: usize| position.checked_sub(clock).unwrap_or(position + SLOTS - clock);
        self.add_modulators(slot_at(SLOTS - 1));
        self.run_operator(slot_at(2));
        self.add_output(slot_at(5), slot_at(5) / 3);
        self.run_envelope(slot_at(1));
        self.run_phase(slot_at(0));
        self.write(slot_at(1), write);
    }

    fn add_modulators(&mut self, slot: usize) {
        let channel = slot % 3;
        let modulators = MODULATORS[usize::from(self.channels[channel].algorithm)][slot / 3];
        self.slots[slot].modulation = (0..3)
            .filter(|modulator| modulators >> modulator & 1 != 0)
            .map(|modulator| self.slots[3 * modulator + channel].outputs[0])
            .sum();
    }

    fn run_phase(&mut self, slot: usize) {
        let is_split = slot % 3 == 2 && self.mode != Mode::Normal;
        let frequency = match slot / 3 {
            // Slots 1, 3 and 2 take registers A9, A8 and AA (manual, p. 31).
            slot @ 0..=2 if is_split => self.slot_frequencies[[1, 0, 2][slot]],
            _ => self.channels[slot % 3].frequency,
        };
        self.key_code = frequency.key_code();
        self.slots[slot].phase.run(frequency);
    }

    fn run_envelope(&mut self, slot: usize) {
        let Slot { total_level, phase, envelope, .. } = &mut self.slots[slot];
        let is_csm_key_on = slot % 3 == 2 && self.is_csm_key_on;
        let key = 1 << [0, 2, 1, 3][slot / 3];
        let is_key_on = is_csm_key_on || self.channels[slot % 3].keys & key != 0;
        let csm_level = if is_csm_key_on { 8 * u16::from(*total_level) } else { 0 };
        if envelope.run(is_key_on, self.key_code, csm_level, self.envelope_counter) {
            phase.restart();
        }
        if slot == SLOTS - 1 {
            self.is_csm_key_on = false;
        }
    }

    fn run_operator(&mut self, slot: usize) {
        let feedback = self.channels[slot % 3].feedback;
        let is_csm = slot % 3 == 2 && self.mode == Mode::Csm;
        let Slot { total_level, phase, envelope, modulation, levels, outputs } =
            &mut self.slots[slot];
        // Slot 1 modulates itself with its last two outputs, by up to 4π (manual, table 3-12, p. 32). The modulators of
        // the other slots shift their phases by up to 8π each, as in the model of nukeykt.
        let shift = match (slot / 3, feedback) {
            (0, 0) => 0,
            (0, _) => (outputs[0] + outputs[1]) >> (10 - feedback),
            _ => *modulation >> 1,
        };
        let phase = phase.output().wrapping_add_signed(shift as i16);
        // The CSM mode has already set the total level in the envelope.
        let [level, total] = *levels;
        let level = if is_csm { level } else { (level + total).min(0x3FF) };
        *outputs = [operator::output(phase, level), outputs[0]];
        *levels = [envelope.output(), 8 * u16::from(*total_level)];
    }

    /// Adds the output of a slot to the sum if it is a carrier, given its place in the channel.
    fn add_output(&mut self, slot: usize, place: usize) {
        if slot == 5 {
            // The sum has the 12 slots. The next one begins with slot 3 of channel 3, which is thus heard a sample
            // later than slot 3 of the other channels, as in the model of nukeykt.
            self.words = [self.words[1], word(self.sum)];
            self.sum = 0;
        }
        if self.channels[slot % 3].algorithm >= CARRIER_ALGORITHMS[place] {
            self.sum += self.slots[slot].outputs[0];
        }
    }

    /// Writes a register if it belongs to the given slot or to its channel.
    fn write(&mut self, slot: usize, write: Option<(u8, u8)>) {
        let index = slot % 3;
        let channel = &mut self.channels[index];
        if slot < 3 && usize::from(self.key_register & 0b11) == index {
            channel.keys = self.key_register >> 4;
        }
        let Some((register, data)) = write else { return };
        if usize::from(register & 0b11) != index {
            return;
        }
        match register {
            0x30..=0x9F if usize::from(register >> 2 & 0b11) == slot / 3 => {
                let slot = &mut self.slots[slot];
                match register >> 4 {
                    0x3 => slot.phase.write(data),
                    0x4 => slot.total_level = data & 0x7F,
                    _ => slot.envelope.write(register, data),
                }
            }
            0xA0..=0xA2 => channel.frequency = Frequency::new(self.upper_bytes[0], data),
            0xA4..=0xA6 => self.upper_bytes[0] = data,
            0xA8..=0xAA => self.slot_frequencies[index] = Frequency::new(self.upper_bytes[1], data),
            0xAC..=0xAE => self.upper_bytes[1] = data,
            0xB0..=0xB2 => {
                (channel.feedback, channel.algorithm) = (data >> 3 & 0b111, data & 0b111)
            }
            _ => {}
        }
    }

    /// Sends a bit of the word again, given the number of edges of the internal clock since the beginning of the
    /// sample. The converter then loses the first bit that it has taken, and the others up to this one move down.
    pub fn repeat_bit(&mut self, edges: usize) {
        // A bit is sent on every edge from the second one on, beginning with the lowest.
        if let Some(bit @ 0..=12) = edges.checked_sub(2) {
            let earlier_bits = (1 << bit) - 1;
            let word = self.words[0];
            self.words[0] = word & !earlier_bits | word >> 1 & earlier_bits;
        }
    }

    /// Returns the word that is being sent to the converter.
    pub fn word(&self) -> u16 {
        self.words[0]
    }
}

/// Returns a sum as a word for the converter, which has a mantissa of 9 bits, a sign, which is set for positive values,
/// and an exponent of 3 bits, from the lowest bit on (manual, pp. 38-39).
fn word(sum: i32) -> u16 {
    let sum = sum.clamp(i16::MIN.into(), i16::MAX.into());
    let magnitude = if sum < 0 { !sum } else { sum };
    let exponent = (32 - magnitude.leading_zeros()).saturating_sub(8).max(1);
    let mantissa = (sum >> (exponent - 1)) as u16 & 0x1FF;
    (exponent as u16) << 10 | u16::from(sum >= 0) << 9 | mantissa
}
