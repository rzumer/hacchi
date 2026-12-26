//! Tests of the YM2203 through its pins. Page numbers refer to the manual (Yamaha, "OPN YM2203 アプリケーションマニュアル",
//! August 1991), unless another document is given.

mod bus;
mod converter;
mod envelope;
mod ssg;
mod synthesizer;
mod timers;

use hacchi::fm::{Ym2203, Ym3014};
use hacchi::ppi::Access;

const ADDRESS: u8 = 0;
const DATA: u8 = 1;

/// A division of the clock, with the addresses that select it (table 3-3, p. 20).
struct Prescaler {
    addresses: &'static [u8],
    /// The periods of φM in a period of the internal clock and in one of the clock of the SSG.
    fm: u64,
    ssg: u64,
}

const PRESCALERS: [Prescaler; 3] = [
    Prescaler { addresses: &[0x2D], fm: 6, ssg: 4 },
    Prescaler { addresses: &[0x2D, 0x2E], fm: 3, ssg: 2 },
    Prescaler { addresses: &[0x2F], fm: 2, ssg: 1 },
];

/// Returns a chip that was reset for as long as the data sheet demands (p. 9), then set to a division of the clock.
fn chip(prescaler: &Prescaler) -> Ym2203 {
    let mut chip = Ym2203::default();
    chip.set_reset(true);
    run(&mut chip, 72);
    chip.set_reset(false);
    run(&mut chip, 24);
    for &address in prescaler.addresses {
        write_byte(&mut chip, ADDRESS, address);
    }
    chip
}

fn run(chip: &mut Ym2203, periods: u64) {
    let mut remaining = periods;
    while remaining > 0 {
        remaining -= chip.run(remaining);
    }
}

/// The duration of [`write_byte`], which is long enough for any division of the clock (tables 2-4 and 2-5, p. 9).
const WRITE_TIME: u64 = 96;

fn write_byte(chip: &mut Ym2203, address: u8, data: u8) {
    chip.set_bus(Access { address, data, is_read: false, is_write: true });
    run(chip, 2);
    chip.set_bus(Access::default());
    run(chip, WRITE_TIME - 2);
}

fn write(chip: &mut Ym2203, register: u8, data: u8) {
    write_byte(chip, ADDRESS, register);
    write_byte(chip, DATA, data);
}

/// Writes to a register without waiting for the write to take effect.
fn begin_write(chip: &mut Ym2203, register: u8, data: u8) {
    write_byte(chip, ADDRESS, register);
    chip.set_bus(Access { address: DATA, data, is_read: false, is_write: true });
    run(chip, 2);
    chip.set_bus(Access::default());
}

/// The registers of the FM part. From 30 on, this is the first one of each kind, which belongs to slot 1 of channel 1.
/// The next two are those of channels 2 and 3.
mod register {
    pub const MODE: u8 = 0x27;
    /// The keys of slots 1 to 4, from bit 4 on, and their channel, in bits 0 and 1.
    pub const KEYS: u8 = 0x28;
    pub const DETUNE_MULTIPLE: u8 = 0x30;
    pub const TOTAL_LEVEL: u8 = 0x40;
    pub const KEY_SCALE_ATTACK: u8 = 0x50;
    pub const DECAY: u8 = 0x60;
    pub const SUSTAIN: u8 = 0x70;
    pub const SUSTAIN_LEVEL_RELEASE: u8 = 0x80;
    pub const SSG_TYPE: u8 = 0x90;
    pub const FREQUENCY: u8 = 0xA0;
    pub const FREQUENCY_UPPER: u8 = 0xA4;
    pub const FEEDBACK_ALGORITHM: u8 = 0xB0;
}

/// The distances of the registers of slots 1 to 4 from the first one (table 3-6-a, p. 21).
const SLOTS: [u8; 4] = [0x0, 0x8, 0x4, 0xC];

/// The duration of a sample with a division of 2, in periods of φM. The tables of the manual for the FM part are for
/// this division and 1.2 MHz, at which a sample takes 20 µs.
const SAMPLE: u64 = 12 * 2;

/// Returns a chip with a division of 2 whose slots reach their maximum at once when their key is on, and stay there,
/// unless the given registers change this. The registers that it does not write are 0, so slots 1 to 4 modulate each
/// other in a chain (algorithm 0), and a frequency of 0 keeps their phases at 0. The first three shift the phase of
/// slot 4 to the lowest point of its wave.
fn voice(registers: &[(u8, u8)]) -> Ym2203 {
    let mut chip = chip(&PRESCALERS[2]);
    // This turns the tones and the noise of the SSG off.
    write(&mut chip, 0x07, 0x3F);
    for register in 0x0..0xF {
        write(&mut chip, register::KEY_SCALE_ATTACK + register, 0x1F);
    }
    for &(register, data) in registers {
        write(&mut chip, register, data);
    }
    chip
}

/// The output of a slot at its maximum.
const MAXIMUM: f64 = 8168.0;

/// Returns the sum of the outputs of the slots, from -32768 to 32767, as precisely as the converter gets it.
fn output(chip: &Ym2203) -> f64 {
    Ym3014::new(4.0 * 32768.0).output(chip.fm_output()).into()
}

/// Reads the status or data at the beginning of a read cycle, without letting time pass.
fn read(chip: &mut Ym2203, address: u8) -> u8 {
    chip.set_bus(Access { address, data: 0, is_read: true, is_write: false });
    let data = chip.read().unwrap();
    chip.set_bus(Access::default());
    data
}

/// The levels of the inputs of a chip, and how long they last in periods of φM.
struct Step {
    access: Access,
    is_reset: bool,
    periods: u64,
}

