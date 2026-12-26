//! Tests of the SSG. In formulas, n is the division of φM for the SSG.

use super::{chip, run, write, PRESCALERS};
use hacchi::fm::Ym2203;

const NOISE_PERIOD: u8 = 0x06;
const MIXER: u8 = 0x07;
const VOLUME_A: u8 = 0x08;
const ENVELOPE_PERIOD: u8 = 0x0B;
const ENVELOPE_SHAPE: u8 = 0x0D;

/// The value of the mixer that turns every tone and noise off, so that the outputs are at the level of their volume.
const CONSTANT: u8 = 0x3F;

/// The voltages of volumes 0 to 15, relative to a silent output, as jotego measured them (`doc/lab.ods` in the
/// repository jt49).
const VOLUMES: [f32; 16] = [
    0.005, 0.010, 0.015, 0.024, 0.034, 0.049, 0.068, 0.098, 0.137, 0.181, 0.254, 0.347, 0.489,
    0.650, 0.929, 1.237,
];

/// Returns the voltages of channel A from its next change on, for steps of the given duration within which no channel
/// changes.
fn steps(chip: &mut Ym2203, duration: u64, count: usize) -> Vec<f32> {
    chip.run(1 << 20);
    let mut next_step = || {
        let voltage = chip.analog_outputs()[0];
        assert_eq!(duration, chip.run(duration));
        voltage
    };
    (0..count).map(|_| next_step()).collect()
}

/// The frequency of a tone is that of φM divided by 8 * n * TP. It is high for half of the time, and a TP of 0 is the
/// same as 1 (p. 40).
#[test_case::test_case(0, 1; "TP 0")]
#[test_case::test_case(1, 1; "TP 1")]
#[test_case::test_case(0x123, 0x123; "TP 123")]
#[test_case::test_case(0xFFF, 0xFFF; "TP FFF")]
fn tone(tp: u16, period: u64) {
    for prescaler in &PRESCALERS {
        let mut chip = chip(prescaler);
        let [lower, upper] = tp.to_le_bytes();
        for (register, data) in [(0, lower), (1, upper), (MIXER, 0x3E), (VOLUME_A, 0x0F)] {
            write(&mut chip, register, data);
        }
        steps(&mut chip, 1, 1);
        let steps = steps(&mut chip, 4 * prescaler.ssg * period, 5);
        assert!(steps == [0.0, 1.237, 0.0, 1.237, 0.0] || steps == [1.237, 0.0, 1.237, 0.0, 1.237]);
    }
}

/// The frequency of the noise is that of φM divided by 8 * n * NP, and an NP of 0 is the same as 1 (p. 41). It repeats
/// after 131,071 steps, each of which depends on two earlier ones. The manual omits the exponent of this number, so the
/// sequence is that of the model of nukeykt.
#[test_case::test_case(0, 1; "NP 0")]
#[test_case::test_case(1, 1; "NP 1")]
#[test_case::test_case(31, 31; "NP 31")]
fn noise(np: u8, period: u64) {
    for prescaler in &PRESCALERS {
        let mut chip = chip(prescaler);
        for (register, data) in [(NOISE_PERIOD, np), (MIXER, 0x37), (VOLUME_A, 0x0F)] {
            write(&mut chip, register, data);
        }
        let count = if period == 1 { 131_071 + 17 } else { 1000 };
        let steps = steps(&mut chip, 8 * prescaler.ssg * period, count);
        let bits: Vec<_> = steps.into_iter().map(|voltage| voltage == 0.0).collect();
        assert!(bits.contains(&true));
        assert!(bits.windows(18).all(|bits| bits[17] == bits[0] ^ bits[3]));
        if period == 1 {
            assert_eq!(bits[..17], bits[131_071..]);
        }
    }
}

/// A channel is only high while both its tone and its noise are, unless they are off (p. 41).
#[test]
fn mixer() {
    let mut chip = chip(&PRESCALERS[0]);
    // The three tones have the same phase as long as their period does not change. Channel A has the tone and the
    // noise, channel B only the tone, and channel C only the noise.
    write(&mut chip, MIXER, 0x14);
    for channel in 0..3 {
        write(&mut chip, VOLUME_A + channel, 0x0F);
    }
    let mut combinations = 0u8;
    for _ in 0..1000 {
        let [both, tone, noise] = chip.analog_outputs().map(|voltage| voltage > 0.0);
        assert_eq!(tone && noise, both);
        combinations |= 1 << (2 * u8::from(tone) + u8::from(noise));
        chip.run(1 << 20);
    }
    assert_eq!(0b1111, combinations);
}

