//! Tests of the 8214 through its pins, according to its logic diagram (Intel, 8080 Microcomputer Systems User's Manual,
//! September 1975, p. 5-153).

use hacchi::pic::{Inputs, I8214};

/// A chip with ETLG, INTE and ELR active.
fn inputs(requests: u8) -> Inputs {
    Inputs { requests, etlg: true, inte: true, elr: true, ..Inputs::default() }
}

/// Writes the current status with the given levels of B0 to B2 and SGS, as a pulse of ECS.
fn write_status(chip: &mut I8214, inputs: &mut Inputs, status: u8) {
    inputs.status = status;
    for ecs in [true, false] {
        inputs.ecs = ecs;
        chip.update(inputs);
    }
}

/// Runs a period of CLK, with the INT line of the chip alone, and returns whether INT was active during it.
fn clock(chip: &mut I8214, inputs: &mut Inputs) -> bool {
    for level in [true, false] {
        inputs.int = chip.set_clock(level);
        chip.update(inputs);
    }
    inputs.int
}

/// The chip is assumed to request no interrupt until its current status is written. It has no reset input, so its state
/// is unknown at power-on.
#[test]
fn power_on() {
    let mut chip = I8214::default();
    let mut inputs = inputs(0x80);
    assert!(!clock(&mut chip, &mut inputs));
    write_status(&mut chip, &mut inputs, 0x0F);
    assert!(clock(&mut chip, &mut inputs));
}

/// INT lasts a single period of CLK, after which the chip requests no interrupt until its status is written again.
#[test]
fn single_interrupt() {
    let mut chip = I8214::default();
    let mut inputs = inputs(0x08);
    write_status(&mut chip, &mut inputs, 0x0F);
    assert!(clock(&mut chip, &mut inputs));
    assert!(!clock(&mut chip, &mut inputs));
    assert!(!clock(&mut chip, &mut inputs));
    write_status(&mut chip, &mut inputs, 0x0F);
    assert!(clock(&mut chip, &mut inputs));
}

/// The values that 月刊マイコン writes to the PC-8011 (June 1981, pp. 123 and 125): FF and 08 accept every request, 05
/// those above R2, and 00 none.
#[test]
fn status_values() {
    for (status, accepted) in [(0xFF, 0..8), (0x08, 0..8), (0x05, 3..8), (0x00, 0..0)] {
        for request in 0..8 {
            let mut chip = I8214::default();
            let mut inputs = inputs(1 << request);
            write_status(&mut chip, &mut inputs, status);
            assert_eq!(
                accepted.contains(&request),
                clock(&mut chip, &mut inputs),
                "{status:02X}, R{request}"
            );
        }
    }
}

/// A0 to A2 are the complement of the highest request, while ELR and ETLG are active.
#[test]
fn level() {
    let mut chip = I8214::default();
    let mut inputs = inputs(0b0010_0100);
    write_status(&mut chip, &mut inputs, 0x0F);
    assert_eq!(0b010, chip.update(&inputs).level);
    inputs.elr = false;
    assert_eq!(0b111, chip.update(&inputs).level);
}

/// ENLG enables the next chip while this one has no request and does not compare.
#[test]
fn enlg() {
    let mut chip = I8214::default();
    let mut inputs = inputs(0);
    write_status(&mut chip, &mut inputs, 0x08);
    assert!(chip.update(&inputs).enlg);
    write_status(&mut chip, &mut inputs, 0x00);
    assert!(!chip.update(&inputs).enlg);
    inputs.requests = 0x01;
    write_status(&mut chip, &mut inputs, 0x08);
    assert!(!chip.update(&inputs).enlg);
}

/// The latch keeps the requests from when the chip asked for an interrupt, until its status is written.
#[test]
fn request_latch() {
    let mut chip = I8214::default();
    let mut inputs = inputs(0x40);
    write_status(&mut chip, &mut inputs, 0x0F);
    assert!(clock(&mut chip, &mut inputs));
    inputs.requests = 0x02;
    clock(&mut chip, &mut inputs);
    assert_eq!(!6 & 0b111, chip.update(&inputs).level);
    write_status(&mut chip, &mut inputs, 0x0F);
    assert_eq!(!1 & 0b111, chip.update(&inputs).level);
}

/// The inputs that change along with a rising edge of CLK are for the next one (Intel, p. 5-161).
#[test]
fn setup_time() {
    let mut chip = I8214::default();
    let mut inputs = inputs(0x20);
    write_status(&mut chip, &mut inputs, 0x00);
    assert!(!clock(&mut chip, &mut inputs));

    // The rising edge of T2, during which the Z80 starts to write the current status, and that of the next cycle.
    assert!(!chip.set_clock(true));
    (inputs.status, inputs.ecs) = (0x0F, true);
    chip.update(&inputs);
    chip.set_clock(false);
    assert!(chip.set_clock(true));
}

/// Writing the current status while INT is active does not enable the chip or its request latch.
#[test]
fn status_during_interrupt() {
    let mut chip = I8214::default();
    let mut inputs = inputs(0x08);
    write_status(&mut chip, &mut inputs, 0x0F);
    inputs.int = chip.set_clock(true);
    assert!(inputs.int);
    inputs.requests = 0x20;
    write_status(&mut chip, &mut inputs, 0x0F);
    chip.set_clock(false);
    assert!(!clock(&mut chip, &mut inputs));
    assert_eq!(!3 & 0b111, chip.update(&inputs).level);
}

/// The chip only changes along with its inputs, so that it does not have to be updated on every clock edge.
#[test]
fn unchanged_inputs() {
    let mut chip = I8214::default();
    for number in 0..=0xFFF_u16 {
        let [low, high] = number.reverse_bits().to_be_bytes();
        let int = chip.set_clock(number % 2 != 0);
        let inputs = Inputs { status: low >> 4, ecs: low & 1 != 0, int, ..inputs(high & low) };
        let outputs = chip.update(&inputs);
        let updated = chip.clone();
        assert_eq!(outputs, chip.update(&inputs));
        assert_eq!(updated, chip);
    }
}

/// INTE and ETLG must be active for the chip to request an interrupt.
#[test]
fn enables() {
    for (inte, etlg) in [(false, true), (true, false)] {
        let mut chip = I8214::default();
        let mut inputs = Inputs { inte, etlg, ..inputs(0x01) };
        write_status(&mut chip, &mut inputs, 0x0F);
        assert!(!clock(&mut chip, &mut inputs));
    }
}
