//! Tests of the calendar clock through its pins, based on the documents listed by the module.

use hacchi::calendar::{Inputs, Time, Upd1990};

/// The number of oscillator periods in a second.
const SECOND: usize = 32768;
/// The number of oscillator periods between the steps of the time counter in test mode (1024 Hz).
const TEST_STEP: usize = 32;

/// Commands.
const HOLD: u8 = 0;
const SHIFT: u8 = 1;
const TIME_SET: u8 = 2;
const TIME_READ: u8 = 3;
const TP_64_HZ: u8 = 4;
const TP_256_HZ: u8 = 5;
const TP_2048_HZ: u8 = 6;
const TEST: u8 = 7;

/// The levels of input pins that are selected and enabled, but otherwise inactive.
const INPUTS: Inputs = Inputs {
    command: 0,
    strobe: false,
    clock: false,
    data: false,
    chip_select: true,
    output_enable: true,
};

fn time(month: u8, date: u8, day_of_week: u8, hour: u8, minute: u8, second: u8) -> Time {
    Time { second, minute, hour, date, day_of_week, month }
}

/// Returns a chip that left the test mode in which it is powered on, as software makes it do first.
fn chip_with_time(time: Time) -> Upd1990 {
    let mut chip = Upd1990::default();
    for strobe in [false, true, false] {
        chip.set_inputs(Inputs { command: TP_64_HZ, strobe, ..INPUTS });
    }
    chip.set_inputs(INPUTS);
    chip.set_time(time);
    chip
}

fn run(chip: &mut Upd1990, periods: usize) {
    for _ in 0..periods {
        chip.tick();
    }
}

/// Latches a command with the given inputs, then waits for it to take effect.
fn strobe_with(chip: &mut Upd1990, command: u8, inputs: Inputs) {
    chip.set_inputs(Inputs { command, ..inputs });
    chip.set_inputs(Inputs { command, strobe: true, ..inputs });
    chip.set_inputs(Inputs { command, ..inputs });
    chip.tick();
}

fn strobe(chip: &mut Upd1990, command: u8) {
    strobe_with(chip, command, INPUTS);
}

/// Latches a command between two periods of the oscillator.
fn strobe_at_once(chip: &mut Upd1990, command: u8) {
    chip.set_inputs(Inputs { command, strobe: true, ..INPUTS });
    chip.set_inputs(Inputs { command, ..INPUTS });
}

/// Shifts a bit in, and returns the one that was presented before the clock edge.
fn shift_bit(chip: &mut Upd1990, data: bool) -> bool {
    chip.set_inputs(Inputs { data, ..INPUTS });
    let output = chip.data_out();
    chip.set_inputs(Inputs { data, clock: true, ..INPUTS });
    chip.set_inputs(Inputs { data, ..INPUTS });
    output
}

/// Shifts 40 bits in from the least significant one, and returns those that were shifted out.
fn shift_register(chip: &mut Upd1990, data: u64) -> u64 {
    (0..40).fold(0, |output, i| output | u64::from(shift_bit(chip, data >> i & 1 != 0)) << i)
}

/// Returns the number of periods between changes of an output, which must be regular.
fn half_period(chip: &mut Upd1990, output: impl Fn(&Upd1990) -> bool) -> usize {
    let mut level = output(chip);
    let mut durations = Vec::new();
    let mut duration = 0;

    while durations.len() < 6 {
        chip.tick();
        duration += 1;
        assert!(duration <= SECOND, "the output is constant");
        if output(chip) != level {
            level = !level;
            durations.push(duration);
            duration = 0;
        }
    }

    // The first duration is incomplete.
    assert!(durations[1..].iter().all(|&d| d == durations[1]), "{durations:?}");
    durations[1]
}

// Data sheet, p. 798, "Data input/output timing diagram", which shifts out November 25 (Saturday),
// 02:23:49 while shifting in July 16 (Sunday), 02:24:35.
#[test]
fn data_timing_diagram() {
    let mut chip = chip_with_time(time(11, 0x25, 6, 0x02, 0x23, 0x49));
    strobe(&mut chip, TIME_READ);
    strobe(&mut chip, SHIFT);

    let mut output = String::new();
    for (index, bit) in "1010110000100100010000000110100000001110".chars().enumerate() {
        output.push(if shift_bit(&mut chip, bit == '1') { '1' } else { '0' });

        // The output changes on the rising edge of CLK.
        if index == 0 {
            assert!(!chip.data_out());
        }
    }
    assert_eq!("1001001011000100010000001010010001101101", output);

    // The least significant bit that was shifted in is now presented.
    assert!(chip.data_out());
    strobe(&mut chip, TIME_SET);
    assert_eq!(time(7, 0x16, 0, 0x02, 0x24, 0x35), chip.time());
}

