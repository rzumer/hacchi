//! The operator of a YM2203, which computes the outputs of the slots.
//!
//! It adds the logarithm of a sine wave to the attenuation, then takes the exponential of the sum. Both functions are
//! tables in ROM. The formulas below give the same outputs as the model of nukeykt.

use std::f64::consts::PI;
use std::sync::LazyLock;

/// The attenuation of the first quarter of a sine wave, in 256ths of a factor of 2.
static SINE: LazyLock<[u16; 256]> = LazyLock::new(|| {
    std::array::from_fn(|index| {
        let phase = (2 * index + 1) as f64 / 1024.0 * PI;
        (-256.0 * phase.sin().log2()).round() as u16
    })
});

/// The output, without its uppermost bit, for the attenuations below a factor of 2.
static EXPONENTIAL: LazyLock<[u16; 256]> = LazyLock::new(|| {
    std::array::from_fn(|index| {
        let power = ((255 - index) as f64 / 256.0).exp2();
        ((power - 1.0) * 1024.0).round() as u16
    })
});

/// Returns the output of an operator, of 14 bits with its sign, for a phase of 10 bits and for a level of 10 bits, in
/// steps of 0.09375 dB.
pub fn output(phase: u16, level: u16) -> i32 {
    // The output is then 0 at every phase.
    if level == 0x3FF {
        return 0;
    }
    let quarter = if phase & 1 << 8 != 0 { !phase } else { phase } & 0xFF;
    let attenuation = (SINE[usize::from(quarter)] + 4 * level).min(0xFFF);
    let mantissa = 1 << 10 | EXPONENTIAL[usize::from(attenuation & 0xFF)];
    let magnitude = i32::from(mantissa << 2 >> (attenuation >> 8));
    if phase & 1 << 9 != 0 {
        -magnitude
    } else {
        magnitude
    }
}
