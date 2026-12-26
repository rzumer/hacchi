//! Tests of the timers and of the interrupt request.

use super::{begin_write, chip, read, run, write, write_byte};
use super::{ADDRESS, DATA, PRESCALERS, WRITE_TIME};
use hacchi::fm::Ym2203;

const TIMER_A_UPPER: u8 = 0x24;
const TIMER_A_LOWER: u8 = 0x25;
const TIMER_B: u8 = 0x26;
const CONTROL: u8 = 0x27;

/// Runs the chip until it requests an interrupt, and returns how long this takes.
fn time_to_interrupt(chip: &mut Ym2203) -> u64 {
    let mut time = 0;
    while !chip.irq() {
        time += chip.run(1 << 20);
    }
    time
}

/// Timer A overflows every 12 * (1024 - NA) internal clocks, which is 20.48 ms at most at 600 kHz (p. 16), and timer B
/// every 192 * (256 - NB), from 0.32 to 81.92 ms (p. 17).
#[test_case::test_case(0x05, [0, 0, 0], 12_288; "longest period of timer A")]
#[test_case::test_case(0x05, [0xC0, 0x03, 0], 3036; "period of timer A")]
#[test_case::test_case(0x0A, [0, 0, 0], 49_152; "longest period of timer B")]
#[test_case::test_case(0x0A, [0, 0, 0xFF], 192; "shortest period of timer B")]
fn periods(control: u8, [upper_a, lower_a, b]: [u8; 3], clocks: u64) {
    for prescaler in &PRESCALERS {
        let mut chip = chip(prescaler);
        write(&mut chip, TIMER_A_UPPER, upper_a);
        write(&mut chip, TIMER_A_LOWER, lower_a);
        write(&mut chip, TIMER_B, b);
        write(&mut chip, CONTROL, control);
        time_to_interrupt(&mut chip);

        // The timer goes on while software resets its flag.
        write_byte(&mut chip, DATA, 0x30 | control);
        assert!(!chip.irq());
        assert_eq!(clocks * prescaler.fm, WRITE_TIME + time_to_interrupt(&mut chip));
    }
}

/// The divider by 16 of timer B runs even if the timer does not, so its first period is up to 15 samples shorter than
/// the others, according to the model of nukeykt.
#[test]
fn first_period() {
    let sample = 12 * PRESCALERS[0].fm;
    let mut periods: Vec<_> = (0..16)
        .map(|samples| {
            let first_interrupt = |control: u8| {
                let mut chip = chip(&PRESCALERS[0]);
                write(&mut chip, TIMER_A_UPPER, 0xFF);
                write(&mut chip, TIMER_A_LOWER, 0x03);
                write(&mut chip, TIMER_B, 0xFF);
                run(&mut chip, samples * sample);
                begin_write(&mut chip, CONTROL, control);
                time_to_interrupt(&mut chip)
            };
            // Timer A starts at the same time, and overflows after a sample.
            first_interrupt(0x0A) - first_interrupt(0x05) + sample
        })
        .collect();
    periods.sort();
    // Timer B sets its flag an internal clock later than timer A.
    assert!(periods.into_iter().eq((1..=16).map(|samples| samples * sample + PRESCALERS[0].fm)));
}

/// A timer sets its flag if its enable bit is set (D2 and D3 of register 27, pp. 17-18). The flags keep IRQ active
/// until software resets them (D4 and D5), which does not last (p. 18).
#[test]
fn flags() {
    let mut chip = chip(&PRESCALERS[0]);
    write(&mut chip, TIMER_A_UPPER, 0xFF);
    write(&mut chip, TIMER_B, 0xFF);
    write_byte(&mut chip, ADDRESS, CONTROL);
    let mut control = |data: u8| {
        write_byte(&mut chip, DATA, data);
        // Both timers overflow within 32 samples.
        run(&mut chip, 32 * 72);
        let flags = read(&mut chip, ADDRESS) & 0b11;
        assert_eq!(flags != 0, chip.irq());
        flags
    };
    assert_eq!(0b00, control(0x03));
    assert_eq!(0b01, control(0x07));
    assert_eq!(0b11, control(0x0B));
    assert_eq!(0b11, control(0x00));
    assert_eq!(0b10, control(0x10));
    assert_eq!(0b00, control(0x20));
    assert_eq!(0b11, control(0x3F));
}

/// The board does not have to look at IRQ before the time that the chip gives, and only a few times until it changes,
/// even if it begins as soon as software has started a timer.
#[test_case::test_case(0x05; "timer A")]
#[test_case::test_case(0x0A; "timer B")]
#[test_case::test_case(0x0F; "both timers")]
fn time_to_irq(control: u8) {
    for prescaler in &PRESCALERS {
        let mut chip = chip(prescaler);
        assert_eq!(None, chip.time_to_irq());
        write(&mut chip, TIMER_A_UPPER, 0x40);
        write(&mut chip, TIMER_B, 0xD0);
        begin_write(&mut chip, CONTROL, control);

        let mut looks = 0;
        while let Some(time) = chip.time_to_irq() {
            run(&mut chip, time - 1);
            assert!(!chip.irq());
            run(&mut chip, 1);
            looks += 1;
        }
        assert!(chip.irq());
        assert!(looks < 200, "IRQ had to be looked at {looks} times");
    }
}