// Manual, section 1-7: the time counter lacks the bits that are always zero.
#[test]
fn unused_bits() {
    let mut chip = chip_with_time(Time::default());
    strobe(&mut chip, SHIFT);
    assert_eq!(0, shift_register(&mut chip, 0xFF_FFFF_FFFF));
    strobe(&mut chip, TIME_SET);
    assert_eq!(time(0xF, 0x3F, 7, 0x3F, 0x7F, 0x7F), chip.time());
    strobe(&mut chip, TIME_READ);
    strobe(&mut chip, SHIFT);
    assert_eq!(0xF7_3F3F_7F7F, shift_register(&mut chip, 0));

    // This also applies to the time set by the system.
    chip.set_time(time(0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF));
    assert_eq!(time(0xF, 0x3F, 7, 0x3F, 0x7F, 0x7F), chip.time());
}

// Data sheet, "Function specifications": the time uses the 24-hour form.
#[test]
fn carry_between_fields() {
    for (before, after) in [
        (time(1, 1, 0, 0x00, 0x00, 0x09), time(1, 1, 0, 0x00, 0x00, 0x10)),
        (time(1, 1, 0, 0x00, 0x00, 0x59), time(1, 1, 0, 0x00, 0x01, 0x00)),
        (time(1, 1, 0, 0x00, 0x09, 0x59), time(1, 1, 0, 0x00, 0x10, 0x00)),
        (time(1, 1, 0, 0x00, 0x59, 0x59), time(1, 1, 0, 0x01, 0x00, 0x00)),
        (time(1, 1, 0, 0x09, 0x59, 0x59), time(1, 1, 0, 0x10, 0x00, 0x00)),
        (time(1, 1, 0, 0x19, 0x59, 0x59), time(1, 1, 0, 0x20, 0x00, 0x00)),
        (time(1, 1, 0, 0x23, 0x59, 0x59), time(1, 2, 1, 0x00, 0x00, 0x00)),
        (time(1, 9, 5, 0x23, 0x59, 0x59), time(1, 0x10, 6, 0x00, 0x00, 0x00)),
        (time(1, 0x19, 6, 0x23, 0x59, 0x59), time(1, 0x20, 0, 0x00, 0x00, 0x00)),
        (time(12, 0x31, 3, 0x23, 0x59, 0x59), time(1, 1, 4, 0x00, 0x00, 0x00)),
    ] {
        let mut chip = chip_with_time(before);
        run(&mut chip, SECOND - 1);
        assert_eq!(before, chip.time());
        run(&mut chip, 1);
        assert_eq!(after, chip.time());
    }
}

// Data sheet, "Function specifications": "the correction for length of the month is automatically
// performed and leap year is not automatically performed. But it is possible to set calendar
// FEB. 29, and the day after, it will be Mar. 1."
#[test]
fn month_lengths() {
    for (month, last_date) in [
        (1, 0x31),
        (2, 0x28),
        (2, 0x29),
        (3, 0x31),
        (4, 0x30),
        (5, 0x31),
        (6, 0x30),
        (7, 0x31),
        (8, 0x31),
        (9, 0x30),
        (10, 0x31),
        (11, 0x30),
        (12, 0x31),
    ] {
        let mut chip = chip_with_time(time(month, last_date, 0, 0x23, 0x59, 0x59));
        run(&mut chip, SECOND);
        let next_month = month % 12 + 1;
        assert_eq!(time(next_month, 1, 1, 0, 0, 0), chip.time());

        // The day before is not the last one.
        if last_date != 0x29 {
            let previous_date = if last_date == 0x30 { 0x29 } else { last_date - 1 };
            chip.set_time(time(month, previous_date, 6, 0x23, 0x59, 0x59));
            run(&mut chip, SECOND);
            assert_eq!(time(month, last_date, 0, 0, 0, 0), chip.time());
        }
    }
}

