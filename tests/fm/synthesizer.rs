//! Tests of the frequencies and the connections of the slots of the FM part, and of its output.

use super::{begin_write, output, register, run, voice, write, MAXIMUM, SAMPLE, SLOTS};
use hacchi::fm::Ym2203;
use std::f64::consts::PI;

/// The algorithm in which every slot is a carrier.
const PARALLEL: u8 = 7;

/// Runs the chip until its output changes its sign. Returns the number of samples that this takes.
fn half_period(chip: &mut Ym2203) -> usize {
    let is_positive = output(chip) > 0.0;
    let mut is_over = || {
        run(chip, SAMPLE);
        (output(chip) > 0.0) != is_positive
    };
    1 + (0..).position(|_| is_over()).unwrap()
}

/// An F-number of 1153 and a block of 4 give an A4 of 440 Hz at 50,000 samples per second, with an error of -0.65 cents
/// (p. 34).
#[test]
fn frequency() {
    let [upper, lower] = 1153u16.to_be_bytes();
    let mut chip = voice(&[
        (register::DETUNE_MULTIPLE, 1),
        (register::FEEDBACK_ALGORITHM, PARALLEL),
        (register::FREQUENCY_UPPER, 4 << 3 | upper),
        (register::FREQUENCY, lower),
    ]);
    begin_write(&mut chip, register::KEYS, 0x10);
    chip.run(1 << 20);
    let samples: usize = (0..200).map(|_| half_period(&mut chip)).sum();
    let frequency = 50_000.0 / (samples as f64 / 100.0);
    let cents = 1200.0 * (frequency / 440.0).log2();
    assert!((cents + 0.65).abs() < 0.2, "{cents} cents");
}

/// The multiples of table 3-4 (p. 21).
#[test]
fn multiples() {
    for multiple in 0..16 {
        let mut chip = voice(&[
            (register::DETUNE_MULTIPLE, multiple),
            (register::FEEDBACK_ALGORITHM, PARALLEL),
            (register::FREQUENCY_UPPER, 1 << 3 | 0x4),
            (register::FREQUENCY, 0),
        ]);
        begin_write(&mut chip, register::KEYS, 0x10);
        chip.run(1 << 20);
        // An F-number of 400 in block 1 gives a period of 1024 samples.
        let factor = if multiple == 0 { 0.5 } else { f64::from(multiple) };
        assert_eq!((512.0 / factor).ceil() as usize, half_period(&mut chip));
    }
}

