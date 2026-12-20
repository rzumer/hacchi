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

/// Runs a period of CLK, with the INT line of the chip alone, and returns whether INT was active after it.
fn clock(chip: &mut I8214, inputs: &mut Inputs) -> bool {
    let mut int = false;
    for level in [true, false] {
        inputs.clock = level;
        int = chip.update(inputs);
        chip.set_int_line(int);
    }
    int
}

/// The chip asks for no interrupt until its current status is written, as it has no reset.
#[test]
fn power_on() {
    let mut chip = I8214::default();
    let mut inputs = inputs(0x80);
    assert!(!clock(&mut chip, &mut inputs));
    write_status(&mut chip, &mut inputs, 0x0F);
    assert!(clock(&mut chip, &mut inputs));
}

/// INT lasts a single period of CLK, after which the chip asks for no interrupt until its status is written again.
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

/// The values that 月刊マイコン gives for the PC-8011: FF and 08 accept every request, 05 those above R2, and 00 none.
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
    assert_eq!(0b010, chip.level(&inputs));
    inputs.elr = false;
    assert_eq!(0b111, chip.level(&inputs));
}

/// ENLG enables the next chip while this one has no request and does not compare.
#[test]
fn enlg() {
    let mut chip = I8214::default();
    let mut inputs = inputs(0);
    write_status(&mut chip, &mut inputs, 0x08);
    assert!(chip.enlg(&inputs));
    write_status(&mut chip, &mut inputs, 0x00);
    assert!(!chip.enlg(&inputs));
    inputs.requests = 0x01;
    write_status(&mut chip, &mut inputs, 0x08);
    assert!(!chip.enlg(&inputs));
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
    assert_eq!(!6 & 0b111, chip.level(&inputs));
    write_status(&mut chip, &mut inputs, 0x0F);
    assert_eq!(!1 & 0b111, chip.level(&inputs));
}

/// INTE and ETLG must be active for the chip to ask for an interrupt.
#[test]
fn enables() {
    for (inte, etlg) in [(false, true), (true, false)] {
        let mut chip = I8214::default();
        let mut inputs = Inputs { inte, etlg, ..inputs(0x01) };
        write_status(&mut chip, &mut inputs, 0x0F);
        assert!(!clock(&mut chip, &mut inputs));
    }
}
