//! What the AY-3-8910 and the SSG of the YM2203 have in common: the registers, the choice of the volumes, the shift
//! register of the noise and the shapes of the envelope.

/// The bits that each register has (AY-3-8910 data manual, figure 3, p. 11; YM2203 manual, table 2-2, p. 14).
const IMPLEMENTED_BITS: [u8; 16] = [
    0xFF, 0x0F, 0xFF, 0x0F, 0xFF, 0x0F, 0x1F, 0xFF, 0x1F, 0x1F, 0x1F, 0xFF, 0xFF, 0x0F, 0xFF, 0xFF,
];

/// The numbers of the registers. The first ones are the periods of the tones.
mod register {
    pub const NOISE_PERIOD: usize = 0x6;
    pub const MIXER: usize = 0x7;
    pub const VOLUMES: usize = 0x8;
    pub const ENVELOPE_PERIOD: usize = 0xB;
    pub const ENVELOPE_SHAPE: usize = 0xD;
    pub const PORTS: usize = 0xE;
}

/// The bits of the mixer that turn the first port into an output, and the tone and the noise of the first channel off.
/// Those of the next ports and channels follow.
mod mixer {
    pub const TONE_OFF: u8 = 1 << 0;
    pub const NOISE_OFF: u8 = 1 << 3;
    pub const OUTPUT: u8 = 1 << 6;
}

/// The bit of a volume that selects the level of the envelope rather than that of the other four bits.
const ENVELOPE_VOLUME: u8 = 1 << 4;

/// The bits of the shape of the envelope (AY-3-8910 data manual, pp. 25-26; YM2203 manual, p. 43).
mod shape {
    pub const HOLD: u8 = 1 << 0;
    pub const ALTERNATE: u8 = 1 << 1;
    pub const ATTACK: u8 = 1 << 2;
    pub const CONTINUE: u8 = 1 << 3;
}

/// The level of a channel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Volume {
    /// The channel is silent, as its tone or its noise is low.
    Silent,
    /// One of 16 volumes.
    Fixed(u8),
    /// That of the envelope.
    Envelope,
}

/// The registers, which are 0 after a reset, and the one that software has selected.
#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Registers {
    values: [u8; 16],
    selected: Option<usize>,
}

impl Registers {
    /// Selects a register, or none if the address is that of another part or of another chip.
    pub fn select(&mut self, address: u8) {
        self.selected = Some(address.into()).filter(|&register| register < self.values.len());
    }

    /// Writes to the selected register, if any.
    pub fn write(&mut self, data: u8) {
        if let Some(register) = self.selected {
            self.values[register] = data & IMPLEMENTED_BITS[register];
        }
    }

    /// Returns what software reads from the selected register, given the levels that the circuit around the chip drives
    /// on the pins of the ports, and those of the bits that no register drives.
    pub fn read(&self, inputs: [u8; 2], undriven: u8) -> Option<u8> {
        let register = self.selected?;
        Some(match register.checked_sub(register::PORTS) {
            Some(port) => inputs[port] & self.output(port).unwrap_or(0xFF),
            None => self.values[register] | undriven & !IMPLEMENTED_BITS[register],
        })
    }

    /// Returns the value of a port, if it is an output.
    pub fn output(&self, port: usize) -> Option<u8> {
        let is_output = self.values[register::MIXER] & mixer::OUTPUT << port != 0;
        is_output.then(|| self.values[register::PORTS + port])
    }

    /// Returns whether software has selected the shape of the envelope, which restarts when it is written.
    pub fn is_shape_selected(&self) -> bool {
        self.selected == Some(register::ENVELOPE_SHAPE)
    }

    pub fn tone_period(&self, channel: usize) -> u16 {
        self.period(2 * channel)
    }

    pub fn noise_period(&self) -> u8 {
        self.values[register::NOISE_PERIOD]
    }

    pub fn envelope_period(&self) -> u16 {
        self.period(register::ENVELOPE_PERIOD)
    }

    pub fn envelope_shape(&self) -> u8 {
        self.values[register::ENVELOPE_SHAPE]
    }

    /// Returns a period that takes two registers.
    fn period(&self, register: usize) -> u16 {
        u16::from_le_bytes([self.values[register], self.values[register + 1]])
    }

    /// Returns the volume of a channel, given the outputs of its tone generator and of the noise generator.
    pub fn volume(&self, channel: usize, is_tone_high: bool, is_noise_high: bool) -> Volume {
        let mixer = self.values[register::MIXER];
        let is_tone_on = is_tone_high || mixer & mixer::TONE_OFF << channel != 0;
        let is_noise_on = is_noise_high || mixer & mixer::NOISE_OFF << channel != 0;
        let volume = self.values[register::VOLUMES + channel];
        if !(is_tone_on && is_noise_on) {
            Volume::Silent
        } else if volume & ENVELOPE_VOLUME != 0 {
            Volume::Envelope
        } else {
            Volume::Fixed(volume)
        }
    }
}

/// The shift register of the noise generator, which has 17 bits. The last one is the inverse of the output.
#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct NoiseRegister(u32);

impl NoiseRegister {
    pub fn shift(&mut self) {
        let is_feedback_high = (self.0 >> 16 ^ self.0 >> 13) & 1 != 0 || self.0 == 0;
        self.0 = (self.0 << 1 | u32::from(is_feedback_high)) & 0x1_FFFF;
    }

    pub fn is_high(&self) -> bool {
        self.0 >> 16 == 0
    }
}

/// The position of an envelope in its shape, which is made of ramps that end with step `LAST`.
#[derive(Clone, Copy, Debug, Default)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Ramp<const LAST: u8> {
    step: u8,
    /// Whether the first ramp is over.
    is_repeated: bool,
    /// Whether the ramp goes the other way from the first one.
    is_reversed: bool,
}

impl<const LAST: u8> Ramp<LAST> {
    /// Returns whether the envelope stays at this position.
    pub fn is_held(self, shape: u8) -> bool {
        self.is_repeated && shape & shape::HOLD != 0
    }

    pub fn next(self, shape: u8) -> Self {
        if self.step < LAST {
            return Self { step: self.step + 1, ..self };
        }
        Self {
            step: if shape & shape::HOLD != 0 { LAST } else { 0 },
            is_repeated: true,
            is_reversed: self.is_reversed != (shape & shape::ALTERNATE != 0),
        }
    }

    pub fn level(self, shape: u8) -> u8 {
        if self.is_repeated && shape & shape::CONTINUE == 0 {
            0
        } else if self.is_reversed == (shape & shape::ATTACK != 0) {
            LAST - self.step
        } else {
            self.step
        }
    }
}
