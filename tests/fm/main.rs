//! Tests of the YM2203 through its pins. Page numbers refer to the manual (Yamaha, "OPN YM2203 アプリケーションマニュアル",
//! August 1991), unless another document is given.

mod bus;
mod converter;
mod ssg;
mod timers;

use hacchi::fm::Ym2203;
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
fn random_program() -> Vec<Step> {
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
            let is_reset = next(100) == 0;
            let periods = if is_reset { 72 + next(200) } else { 1 + next(4) };
            program.push(Step { access, is_reset, periods: periods.into() });
            let periods = 1 << next(12);
            program.push(Step { access: Access::default(), is_reset: false, periods });
        }
    }
    program
}

/// Returns a chip after a reset that is long enough for the model of nukeykt to clear every register as well.
fn silent_chip() -> Ym2203 {
    let mut chip = Ym2203::default();
    chip.set_reset(true);
    run(&mut chip, 144);
    chip.set_reset(false);
    run(&mut chip, 288);
    chip
}

/// The outputs change at the same times as in the model of nukeykt, from whose outputs this checksum was calculated.
#[test]
fn model() {
    let mut chip = silent_chip();
    let outputs = |chip: &Ym2203| {
        // The lowest volume of the model is silent.
        (chip.irq(), chip.analog_outputs().map(|voltage| voltage.max(0.005)))
    };
    let mut previous_outputs = outputs(&chip);
    let mut checksum = 0u64;
    let mut add = |value: u64| checksum = (checksum ^ value).wrapping_mul(0x100_0000_01B3);
    let mut time = 0;
    for step in random_program() {
        chip.set_bus(step.access);
        chip.set_reset(step.is_reset);
        let end = time + step.periods;
        while time < end {
            time += chip.run(end - time);
            let outputs = outputs(&chip);
            if outputs != previous_outputs {
                let (irq, voltages) = outputs;
                add(time << 16 | u64::from(irq) << 13);
                for (voltage, previous_voltage) in voltages.iter().zip(&previous_outputs.1) {
                    // The model has other voltages, so only the direction of the change counts.
                    add(voltage.total_cmp(previous_voltage) as u64);
                }
                previous_outputs = outputs;
            }
        }
    }
    assert_eq!(0x15D9_8B4E_764B_5826, checksum);
}

/// A chip that runs for a long time at once ends up in the same state as one that runs for a period at a time, and
/// stops whenever an output changes.
#[test]
fn run_lengths() {
    let mut single = silent_chip();
    let mut whole = single.clone();
    for step in random_program() {
        for chip in [&mut single, &mut whole] {
            chip.set_bus(step.access);
            chip.set_reset(step.is_reset);
        }
        let outputs = |chip: &Ym2203| (chip.irq(), chip.analog_outputs());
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
    let program = random_program();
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
