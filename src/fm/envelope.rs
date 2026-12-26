//! The envelope generators of a YM2203, which set the levels of the slots.

/// The bits of the shape of an SSG-type envelope (manual, pp. 28-29).
mod shape {
    pub const HOLD: u8 = 1 << 0;
    pub const ALTERNATE: u8 = 1 << 1;
    pub const ATTACK: u8 = 1 << 2;
    pub const ENABLE: u8 = 1 << 3;
}

/// The level at which a ramp of an SSG-type envelope is over, 48 dB. The heading of table 3-11 in the manual (p. 29)
/// says 95 dB, but its times from 10 % to 90 % of the amplitude, which are 19 dB apart, are those of a ramp of 48 dB.
const RAMP_END: u16 = 0x200;
/// The lowest rate of an attack that takes no time (manual, table 3-9, p. 26).
const INSTANT_RATE: u8 = 62;

/// The counter that sets the pace of the envelopes, whose levels change once every 3 samples.
#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct EnvelopeClock {
    samples: u8,
    /// The next value of the counter, with its carry.
    next: u16,
}

impl EnvelopeClock {
    /// Begins a sample. Returns the value of the counter if the levels change in this sample.
    pub fn run(&mut self) -> Option<u16> {
        self.samples = (self.samples + 1) % 3;
        if self.samples != 0 {
            return None;
        }
        // The counter has 12 bits. Its carry goes around, and is added to the next value.
        let (carry, counter) = (self.next >> 12, self.next & 0xFFF);
        self.next = counter + 1 + carry;
        Some(counter)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
enum State {
    Attack,
    Decay,
    Sustain,
    #[default]
    Release,
}

/// The envelope generator of a slot.
#[derive(Clone, Debug)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct EnvelopeGenerator {
    /// The fields of registers 50 to 90.
    key_scale: u8,
    attack_rate: u8,
    decay_rate: u8,
    sustain_rate: u8,
    sustain_level: u8,
    release_rate: u8,
    shape: u8,

    is_key_on: bool,
    state: State,
    /// The attenuation, of 10 bits in steps of 0.09375 dB.
    level: u16,
    /// Whether the current ramp of an SSG-type envelope goes the other way from the first one.
    is_reversed: bool,
}

impl Default for EnvelopeGenerator {
    fn default() -> Self {
        Self {
            key_scale: 0,
            attack_rate: 0,
            decay_rate: 0,
            sustain_rate: 0,
            sustain_level: 0,
            release_rate: 0,
            shape: 0,
            is_key_on: false,
            state: State::default(),
            level: 0x3FF,
            is_reversed: false,
        }
    }
}

impl EnvelopeGenerator {
    pub fn write(&mut self, register: u8, data: u8) {
        match register >> 4 {
            0x5 => (self.key_scale, self.attack_rate) = (data >> 6, data & 0x1F),
            0x6 => self.decay_rate = data & 0x1F,
            0x7 => self.sustain_rate = data & 0x1F,
            0x8 => (self.sustain_level, self.release_rate) = (data >> 4, data & 0xF),
            0x9 => self.shape = data & 0xF,
            _ => {}
        }
    }