// Every second of a day and every day of a year, accelerated by the test mode.
#[test]
fn run_through_day_and_year() {
    let to_digits = |value: usize| (value / 10 * 16 + value % 10) as u8;

    let mut chip = chip_with_time(time(12, 0x31, 6, 0x23, 0x59, 0x59));
    strobe(&mut chip, SHIFT);
    strobe(&mut chip, TEST);
    run(&mut chip, TEST_STEP);
    for second in 0..24 * 60 * 60 {
        let [hour, minute, second] = [second / 3600, second / 60 % 60, second % 60].map(to_digits);
        assert_eq!(time(1, 1, 0, hour, minute, second), chip.time());
        run(&mut chip, TEST_STEP);
    }

    let mut day = 1;
    for (month, length) in [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31].into_iter().enumerate()
    {
        for date in 1..=length {
            let mut expected = time(month as u8 + 1, to_digits(date), (day % 7) as u8, 0, 0, 0);
            if day != 1 {
                assert_eq!(expected, chip.time());
            }
            (expected.hour, expected.minute, expected.second) = (0x23, 0x59, 0x59);
            chip.set_time(expected);
            run(&mut chip, TEST_STEP);
            day += 1;
        }
    }
    assert_eq!(366, day);
    assert_eq!((1, 1), (chip.time().month, chip.time().date));
}

// Manual, section 2-1, "Register hold mode": the shift register cannot be shifted, DATA OUT provides
// a 1 Hz signal with a duty cycle of 50%, and the time counter runs.
#[test]
fn hold_register() {
    let mut chip = chip_with_time(Time::default());
    strobe(&mut chip, SHIFT);
    shift_register(&mut chip, 0x12_3456_7890);
    strobe(&mut chip, HOLD);
    assert_eq!(SECOND / 2, half_period(&mut chip, Upd1990::data_out));

    let second = chip.time().second;
    run(&mut chip, SECOND);
    assert_eq!(second + 1, chip.time().second);

    shift_register(&mut chip, 0xFF_FFFF_FFFF);
    strobe(&mut chip, SHIFT);
    assert_eq!(0x12_3456_7890, shift_register(&mut chip, 0));
}

// Manual, section 2-1, "Register shift mode": the time counter runs.
#[test]
fn keep_time_while_shifting() {
    let mut chip = chip_with_time(Time::default());
    strobe(&mut chip, SHIFT);
    run(&mut chip, 5 * SECOND);
    assert_eq!(5, chip.time().second);
    assert_eq!(0, shift_register(&mut chip, 0));
}

// Manual, section 2-1, "Time set mode": the last 5 stages of the divider are reset and the time
// counter is held, until another command of the same group.
#[test]
fn set_time() {
    for command in [HOLD, SHIFT, TIME_READ] {
        for phase in [0, 1, 511, 1022, 1023, 20000, SECOND - 2] {
            let mut chip = chip_with_time(Time::default());
            strobe(&mut chip, SHIFT);
            shift_register(&mut chip, 0x70_1602_2435);
            run(&mut chip, phase);
            strobe(&mut chip, TIME_SET);

            let expected = time(7, 0x16, 0, 0x02, 0x24, 0x35);
            assert_eq!(expected, chip.time());
            assert!(chip.data_out()); // The least significant bit of the shift register.

            // The shift register cannot be shifted.
            shift_register(&mut chip, 0);
            run(&mut chip, 3 * SECOND);
            assert_eq!(expected, chip.time());

            // Neither commands of the other group nor the system can change that.
            strobe(&mut chip, TP_2048_HZ);
            chip.set_time(Time::default());
            run(&mut chip, 3 * SECOND);
            assert_eq!(expected, chip.time());

            // The first second depends on the phase of the first 10 stages, which keep running.
            strobe(&mut chip, command);
            run(&mut chip, SECOND - SECOND / 32 - 1);
            assert_eq!(0x35, chip.time().second);
            run(&mut chip, SECOND / 32);
            assert_eq!(0x36, chip.time().second);
            run(&mut chip, SECOND);
            assert_eq!(0x37, chip.time().second);
        }
    }
}

// Data sheet, "Timing diagram for setting commands": a command takes effect within 4 µs. The time set
// mode can thus begin and end between two periods of the oscillator, and it still resets the last 5
// stages of the divider.
#[test]
fn brief_time_set() {
    for command in [HOLD, SHIFT, TIME_READ] {
        let mut chip = chip_with_time(Time::default());
        run(&mut chip, SECOND - 1);
        strobe_at_once(&mut chip, TIME_SET);
        strobe_at_once(&mut chip, command);
        run(&mut chip, SECOND - SECOND / 32);
        assert_eq!(0, chip.time().second);
        run(&mut chip, SECOND / 32);
        assert_eq!(1, chip.time().second);
    }
}

