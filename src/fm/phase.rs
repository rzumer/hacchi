//! The phase generators of a YM2203, which set the frequencies of the slots.

/// The frequency of a channel, or that of a slot of channel 3 (manual, pp. 30-31).
#[derive(Clone, Copy, Debug, Default)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Frequency {
    /// The F-number, of 11 bits.
    number: u16,
    /// The octave.
    block: u8,
}

impl Frequency {
    /// Returns the frequency that the two bytes of a pair of registers hold, such as A4 and A0.
    pub fn new(upper: u8, lower: u8) -> Self {
        Self { number: u16::from_be_bytes([upper & 0b111, lower]), block: upper >> 3 & 0b111 }
    }

    /// Returns the key code, on which the detune and the rates of the envelopes depend. It divides an octave in 4,
    /// according to the upper 4 bits of the F-number (manual, p. 36).
    pub fn key_code(self) -> u8 {
        let note = match self.number >> 7 {
            0..=6 => 0,
            7 => 1,
            8 => 2,
            _ => 3,
        };
        self.block << 2 | note
    }
}

/// The phase generator of a slot.
#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct PhaseGenerator {
    /// The two fields of register 30: the detune, whose bit 2 is its sign, and the multiple of the frequency.
    detune: u8,
    multiple: u8,
    /// The phase, whose 20 bits make a whole period.
    phase: u32,
    /// The upper 10 bits of the phase in the current sample, which the operator is about to use.
    output: u16,
}

impl PhaseGenerator {
    pub fn write(&mut self, data: u8) {
        (self.detune, self.multiple) = (data >> 4 & 0b111, data & 0xF);
    }

    /// Goes on to the next sample (manual, p. 34).
    pub fn run(&mut self, frequency: Frequency) {
        self.output = (self.phase >> 10) as u16;
        let base = u32::from(frequency.number) << frequency.block >> 1;
        let detune = self.detune(frequency.key_code());
        let sum = if self.detune & 0b100 != 0 { base.wrapping_sub(detune) } else { base + detune };
        // The sum has 17 bits, so a detune that is larger than the frequency makes it very high.
        let sum = sum & 0x1_FFFF;
        let increment = match self.multiple {
            0 => sum >> 1,
            multiple => sum * u32::from(multiple),
        };
        self.phase = (self.phase + increment) & 0xF_FFFF;
    }

    /// Returns the detune, which is 2 to the power of the key code / 8, times a factor that depends on the setting,
    /// and which is the same for the last 4 key codes. This gives the values of table 3-5 (manual, p. 22).
    fn detune(&self, key_code: u8) -> u32 {
        // The powers of 2 of the 8 key codes in 2 octaves, times 16.
        const POWERS: [u32; 8] = [16, 17, 19, 20, 22, 24, 26, 29];
        let offset = match self.detune & 0b11 {
            0 => return 0,
            1 => 4,
            2 => 12,
            _ => 16,
        };
        let exponent = usize::from(key_code.min(28) + offset);
        POWERS[exponent % 8] >> (5 - exponent / 8)
    }

    /// Goes back to the beginning of the period.
    pub fn restart(&mut self) {
        self.phase = 0;
    }

    pub fn output(&self) -> u16 {
        self.output
    }
}