/// The detune of table 3-5 (p. 22), in thousandths of a hertz, for settings 1 to 3 and for the 32 key codes. The upper
/// bit of a setting is the sign. The table has misprints at key codes 14, 16, 18, and 25 to 30, which are corrected
/// here.
#[test_case::test_case(1, [
    0, 0, 0, 0, 48, 48, 48, 48, 48, 48, 48, 48, 95, 95, 95, 95, 95, 143, 143, 143, 191, 191, 191,
    238, 238, 286, 286, 334, 381, 381, 381, 381,
])]
#[test_case::test_case(2, [
    48, 48, 48, 48, 95, 95, 95, 95, 95, 143, 143, 143, 191, 191, 191, 238, 238, 286, 286, 334, 381,
    381, 429, 477, 525, 572, 620, 668, 763, 763, 763, 763,
])]
#[test_case::test_case(3, [
    95, 95, 95, 95, 95, 143, 143, 143, 191, 191, 191, 238, 238, 286, 286, 334, 381, 381, 429, 477,
    525, 572, 620, 668, 763, 811, 906, 954, 1049, 1049, 1049, 1049,
])]
fn detune(setting: u8, frequencies: [u16; 32]) {
    let voice = |detune: u8, multiple: u8, block: u8, number: u16| {
        let [upper, lower] = number.to_be_bytes();
        let mut chip = voice(&[
            (register::DETUNE_MULTIPLE, detune << 4 | multiple),
            (register::FEEDBACK_ALGORITHM, PARALLEL),
            (register::FREQUENCY_UPPER, block << 3 | upper),
            (register::FREQUENCY, lower),
        ]);
        begin_write(&mut chip, register::KEYS, 0x10);
        chip.run(1 << 20);
        chip
    };
    // The words of a slow wave, whose phase advances by 1/1024 of a period per sample.
    let mut chip = voice(0, 2, 0, 0x400);
    let mut word = || {
        let word = chip.fm_output();
        run(&mut chip, SAMPLE);
        word
    };
    let wave: Vec<_> = (0..1024).map(|_| word()).collect();

    for (key_code, frequency) in (0u8..).zip(frequencies) {
        let (block, note) = (key_code >> 2, key_code & 0b11);
        // Each note begins at one of these F-numbers, except for note 0, which ends at 37F (p. 36).
        let number = [0x300, 0x380, 0x400, 0x480][usize::from(note)];
        // Without detune, a multiple of 8 brings the phase back to 0 after this number of samples.
        let samples = 2048 >> block.min(3);
        // The phase has 20 bits, so the detune has steps of 50 kHz / 2^20.
        let detune = (f64::from(frequency) / 1000.0 / (50_000.0 / 1_048_576.0)).round() as usize;
        let phase = samples * 8 * detune / 1024;
        for (setting, phase) in [(setting, phase), (4 | setting, (1024 - phase) % 1024)] {
            let mut chip = voice(setting, 8, block, number);
            run(&mut chip, samples as u64 * SAMPLE);
            assert_eq!(wave[phase], chip.fm_output(), "key code {key_code}, setting {setting}");
        }
    }
}

/// The upper byte of a frequency only takes effect once the lower one is written (p. 30).
#[test]
fn frequency_order() {
    let mut chip = voice(&[
        (register::DETUNE_MULTIPLE, 1),
        (register::FEEDBACK_ALGORITHM, PARALLEL),
        (register::FREQUENCY_UPPER, 1 << 3 | 0x4),
        (register::FREQUENCY, 0),
        (register::FREQUENCY_UPPER, 3 << 3 | 0x4),
    ]);
    begin_write(&mut chip, register::KEYS, 0x10);
    chip.run(1 << 20);
    assert_eq!(512, half_period(&mut chip));
    write(&mut chip, register::FREQUENCY, 0);
    half_period(&mut chip);
    assert_eq!(128, half_period(&mut chip));
}

/// The slots of channel 3 take their frequencies from registers A9, AA, A8 and A2 in the modes for sound effects and
/// for CSM, and all from A2 in the normal mode (table 3-1, p. 18, and p. 31).
#[test_case::test_case(0x00, [512, 512, 512, 512]; "normal")]
#[test_case::test_case(0x40, [128, 64, 256, 512]; "sound effects")]
#[test_case::test_case(0x80, [128, 64, 256, 512]; "csm")]
fn slot_frequencies(mode: u8, half_periods: [usize; 4]) {
    for (slot, expected) in half_periods.into_iter().enumerate() {
        let mut chip =
            voice(&[(register::MODE, mode), (register::FEEDBACK_ALGORITHM + 2, PARALLEL)]);
        for (block, register) in (1..).zip([0xA2, 0xA8, 0xA9, 0xAA]) {
            write(&mut chip, register + 4, block << 3 | 0x4);
            write(&mut chip, register, 0);
        }
        for slot in SLOTS {
            write(&mut chip, register::DETUNE_MULTIPLE + 2 + slot, 1);
        }
        begin_write(&mut chip, register::KEYS, 0x10 << slot | 2);
        chip.run(1 << 20);
        assert_eq!(expected, half_period(&mut chip));
    }
}