// Manual, section 2-1, "Time read mode": the seconds go through the shift register to DATA OUT, which
// makes for a signal of 0.5 Hz. The shift register cannot be shifted.
#[test]
fn read_time() {
    let mut chip = chip_with_time(time(7, 0x16, 0, 0x02, 0x24, 0x35));
    strobe(&mut chip, TIME_READ);
    assert!(chip.data_out());
    shift_register(&mut chip, 0);
    assert!(chip.data_out());
    assert_eq!(SECOND, half_period(&mut chip, Upd1990::data_out));

    // The shift register is up to date when leaving this mode.
    strobe(&mut chip, SHIFT);
    let expected = chip.time();
    run(&mut chip, SECOND);
    assert_ne!(expected, chip.time());
    shift_register(&mut chip, 0);
    strobe(&mut chip, TIME_READ);
    strobe(&mut chip, SHIFT);
    assert_eq!(0x70_1602_2400 | u64::from(chip.time().second), shift_register(&mut chip, 0));
}

// Manual, section 3-1: "wait 40 µs until the register shift mode becomes valid" after the time read
// mode, whereas other transitions only take up to 4 µs.
#[test]
fn delay_after_time_read() {
    let mut chip = chip_with_time(time(1, 1, 1, 1, 1, 1));
    strobe_at_once(&mut chip, TIME_READ);
    assert!(chip.data_out());
    strobe_at_once(&mut chip, SHIFT);
    shift_bit(&mut chip, false);
    assert!(chip.data_out());

    chip.tick();
    shift_bit(&mut chip, false);
    assert!(!chip.data_out());

    strobe_at_once(&mut chip, TIME_SET);
    assert_ne!(time(1, 1, 1, 1, 1, 1), chip.time());
    strobe_at_once(&mut chip, SHIFT);
    assert!(!shift_bit(&mut chip, false));
}

// Data sheet, "Command specifications"; manual, section 2-2. Both groups are independent.
#[test]
fn timing_pulse_frequencies() {
    let mut chip = chip_with_time(Time::default());

    for (command, frequency) in [(TP_64_HZ, 64), (TP_256_HZ, 256), (TP_2048_HZ, 2048)] {
        for register_command in [HOLD, SHIFT, TIME_SET, TIME_READ] {
            strobe(&mut chip, register_command);
            strobe(&mut chip, command);
            assert_eq!(SECOND / frequency / 2, half_period(&mut chip, Upd1990::timing_pulse));
        }

        // The timing pulse is also unaffected by subsequent commands of the other group.
        for register_command in [HOLD, SHIFT, TIME_SET, TIME_READ] {
            strobe(&mut chip, register_command);
            assert_eq!(SECOND / frequency / 2, half_period(&mut chip, Upd1990::timing_pulse));
        }
    }

    // Commands that control the timing pulse do not end the time read mode either.
    assert_eq!(SECOND, half_period(&mut chip, Upd1990::data_out));
}

// Manual, section 2-2, "Test mode", including the table of the signals provided in this mode.
#[test]
fn test_mode_signals() {
    // DATA OUT is enabled regardless of OUT ENBL, which selects between two test modes.
    for output_enable in [false, true] {
        let inputs = Inputs { output_enable, ..INPUTS };

        for (command, is_counting) in [(SHIFT, true), (TIME_SET, false), (TIME_READ, true)] {
            let mut chip = chip_with_time(Time::default());
            strobe_with(&mut chip, command, inputs);
            strobe_with(&mut chip, TEST, inputs);
            assert_eq!(SECOND / 32 / 2, half_period(&mut chip, Upd1990::timing_pulse));
            assert!(!chip.data_out() || command == TIME_READ);

            let time = chip.time();
            run(&mut chip, TEST_STEP);
            assert_eq!(is_counting, time != chip.time());
            if command == TIME_READ {
                assert_eq!(SECOND / 512 / 2, half_period(&mut chip, Upd1990::data_out));
            }

            // The register hold mode ends the test mode and replaces it with the 64 Hz mode.
            strobe(&mut chip, HOLD);
            assert_eq!(SECOND / 2, half_period(&mut chip, Upd1990::data_out));
            assert_eq!(SECOND / 64 / 2, half_period(&mut chip, Upd1990::timing_pulse));
        }
    }
}

