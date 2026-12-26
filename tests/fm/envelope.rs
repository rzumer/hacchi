//! Tests of the envelopes of the FM part. The output of [`voice`] shows the level of slot 4 of channel 1.

use super::{begin_write, output, register, run, voice, write, MAXIMUM, SAMPLE, SLOTS, WRITE_TIME};
use hacchi::fm::Ym2203;

const SLOT_4: u8 = SLOTS[3];
/// The keys of slots 1 to 3, and those of all slots.
const OTHER_KEYS: u8 = 0x70;
const ALL_KEYS: u8 = 0xF0;

/// The time between two changes of the levels at the highest rates, which is 60 µs in the tables.
const CHANGE: u64 = 3 * SAMPLE;

/// The times in milliseconds that the envelopes take from 96 to 0 dB in an attack, for rates 63 to 24, and from 0 to 96
/// dB otherwise, for rates 63 to 4 (table 3-9, p. 26). A decay of the SSG type only goes to 48 dB. The heading of table
/// 3-11 (p. 29) says 95 dB, but its times from 10 % to 90 % of the amplitude are those of a ramp of 48 dB. The tables
/// have misprints at rates 50, 37, 34 and 33 of the attack, at 50, 43, 38, 9, 8 and 6 of the decay, and at 27 and 10 of
/// the SSG type, which are corrected here.
const ATTACK_TIMES: [f64; 40] = [
    0.00, 0.00, 0.60, 0.60, 0.72, 0.84, 1.01, 1.26, 1.37, 1.60, 1.92, 2.40, 2.50, 2.92, 3.50, 4.38,
    5.01, 5.84, 7.01, 8.76, 10.01, 11.68, 14.02, 17.52, 20.02, 23.35, 28.03, 35.04, 40.05, 46.72,
    56.06, 70.08, 80.09, 93.44, 112.13, 140.16, 160.18, 186.88, 224.25, 280.32,
];
const DECAY_TIMES: [f64; 60] = [
    7.57, 7.57, 7.57, 7.57, 8.65, 10.09, 12.11, 15.14, 17.30, 20.18, 24.22, 30.27, 34.59, 40.36,
    48.43, 60.54, 69.19, 80.72, 96.86, 121.08, 138.38, 161.44, 193.73, 242.16, 276.75, 322.88,
    387.45, 484.32, 553.51, 645.76, 774.91, 968.64, 1107.02, 1291.52, 1549.82, 1937.28, 2214.03,
    2583.04, 3099.65, 3874.55, 4428.07, 5166.08, 6199.30, 7749.12, 8856.14, 10332.15, 12398.59,
    15498.24, 17712.27, 20664.32, 24797.19, 30996.48, 35424.55, 41328.64, 49594.37, 61992.96,
    82657.28, 82657.28, 123985.92, 123985.92,
];
const SSG_TYPE_DECAY_TIMES: [f64; 60] = [
    0.96, 0.96, 0.96, 0.96, 1.10, 1.28, 1.54, 1.92, 2.19, 2.56, 3.07, 3.84, 4.39, 5.12, 6.14, 7.68,
    8.78, 10.24, 12.29, 15.36, 17.55, 20.48, 24.58, 30.72, 35.11, 40.96, 49.15, 61.44, 70.22,
    81.92, 98.30, 122.88, 140.43, 163.84, 196.61, 245.76, 280.87, 327.68, 393.22, 491.52, 561.74,
    655.36, 786.43, 983.04, 1123.47, 1310.72, 1572.86, 1966.08, 2246.95, 2621.44, 3145.73, 3932.16,
    4493.90, 5242.88, 6291.46, 7864.32, 10485.76, 10485.76, 15728.64, 15728.64,
];

/// The number of steps of 0.09375 dB in a decay to 96 dB, according to its time at a rate of 48, which is one step
/// every 60 µs.
const DECAY_STEPS: f64 = 1009.0;

/// Returns the attenuation of slot 4, in steps of 0.09375 dB.
fn level(chip: &Ym2203) -> i32 {
    (-64.0 * (output(chip).abs() / MAXIMUM).log2()).round() as i32
}

/// Returns the settings of a rate for the lower 5 bits of a register and for registers A4 and A0. The frequency stays
/// at 0, but a block of 2 increases every rate by 1 (table 3-8, p. 24).
fn rate_settings(rate: u8) -> (u8, [(u8, u8); 2]) {
    let block = 2 * (rate % 2);
    (rate / 2, [(register::FREQUENCY_UPPER, block << 3), (register::FREQUENCY, 0)])
}

/// Returns a chip with the given registers at the first sample of slot 4, whose attack takes no time.
fn sounding_voice(registers: &[(u8, u8)]) -> Ym2203 {
    let mut chip = voice(registers);
    write(&mut chip, register::KEYS, OTHER_KEYS);
    begin_write(&mut chip, register::KEYS, ALL_KEYS);
    chip.run(1 << 20);
    chip
}

