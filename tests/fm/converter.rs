//! Tests of the converter of the FM part. Page numbers refer to its data sheet (Yamaha, "YM3014B Floating D/A Converter
//! (DAC-SS)").

use hacchi::fm::Ym3014;

/// The output goes up to VDD/4 from half the supply voltage, and its smallest amplitude is 2^-16 times this (p. 6-11).
#[test]
fn range() {
    let converter = Ym3014::new(5.0);
    for (word, fraction) in [
        (7 << 10 | 0x3FF, 1023.0 / 1024.0),
        (7 << 10, -1023.0 / 1024.0),
        (1 << 10 | 0x200, 1.0 / 65_536.0),
        (1 << 10 | 0x1FF, -1.0 / 65_536.0),
    ] {
        assert_eq!(1.25 * fraction, converter.output(word));
    }
}