// Manual, section 2-2: every counter is advanced in parallel while OUT ENBL is inactive, without
// carry. Otherwise, the time advances as usual but at a rate of 1024 Hz.
#[test]
fn test_mode_steps() {
    for (output_enable, start, expected) in [
        (
            false,
            time(12, 0x31, 6, 0x23, 0x59, 0x59),
            [time(1, 1, 0, 0x00, 0x00, 0x00), time(2, 2, 1, 0x01, 0x01, 0x01)],
        ),
        (
            true,
            time(12, 0x31, 6, 0x23, 0x59, 0x58),
            [time(12, 0x31, 6, 0x23, 0x59, 0x59), time(1, 1, 0, 0x00, 0x00, 0x00)],
        ),
    ] {
        let inputs = Inputs { output_enable, ..INPUTS };
        let mut chip = chip_with_time(start);
        strobe_with(&mut chip, SHIFT, inputs);
        strobe_with(&mut chip, TEST, inputs);

        for time in expected {
            run(&mut chip, TEST_STEP);
            assert_eq!(time, chip.time());
        }
    }
}

// Monthly Micom (October 1979, p. 141): the chip is in test mode when it is powered on, until
// a timing pulse command is given.
#[test]
fn power_on_in_test_mode() {
    let mut chip = Upd1990::default();
    chip.set_inputs(INPUTS);
    assert_eq!(SECOND / 32 / 2, half_period(&mut chip, Upd1990::timing_pulse));
    strobe(&mut chip, TP_64_HZ);
    assert_eq!(SECOND / 64 / 2, half_period(&mut chip, Upd1990::timing_pulse));
}

// Data sheet, "Command specifications": the commands of group 1 end the test mode.
// Manual, section 2-2: it is impossible to enter it from the register hold mode.
#[test]
fn enter_and_leave_test_mode() {
    let is_testing = |chip: &mut Upd1990| {
        let time = chip.time();
        run(chip, 2 * TEST_STEP);
        chip.time() != time
    };

    for command in [HOLD, TP_64_HZ, TP_256_HZ, TP_2048_HZ] {
        let mut chip = chip_with_time(Time::default());
        strobe(&mut chip, TEST);
        assert!(!is_testing(&mut chip));
        strobe(&mut chip, SHIFT);
        assert!(!is_testing(&mut chip));
        strobe(&mut chip, TEST);
        assert!(is_testing(&mut chip));
        strobe(&mut chip, command);
        assert!(!is_testing(&mut chip));
    }

    // The command has no effect in the register hold mode.
    let mut chip = chip_with_time(Time::default());
    strobe(&mut chip, TP_2048_HZ);
    strobe(&mut chip, TEST);
    assert_eq!(SECOND / 2048 / 2, half_period(&mut chip, Upd1990::timing_pulse));
}

// Data sheet, "Function specifications": CS prohibits CLK and STB. Its block diagram shows that it is
// combined with them.
#[test]
fn chip_select() {
    let mut chip = chip_with_time(Time::default());
    let deselected = Inputs { chip_select: false, ..INPUTS };
    strobe(&mut chip, SHIFT);
    shift_bit(&mut chip, true);

    strobe_with(&mut chip, TIME_SET, deselected);
    for _ in 0..40 {
        chip.set_inputs(Inputs { clock: true, ..deselected });
        chip.set_inputs(deselected);
    }
    assert_eq!(1 << 39, shift_register(&mut chip, 0));

    // As a result, selecting the chip while CLK is active has the effect of a clock edge.
    chip.set_inputs(Inputs { clock: true, data: true, ..deselected });
    chip.set_inputs(Inputs { clock: true, data: true, ..INPUTS });
    chip.set_inputs(INPUTS);
    assert_eq!(1 << 39, shift_register(&mut chip, 0));
}

// Manual, section 2-1, "Register shift mode": data is shifted on the rising edge of CLK only.
#[test]
fn shift_on_rising_edge() {
    let mut chip = chip_with_time(Time::default());
    strobe(&mut chip, SHIFT);
    chip.set_inputs(Inputs { clock: true, data: true, ..INPUTS });
    for data in [false, true, false] {
        chip.set_inputs(Inputs { clock: true, data, ..INPUTS });
        chip.tick();
    }
    chip.set_inputs(INPUTS);
    assert_eq!(1 << 39, shift_register(&mut chip, 0));
}