#[test]
fn volumes() {
    let mut chip = chip(&PRESCALERS[0]);
    write(&mut chip, MIXER, CONSTANT);
    for (volume, voltage) in (0..).zip(VOLUMES) {
        for channel in 0..3 {
            write(&mut chip, VOLUME_A + channel, volume);
        }
        assert_eq!([voltage; 3], chip.analog_outputs());
    }
}

/// The envelope repeats at the frequency of φM divided by 128 * n * EP (p. 42), and has 32 levels (figure 3-5-b, p.
/// 45), whose upper 4 bits are a volume (p. 42). An EP of 0 is the same as 1 according to the model of nukeykt.
#[test_case::test_case(0, 1; "EP 0")]
#[test_case::test_case(1, 1; "EP 1")]
#[test_case::test_case(0x123, 0x123; "EP 123")]
fn envelope_period(ep: u16, period: u64) {
    for prescaler in &PRESCALERS {
        let mut chip = chip(prescaler);
        let [lower, upper] = ep.to_le_bytes();
        for (register, data) in [
            (MIXER, CONSTANT),
            (VOLUME_A, 0x10),
            (ENVELOPE_PERIOD, lower),
            (ENVELOPE_PERIOD + 1, upper),
            (ENVELOPE_SHAPE, 0x0C),
        ] {
            write(&mut chip, register, data);
        }
        let levels = steps(&mut chip, 128 * prescaler.ssg * period / 32, 96);
        assert_eq!(levels[..32], levels[32..64]);
        let start = levels.iter().position(|&level| level == 0.0).unwrap();
        let ramp = &levels[start..][..32];
        assert!(ramp.windows(2).all(|levels| levels[0] < levels[1]));
        assert!(ramp.iter().skip(1).step_by(2).eq(&VOLUMES));
    }
}

/// The shapes of the envelope (figure 3-5-a, p. 44), as the levels at the beginning and at the end of each of the first
/// four ramps. A write restarts the envelope, even if it does not change the shape, as in the model of nukeykt.
#[test_case::test_case(0..4, [(31, 0), (0, 0), (0, 0), (0, 0)]; "falling once")]
#[test_case::test_case(4..8, [(0, 31), (0, 0), (0, 0), (0, 0)]; "rising once")]
#[test_case::test_case(8..9, [(31, 0); 4]; "falling")]
#[test_case::test_case(9..10, [(31, 0), (0, 0), (0, 0), (0, 0)]; "falling and low")]
#[test_case::test_case(10..11, [(31, 0), (0, 31), (31, 0), (0, 31)]; "falling and rising")]
#[test_case::test_case(11..12, [(31, 0), (31, 31), (31, 31), (31, 31)]; "falling and high")]
#[test_case::test_case(12..13, [(0, 31); 4]; "rising")]
#[test_case::test_case(13..14, [(0, 31), (31, 31), (31, 31), (31, 31)]; "rising and high")]
#[test_case::test_case(14..15, [(0, 31), (31, 0), (0, 31), (31, 0)]; "rising and falling")]
#[test_case::test_case(15..16, [(0, 31), (0, 0), (0, 0), (0, 0)]; "rising and low")]
fn envelope_shapes(shapes: std::ops::Range<u8>, ramps: [(u8, u8); 4]) {
    /// The duration of a step, with an EP of 32.
    const STEP: u64 = 4 * 4 * 32;
    let mut chip = chip(&PRESCALERS[0]);
    for (register, data) in [(MIXER, CONSTANT), (VOLUME_A, 0x10), (ENVELOPE_PERIOD, 32)] {
        write(&mut chip, register, data);
    }
    let level = |level: u8| if level == 0 { 0.0 } else { 1.237 };
    for shape in shapes.clone().chain(shapes) {
        write(&mut chip, ENVELOPE_SHAPE, shape);
        for (first, last) in ramps {
            assert_eq!(level(first), chip.analog_outputs()[0]);
            run(&mut chip, 31 * STEP);
            assert_eq!(level(last), chip.analog_outputs()[0]);
            run(&mut chip, STEP);
        }
    }
}