    /// Goes on to the next sample, given the key, the key code, the total level if the CSM mode holds the key or else
    /// 0, and the counter if the levels change in this sample. Returns whether the phase restarts.
    pub fn run(
        &mut self,
        is_key_on: bool,
        key_code: u8,
        csm_level: u16,
        counter: Option<u16>,
    ) -> bool {
        // A slot that has faded out remains silent until its key is on, which also restarts its phase.
        if self.level == 0x3FF && self.state == State::Release && !self.is_key_on && !is_key_on {
            return false;
        }
        let is_ssg = self.shape & shape::ENABLE != 0;
        let is_ramp_over = is_ssg && self.level & RAMP_END != 0;
        if !is_key_on && self.is_inverted() {
            // The release goes on from the level of the output.
            self.level = self.output();
        }
        let was_key_on = std::mem::replace(&mut self.is_key_on, is_key_on);
        let is_key_starting = is_key_on && !was_key_on;
        let is_looping = is_ramp_over && was_key_on && self.shape & shape::HOLD == 0;
        let is_starting = is_key_starting || is_looping;
        if !(is_ssg && is_key_on && was_key_on) {
            self.is_reversed = false;
        } else if is_ramp_over && self.shape & shape::ALTERNATE != 0 {
            self.is_reversed = !self.is_reversed || self.shape & shape::HOLD != 0;
        }

        // The conditions apply to the state and to the level before this sample.
        let (state, level) = (self.state, self.level);
        let is_silent = if is_ssg { level & RAMP_END != 0 } else { level & 0x3F0 == 0x3F0 };
        // These two shapes hold the output at its maximum instead.
        let is_over = is_silent && !(is_key_on && matches!(self.shape, 0xB | 0xD));
        // A sustain level of 15 is 93 dB (manual, p. 27).
        let sustain_level = if self.sustain_level == 15 { 31 } else { self.sustain_level };
        let is_decay_over = level >> 4 == 2 * u16::from(sustain_level);
        self.state = match state {
            _ if is_starting => State::Attack,
            _ if !is_key_on => State::Release,
            State::Attack if level == 0 => State::Decay,
            State::Attack => State::Attack,
            _ if is_over => State::Release,
            State::Decay if is_decay_over => State::Sustain,
            _ => state,
        };

        let is_attack_instant = self.rate(State::Attack, key_code) >= INSTANT_RATE;
        let step = counter.map_or(0, |counter| step(self.rate(state, key_code), counter));
        self.level |= csm_level;
        match state {
            _ if is_starting && is_attack_instant => self.level = csm_level,
            // An attack is exponential, and the other states are linear (manual, p. 37).
            State::Attack if is_key_on && !is_attack_instant && level != 0 => {
                self.level -= ((level + 1) * step).div_ceil(16);
            }
            State::Attack => {}
            // The level only changes from the next sample on.
            _ if is_starting => {}
            _ if is_over => self.level |= 0x3FF,
            _ if is_silent => {}
            State::Decay if is_decay_over => {}
            _ => self.level = (self.level + if is_ssg { 4 * step } else { step }) & 0x3FF,
        }
        is_key_starting || is_ramp_over && self.shape & (shape::HOLD | shape::ALTERNATE) == 0
    }

    /// Returns the rate of a state, from 0 to 63, which the key scaling raises for high notes (manual, p. 24).
    fn rate(&self, state: State, key_code: u8) -> u8 {
        let rate = match state {
            State::Attack => self.attack_rate,
            State::Decay => self.decay_rate,
            State::Sustain => self.sustain_rate,
            State::Release => 2 * self.release_rate + 1,
        };
        match rate {
            0 => 0,
            _ => (2 * rate + (key_code >> (3 - self.key_scale))).min(63),
        }
    }

    /// Returns whether the level is inverted, so that the attenuation decreases.
    fn is_inverted(&self) -> bool {
        const RISING: u8 = shape::ENABLE | shape::ATTACK;
        self.is_key_on && self.is_reversed != (self.shape & RISING == RISING)
    }

    /// Returns the attenuation, of 10 bits.
    pub fn output(&self) -> u16 {
        if self.is_inverted() {
            RAMP_END.wrapping_sub(self.level) & 0x3FF
        } else {
            self.level
        }
    }
}

/// Returns how much a level changes at a rate, for a value of the counter. This gives the decay times of the manual
/// (table 3-9, p. 26).
fn step(rate: u8, counter: u16) -> u16 {
    // The values of the counter, out of 8 and out of 4, for which the level changes, or changes twice as much.
    const SLOW: [u8; 4] = [0b1010_1010, 0b1011_1010, 0b1110_1110, 0b1111_1110];
    const FAST: [u8; 4] = [0b0000, 0b0001, 0b0101, 0b0111];
    let fraction = usize::from(rate % 4);
    match rate / 4 {
        _ if rate == 0 => 0,
        octave @ 0..=11 => {
            let shift = 11 - octave;
            let is_due = counter % (1 << shift) == 0;
            u16::from(is_due && SLOW[fraction] >> (counter >> shift & 0b111) & 1 != 0)
        }
        octave @ 12..=14 => 1 << (octave - 12) << (FAST[fraction] >> (counter & 0b11) & 1),
        _ => 8,
    }
}