/// The connections of the slots in the 8 algorithms (figure 3-2, p. 33), as the slots that modulate slots 1 to 4 and as
/// the carriers.
#[test_case::test_case(0, [&[], &[1], &[2], &[3]], &[4])]
#[test_case::test_case(1, [&[], &[], &[1, 2], &[3]], &[4])]
#[test_case::test_case(2, [&[], &[], &[2], &[1, 3]], &[4])]
#[test_case::test_case(3, [&[], &[1], &[], &[2, 3]], &[4])]
#[test_case::test_case(4, [&[], &[1], &[], &[3]], &[2, 4])]
#[test_case::test_case(5, [&[], &[1], &[1], &[1]], &[2, 3, 4])]
#[test_case::test_case(6, [&[], &[1], &[], &[]], &[2, 3, 4])]
#[test_case::test_case(7, [&[], &[], &[], &[]], &[1, 2, 3, 4])]
fn algorithms(algorithm: u8, modulators: [&[usize]; 4], carriers: &[usize]) {
    // A total level of 24 dB divides the outputs by 16. A slot then shifts the phase of another one by up to π/2, since
    // this is 8π at 0 dB in the model of nukeykt.
    let mut chip = voice(&[
        (register::FEEDBACK_ALGORITHM, algorithm),
        (register::FREQUENCY_UPPER, 0),
        (register::FREQUENCY, 0xFF),
    ]);
    for (slot, multiple) in SLOTS.into_iter().zip(1..) {
        write(&mut chip, register::DETUNE_MULTIPLE + slot, multiple);
        write(&mut chip, register::TOTAL_LEVEL + slot, 32);
    }
    begin_write(&mut chip, register::KEYS, 0xF0);
    chip.run(1 << 20);
    for sample in 0..4096 {
        let phase = 2.0 * PI * f64::from(sample * (0xFF >> 1)) / 1_048_576.0;
        let mut outputs = [0.0; 5];
        for slot in 1..=4 {
            let modulation: f64 = modulators[slot - 1].iter().map(|&slot| outputs[slot]).sum();
            outputs[slot] = (slot as f64 * phase + PI / 2.0 * modulation).sin();
        }
        let expected: f64 = carriers.iter().map(|&slot| outputs[slot]).sum();
        let sum = output(&chip) / (MAXIMUM / 16.0);
        assert!((sum - expected).abs() < 0.06, "{sum} instead of {expected} at {sample}");
        run(&mut chip, SAMPLE);
    }
}

/// Slot 1 shifts its own phase by the average of its last two outputs, by up to π/16 to 4π for a feedback of 1 to 7
/// (table 3-12, p. 32).
#[test]
fn feedback() {
    for feedback in 0..8 {
        let mut chip = voice(&[
            (register::FEEDBACK_ALGORITHM, feedback << 3 | PARALLEL),
            (register::FREQUENCY_UPPER, 1 << 3 | 0x4),
            (register::FREQUENCY, 0),
        ]);
        begin_write(&mut chip, register::KEYS, 0x10);
        chip.run(1 << 20);
        let range = if feedback == 0 { 0.0 } else { PI / 32.0 * f64::from(1 << feedback) };
        let mut outputs = [0.0; 2];
        for sample in 0..2048 {
            // The operator takes the phase in the middle of 1024 steps.
            let phase = 2.0 * PI * (f64::from(sample / 2) + 0.5) / 1024.0;
            let expected = (phase + range * (outputs[0] + outputs[1]) / 2.0).sin();
            outputs = [output(&chip) / MAXIMUM, outputs[0]];
            assert!((outputs[0] - expected).abs() < 0.06, "feedback {feedback}, sample {sample}");
            run(&mut chip, SAMPLE);
        }
    }
}