// Data sheet, "Timing diagram for setting commands": commands have no effect without STB, and the
// last one set while it is active is retained.
#[test]
fn strobe_commands() {
    let mut chip = chip_with_time(time(1, 1, 1, 1, 1, 1));
    chip.set_inputs(Inputs { command: TIME_READ, ..INPUTS });
    run(&mut chip, 2);
    assert!(!chip.data_out());

    chip.set_inputs(Inputs { command: TIME_READ, strobe: true, ..INPUTS });
    run(&mut chip, 2);
    assert!(chip.data_out());
    chip.set_inputs(Inputs { command: TIME_READ, ..INPUTS });
    chip.set_inputs(Inputs { command: HOLD, ..INPUTS });
    run(&mut chip, 2);
    assert!(chip.data_out());

    // There are only three command inputs.
    strobe(&mut chip, 0xF8 | SHIFT);
    assert_eq!(0x11_0101_0101, shift_register(&mut chip, 0));
}

// Data sheet, "Terminals": DATA OUT is at high impedance while OUT ENBL is inactive. It is therefore
// pulled up, like a one.
#[test]
fn output_enable() {
    let mut chip = chip_with_time(Time::default());
    strobe(&mut chip, SHIFT);
    assert!(!chip.data_out());
    chip.set_inputs(Inputs { output_enable: false, ..INPUTS });
    assert!(chip.data_out());
}

/// The connection of the chip to the I/O ports of the PC-8001, as documented by Enri and shown in
/// the schematic, where CS and OUT ENBL are always active.
struct Pc8001 {
    chip: Upd1990,
    port_10: u8,
    port_40: u8,
}

impl Pc8001 {
    fn write(&mut self, port: u8, value: u8) {
        match port {
            0x10 => self.port_10 = value,
            0x40 => self.port_40 = value,
            _ => unreachable!(),
        }

        self.chip.set_inputs(Inputs {
            command: self.port_10 & 0x07,
            data: self.port_10 & 0x08 != 0,
            strobe: self.port_40 & 0x02 != 0,
            clock: self.port_40 & 0x04 != 0,
            chip_select: true,
            output_enable: true,
        });
    }

    fn read_port_40(&self) -> u8 {
        u8::from(self.chip.data_out()) << 4
    }

    fn wait(&mut self) {
        run(&mut self.chip, 2);
    }

    /// Sets a command, waits, activates STB, waits, then deactivates STB.
    fn command(&mut self, command: u8) {
        self.write(0x10, command);
        self.wait();
        self.write(0x40, 0x02);
        self.wait();
        self.write(0x40, 0x00);
    }

    fn pulse_clock(&mut self) {
        self.write(0x40, 0x04);
        self.write(0x40, 0x00);
    }
}

// The procedures described by Enri to set then read the time on the PC-8001.
#[test]
fn set_and_read_time_from_pc8001() {
    let mut system = Pc8001 { chip: Upd1990::default(), port_10: 0, port_40: 0 };
    // N-BASIC leaves the test mode before anything else.
    system.command(TP_64_HZ);

    // "Setting the timer": register shift, set 40 bits, time set, time read.
    let data: u64 = 0xC3_3123_5950; // December 31, Wednesday, 23:59:50
    system.command(SHIFT);
    for i in 0..40 {
        system.write(0x10, ((data >> i & 1) as u8) << 3 | SHIFT);
        system.pulse_clock();
    }
    system.command(TIME_SET);
    system.command(TIME_READ);
    assert_eq!(time(12, 0x31, 3, 0x23, 0x59, 0x50), system.chip.time());

    // "Reading the timer": time read, register shift, read 40 bits, time read.
    let mut read_time = || {
        system.command(TIME_READ);
        system.command(SHIFT);
        let data = (0..40).fold(0, |data, i| {
            let bit = system.read_port_40() >> 4 & 1;
            system.pulse_clock();
            data | u64::from(bit) << i
        });
        system.command(TIME_READ);

        // Advance the time by about 10 seconds.
        run(&mut system.chip, 10 * SECOND);
        data
    };

    assert_eq!(data, read_time());
    assert_eq!(0x14_0100_0000, read_time()); // January 1, Thursday
    assert_eq!(0x14_0100_0010, read_time());
}
