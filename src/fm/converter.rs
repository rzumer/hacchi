//! An emulator of the Yamaha YM3014B, the converter that turns the output of the FM part of a YM2203 into a voltage.
//!
//! Comments refer to the Japanese data sheet, Yamaha, "YM3014B Floating D/A Converter (DAC-SS)", pp. 6-9 to 6-14. The
//! formula of the English one (LSI-2130143, March 1994, p. 3) lacks the bars over the bits of the exponent.

/// A Yamaha YM3014B, with a buffer for its output as in the basic circuit (p. 6-12).
#[derive(Clone, Copy, Debug)]
pub struct Ym3014 {
    /// The voltage of the power supply, VDD.
    supply: f32,
}

impl Ym3014 {
    /// Returns a converter with the given supply voltage, which is 5 V as a rule (p. 6-12).
    pub fn new(supply: f32) -> Self {
        Self { supply }
    }

    /// Returns the voltage of the output for a word, relative to half the supply voltage (p. 6-11). The word has a
    /// mantissa in offset binary in its lower 10 bits and an exponent in the next 3.
    pub fn output(&self, word: u16) -> f32 {
        let mantissa = f32::from(2 * (word & 0x3FF)) - 1023.0;
        self.supply / 4.0 * mantissa / 1024.0 * 2f32.powi(i32::from(word >> 10) - 7)
    }
}