/// The words for the converter have an exponent in their upper 3 bits, and a mantissa in offset binary in the other 10
/// (figure 3-4-b, p. 39). The sums are those of 1 to 3 channels at their lowest point, then at their highest one.
#[test_case::test_case(3, 0, 7, [0x081, 0x37E]; "24504")]
#[test_case::test_case(2, 0, 6, [0x001, 0x3FE]; "16336")]
#[test_case::test_case(1, 0, 5, [0x001, 0x3FE]; "8168")]
#[test_case::test_case(1, 8, 4, [0x001, 0x3FE]; "4084")]
#[test_case::test_case(1, 16, 3, [0x001, 0x3FE]; "2042")]
#[test_case::test_case(1, 24, 2, [0x001, 0x3FE]; "1021")]
#[test_case::test_case(1, 32, 1, [0x002, 0x3FE]; "510")]
#[test_case::test_case(1, 127, 1, [0x200, 0x200]; "0")]
fn words(channels: u8, total_level: u8, exponent: u16, mantissas: [u16; 2]) {
    // A lower output of slot 3 shifts the phase of slot 4 by 1/4 of a period instead of 3/4.
    for (slot_3_level, mantissa) in [0, 31].into_iter().zip(mantissas) {
        let mut chip = voice(&[]);
        for channel in 0..channels {
            write(&mut chip, register::TOTAL_LEVEL + SLOTS[2] + channel, slot_3_level);
            write(&mut chip, register::TOTAL_LEVEL + SLOTS[3] + channel, total_level);
            write(&mut chip, register::KEYS, 0xF0 | channel);
        }
        run(&mut chip, 8 * SAMPLE);
        assert_eq!(exponent << 10 | mantissa, chip.fm_output());
    }
}

/// A sum of more than 16 bits is clipped to the nearest limit. The channels are in phase, but for a few samples.
#[test]
fn clipping() {
    let mut chip = voice(&[]);
    for channel in 0..3 {
        write(&mut chip, register::FEEDBACK_ALGORITHM + channel, PARALLEL);
        // This gives a period of 2048 samples.
        write(&mut chip, register::FREQUENCY_UPPER + channel, 1 << 3 | 0x4);
        write(&mut chip, register::FREQUENCY + channel, 0);
    }
    for channel in 0..3 {
        write(&mut chip, register::KEYS, 0xF0 | channel);
    }
    run(&mut chip, 512 * SAMPLE);
    assert_eq!(0x1FFF, chip.fm_output());
    run(&mut chip, 1024 * SAMPLE);
    assert_eq!(0x1C00, chip.fm_output());
}

/// The first word after a reset is the lowest one, and the second one is that of the sum that the reset interrupts, as
/// in the model of nukeykt. This counts on how many of the 12 clocks of a sample a reset leaves a slot in this sum. A
/// carrier is in it if the reset begins after its clock and before the one that completes the sum. On its clock itself,
/// a slot is in it with algorithms 4 to 7, whether it is a carrier or not.
#[test_case::test_case(0, 0x80, 6; "slot 4 in algorithm 0")]
#[test_case::test_case(4, 0x80, 7; "slot 4 in algorithm 4")]
#[test_case::test_case(7, 0x10, 4; "slot 1 in algorithm 7")]
#[test_case::test_case(4, 0x10, 1; "slot 1 in algorithm 4")]
#[test_case::test_case(3, 0x10, 0; "slot 1 in algorithm 3")]
fn reset(algorithm: u8, key: u8, clocks: usize) {
    // A quarter of the period of 2048 samples brings the slot to its maximum.
    let mut chip = voice(&[
        (register::FEEDBACK_ALGORITHM, algorithm),
        (register::FREQUENCY_UPPER, 1 << 3 | 0x4),
        (register::FREQUENCY, 0),
        (register::KEYS, key),
    ]);
    run(&mut chip, 512 * SAMPLE);
    let second_words = (0..12).map(|clock| {
        let mut chip = chip.clone();
        run(&mut chip, clock * SAMPLE / 12);
        chip.set_reset(true);
        run(&mut chip, 72);
        chip.set_reset(false);
        // A reset also selects a division of 6, with which a sample takes 72 periods.
        run(&mut chip, 72);
        let mut next_word = || {
            run(&mut chip, 72);
            chip.fm_output()
        };
        let [first, second, third] = [next_word(), next_word(), next_word()];
        assert_eq!([0x1C00, 0x0600], [first, third]);
        second
    });
    let words: Vec<_> = second_words.filter(|&word| word != 0x0600).collect();
    // This is the word of 8168, the maximum of a slot.
    assert_eq!(vec![5 << 10 | 0x3FE; clocks], words);
}