/// Asserts that the level increases by the given number of steps in the given time, in milliseconds at 1.2 MHz. This
/// only runs the chip until the pattern of the changes at this rate repeats.
fn assert_time(expected: f64, chip: &mut Ym2203, rate: u8, steps: f64) {
    let changes = 1 << 14u8.saturating_sub(rate / 4).clamp(3, 12);
    // The rate may only have been written now.
    run(chip, 2 * CHANGE);
    let start = level(chip);
    run(chip, changes * CHANGE);
    let time = steps / f64::from(level(chip) - start) * changes as f64 * 0.060;
    let tolerance = 0.005 + 0.001 * expected;
    assert!((time - expected).abs() <= tolerance, "{time} ms instead of {expected} at {rate}");
}

#[test]
fn attack_times() {
    let samples = |rate: u8| {
        let (attack, frequency) = rate_settings(rate);
        let mut chip = voice(&frequency);
        write(&mut chip, register::KEY_SCALE_ATTACK + SLOT_4, attack);
        write(&mut chip, register::KEYS, OTHER_KEYS);
        begin_write(&mut chip, register::KEYS, ALL_KEYS);
        let mut is_over = || {
            run(&mut chip, SAMPLE);
            level(&chip) == 0
        };
        (0..).position(|_| is_over()).unwrap() as f64
    };
    // An attack of rate 63 takes no time, but the chip takes some for any key.
    let delay = samples(63);
    for (rate, time) in (24..64).rev().zip(ATTACK_TIMES) {
        let expected = time / 0.020;
        // The manual derives the times of the other rates from those of every fourth one, which is not exact.
        let tolerance = if rate % 4 == 0 { 0.02 } else { 0.08 };
        let difference = samples(rate) - delay - expected;
        assert!(difference.abs() <= 3.0 + tolerance * expected, "{difference} samples at {rate}");
    }
}

#[test]
fn decay_times() {
    for (rate, time) in (4..64).rev().zip(DECAY_TIMES) {
        let (data, frequency) = rate_settings(rate);
        for (register, sustain_level) in [(register::DECAY, 0xF0), (register::SUSTAIN, 0x00)] {
            let mut chip = sounding_voice(&[
                (register + SLOT_4, data),
                (register::SUSTAIN_LEVEL_RELEASE + SLOT_4, sustain_level),
                frequency[0],
                frequency[1],
            ]);
            assert_time(time, &mut chip, rate, DECAY_STEPS);
        }
    }
}

/// A release has only the upper 4 bits of its rate, and the lowest one is 1 (p. 27).
#[test]
fn release_times() {
    for release in 1..16 {
        let mut chip = sounding_voice(&[(register::SUSTAIN_LEVEL_RELEASE + SLOT_4, release)]);
        write(&mut chip, register::KEYS, OTHER_KEYS);
        let rate = 4 * release + 2;
        assert_time(DECAY_TIMES[usize::from(63 - rate)], &mut chip, rate, DECAY_STEPS);
    }
}

/// The increases of the rates in table 3-8 (p. 24), for the 4 key scales and for every fourth key code, those of note 0
/// in the 8 blocks.
#[test_case::test_case(0, [0, 0, 1, 1, 2, 2, 3, 3])]
#[test_case::test_case(1, [0, 1, 2, 3, 4, 5, 6, 7])]
#[test_case::test_case(2, [0, 2, 4, 6, 8, 10, 12, 14])]
#[test_case::test_case(3, [0, 4, 8, 12, 16, 20, 24, 28])]
fn key_scale(key_scale: u8, increases: [u8; 8]) {
    for (block, increase) in (0..).zip(increases) {
        let mut chip = sounding_voice(&[
            (register::KEY_SCALE_ATTACK + SLOT_4, key_scale << 6 | 0x1F),
            (register::SUSTAIN + SLOT_4, 14),
            (register::FREQUENCY_UPPER, block << 3),
            (register::FREQUENCY, 0),
        ]);
        let rate = 28 + increase;
        assert_time(DECAY_TIMES[usize::from(63 - rate)], &mut chip, rate, DECAY_STEPS);
    }
}

/// The key scaling does not apply to a rate of 0 (p. 24), which leaves the level as it is.
#[test]
fn rate_0() {
    let mut chip = sounding_voice(&[
        (register::KEY_SCALE_ATTACK + SLOT_4, 3 << 6 | 0x1F),
        (register::FREQUENCY_UPPER, 7 << 3),
        (register::FREQUENCY, 0),
    ]);
    run(&mut chip, 1024 * CHANGE);
    assert_eq!(0, level(&chip));
}