/// Returns steps that write random data to every register of the FM part, then to random registers. Many of them are
/// shorter than the manual allows (tables 2-4 and 2-5, p. 9).
fn random_program(has_resets: bool) -> Vec<Step> {
    let mut random = 1u32;
    let mut next = |limit: u32| {
        random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (random >> 16) % limit
    };
    let mut program = vec![];
    for i in 0..3000 {
        let register = match next(20) {
            _ if i < 0x87 => 0x30 + i,
            0..=4 => 0x28,
            5..=7 => 0x27,
            8 => 0x24 + next(3),
            9 => 0x2D + next(3),
            10..=12 => next(0x0E),
            _ => 0x30 + next(0x87),
        };
        let data = next(0x100)
            | match register {
                // The timers overflow often.
                0x24 | 0x26 => 0xF0,
                // The sums of the channels have no more than 16 bits.
                0x40..=0x4F => 0x10,
                _ => 0,
            };
        // An address write takes data that follows it too soon, and 21 is the address of the register for tests.
        let data = if data == 0x21 { 0 } else { data };
        for (address, data) in [(ADDRESS, register), (DATA, data)] {
            let access = Access { address, data: data as u8, is_read: false, is_write: true };
            let is_reset = has_resets && next(100) == 0;
            let periods = if is_reset { 72 + next(200) } else { 2 + next(4) };
            program.push(Step { access, is_reset, periods: periods.into() });
            let periods = 1 << next(12);
            program.push(Step { access: Access::default(), is_reset: false, periods });
        }
    }
    program
}

/// Returns a chip after a reset that is long enough to silence the model of nukeykt as well.
fn silent_chip() -> Ym2203 {
    let mut chip = Ym2203::default();
    chip.set_reset(true);
    run(&mut chip, 144);
    chip.set_reset(false);
    run(&mut chip, 288);
    chip
}

/// The outputs change at the same times and to the same values as in the model of nukeykt, from whose outputs these
/// checksums were calculated. The one with resets leaves out the words of the FM part, since the model can keep levels
/// of the envelopes over a reset.
#[test_case::test_case(false, 0x22A9_9C5C_3BBE_D5F8; "without resets")]
#[test_case::test_case(true, 0x2641_A526_0576_6A27; "with resets")]
fn model(has_resets: bool, expected: u64) {
    let mut chip = silent_chip();
    let outputs = |chip: &Ym2203| {
        let word = if has_resets { 0 } else { chip.fm_output() };
        // The lowest volume of the model is silent.
        let voltages = chip.analog_outputs().map(|voltage| voltage.max(0.005));
        (chip.irq(), word, voltages)
    };
    let mut previous_outputs = outputs(&chip);
    let mut checksum = 0u64;
    let mut add = |value: u64| checksum = (checksum ^ value).wrapping_mul(0x100_0000_01B3);
    let mut time = 0;
    for step in random_program(has_resets) {
        chip.set_bus(step.access);
        chip.set_reset(step.is_reset);
        let end = time + step.periods;
        while time < end {
            time += chip.run(end - time);
            let outputs = outputs(&chip);
            if outputs != previous_outputs {
                let (irq, word, voltages) = outputs;
                add(time << 16 | u64::from(irq) << 13 | u64::from(word));
                for (voltage, previous_voltage) in voltages.iter().zip(&previous_outputs.2) {
                    // The model has other voltages, so only the direction of the change counts.
                    add(voltage.total_cmp(previous_voltage) as u64);
                }
                previous_outputs = outputs;
            }
        }
    }
    assert_eq!(expected, checksum);
}

/// A chip that runs for a long time at once ends up in the same state as one that runs for a period at a time, and
/// stops whenever an output changes.
#[test]
fn run_lengths() {
    let mut single = silent_chip();
    let mut whole = single.clone();
    // Resets that are much shorter than the data sheet allows (p. 9) have to work as well.
    let idle = |is_reset, periods| Step { access: Access::default(), is_reset, periods };
    let short_resets = (0..50).flat_map(|i| [idle(true, 1 + i % 5), idle(false, 100 + i)]);
    for step in random_program(true).into_iter().chain(short_resets) {
        for chip in [&mut single, &mut whole] {
            chip.set_bus(step.access);
            chip.set_reset(step.is_reset);
        }
        let outputs = |chip: &Ym2203| (chip.irq(), chip.analog_outputs(), chip.fm_output());
        let mut time = 0;
        for period in 1..=step.periods {
            let previous_outputs = outputs(&single);
            single.run(1);
            if outputs(&single) != previous_outputs || period == step.periods {
                time += whole.run(step.periods - time);
                assert_eq!(period, time);
            }
        }
        assert_eq!(format!("{single:?}"), format!("{whole:?}"));
    }
}

/// A chip whose state is restored goes on like the original one.
#[cfg(feature = "state")]
#[test]
fn state() {
    let mut chip = silent_chip();
    let program = random_program(true);
    let (before, after) = program.split_at(program.len() / 2);
    let run_steps = |chip: &mut Ym2203, steps: &[Step]| {
        for step in steps {
            chip.set_bus(step.access);
            chip.set_reset(step.is_reset);
            run(chip, step.periods);
        }
    };
    run_steps(&mut chip, before);
    let mut other: Ym2203 = serde_json::from_str(&serde_json::to_string(&chip).unwrap()).unwrap();
    assert_eq!(format!("{chip:?}"), format!("{other:?}"));
    for chip in [&mut chip, &mut other] {
        run_steps(chip, after);
    }
    assert_eq!(format!("{chip:?}"), format!("{other:?}"));
}