/// The total level has steps of 0.75 dB, and changes the level at once (p. 23).
#[test]
fn total_level() {
    let mut chip = sounding_voice(&[]);
    for total_level in 0..40 {
        write(&mut chip, register::TOTAL_LEVEL + SLOT_4, total_level);
        run(&mut chip, CHANGE);
        assert_eq!(8 * i32::from(total_level), level(&chip));
    }
}

/// The sustain level has steps of 3 dB, but the last one is 93 dB (table 3-10, p. 27), at which slot 4 has no output.
#[test]
fn sustain_level() {
    for sustain_level in 0..16 {
        let mut chip = sounding_voice(&[
            (register::DECAY + SLOT_4, 0x1F),
            (register::SUSTAIN_LEVEL_RELEASE + SLOT_4, sustain_level << 4),
        ]);
        run(&mut chip, 128 * CHANGE);
        // The converter has no 0 but a smallest output of 1/2, which is a level of 896.
        let expected = if sustain_level == 15 { 896 } else { 32 * i32::from(sustain_level) };
        // The output is less precise at low levels.
        assert!((level(&chip) - expected).abs() < 3, "{} at {sustain_level}", level(&chip));
    }
}

/// The SSG type takes 4 steps at a time, and its ramps end at a level of 512.
#[test]
fn ssg_type_decay_times() {
    for (rate, time) in (4..64).rev().zip(SSG_TYPE_DECAY_TIMES) {
        let (data, frequency) = rate_settings(rate);
        let mut chip = sounding_voice(&[
            (register::SUSTAIN + SLOT_4, data),
            (register::SSG_TYPE + SLOT_4, 0x8),
            frequency[0],
            frequency[1],
        ]);
        assert_time(time, &mut chip, rate, 512.0);
    }
}

/// The shapes of the SSG type (figure 3-1, p. 28), as the levels at the beginning and at the end of each of the first
/// four ramps.
#[test_case::test_case(0x8, [(0, 512); 4]; "falling")]
#[test_case::test_case(0x9, [(0, 512), (512, 512), (512, 512), (512, 512)]; "falling and low")]
#[test_case::test_case(0xA, [(0, 512), (512, 0), (0, 512), (512, 0)]; "falling and rising")]
#[test_case::test_case(0xB, [(0, 512), (0, 0), (0, 0), (0, 0)]; "falling and high")]
#[test_case::test_case(0xC, [(512, 0); 4]; "rising")]
#[test_case::test_case(0xD, [(512, 0), (0, 0), (0, 0), (0, 0)]; "rising and high")]
#[test_case::test_case(0xE, [(512, 0), (0, 512), (512, 0), (0, 512)]; "rising and falling")]
#[test_case::test_case(0xF, [(512, 0), (512, 512), (512, 512), (512, 512)]; "rising and low")]
fn ssg_type_shapes(shape: u8, ramps: [(i32, i32); 4]) {
    // At a rate of 48, a ramp takes 128 changes.
    let mut chip =
        sounding_voice(&[(register::SUSTAIN + SLOT_4, 24), (register::SSG_TYPE + SLOT_4, shape)]);
    let is_near = |chip: &Ym2203, expected: i32| (level(chip).min(512) - expected).abs() < 32;
    for (first, last) in ramps {
        run(&mut chip, 4 * CHANGE);
        assert!(is_near(&chip, first));
        run(&mut chip, 120 * CHANGE);
        assert!(is_near(&chip, last));
        run(&mut chip, 4 * CHANGE);
    }
}

/// In the CSM mode, every overflow of timer A turns the keys of channel 3 on (p. 18), and off again. The total level is
/// the one at which the envelopes begin, so a change only takes effect with the next key (p. 23).
#[test]
fn csm() {
    let total_level = register::TOTAL_LEVEL + SLOT_4 + 2;
    // The period of timer A is 1024 - (0xF0 << 2) = 64 samples.
    let mut chip = voice(&[
        (0x24, 0xF0),
        (register::SUSTAIN_LEVEL_RELEASE + SLOT_4 + 2, 12),
        (total_level, 30),
        (register::MODE, 0x81),
    ]);
    // Returns the number of samples until the next key and the level at which it begins.
    let next_key = |chip: &mut Ym2203| {
        let mut samples = 0;
        let mut previous = level(chip);
        while level(chip) >= previous {
            previous = level(chip);
            run(chip, SAMPLE);
            samples += 1;
        }
        (samples, level(chip))
    };
    // The start of the timer turns the keys on as well, as in the model of nukeykt, long before the first overflow.
    run(&mut chip, 32 * SAMPLE);
    assert!((8 * 30..8 * 40).contains(&level(&chip)));
    next_key(&mut chip);
    assert_eq!((64, 8 * 30), next_key(&mut chip));
    write(&mut chip, total_level, 20);
    assert_eq!((64 - 2 * WRITE_TIME / SAMPLE, 8 * 20), next_key(&mut chip));
    assert_eq!((64, 8 * 20), next_key(&mut chip));
}
