//! Tests of the bus of the processor, the clock and the I/O ports.

use super::{chip, read, run, write, write_byte, ADDRESS, DATA, PRESCALERS};
use hacchi::fm::{Port, Ym2203};
use hacchi::ppi::Access;

/// The periods of φM in a millisecond on the PC-8801FH, on which okuyam2y measured how long unused bits last.
const MILLISECOND: u64 = 3_993_600 / 1000;

/// Writes a byte, and returns the numbers of periods after the falling edge of WR at which the chip is busy.
fn busy_periods(chip: &mut Ym2203, address: u8, data: u8) -> Vec<usize> {
    chip.set_bus(Access { address, data, is_read: false, is_write: true });
    run(chip, 2);
    chip.set_bus(Access::default());
    let mut is_busy = || {
        run(chip, 1);
        read(chip, ADDRESS) & 0x80 != 0
    };
    (3..=200).filter(|_| is_busy()).collect()
}

/// The chip is busy for 16 internal clocks after data, even that of the SSG, and never after an address. With a
/// division of 6, this ends 108 to 113 periods of φM after the falling edge of WR in the model of nukeykt. okuyam2y
/// measured 103 to 107 periods after the write on a PC-8801FH (pull request 153 of PC88_MiSTer).
#[test]
fn busy() {
    for prescaler in &PRESCALERS {
        let mut chip = chip(prescaler);
        for register in [0x08, 0x24, 0x28] {
            assert!(busy_periods(&mut chip, ADDRESS, register).is_empty());
            assert_eq!(16 * prescaler.fm as usize, busy_periods(&mut chip, DATA, 0).len());
        }
    }

    // The end depends on the phase of the internal clock at the write.
    let mut ends: Vec<_> = (0..6)
        .map(|phase| {
            let mut chip = chip(&PRESCALERS[0]);
            run(&mut chip, phase);
            busy_periods(&mut chip, DATA, 0).last().unwrap() + 1
        })
        .collect();
    ends.sort();
    assert!(ends.into_iter().eq(108..=113));
}

/// Data can come 16 periods of φM after its address, whatever the phase of the internal clock, as in the model of
/// nukeykt. The manual asks for a wait of 17 (table 2-4, p. 9). The chip takes the address from its latch on the edge
/// with which the second write begins at the latest, when the data has yet to replace it.
#[test]
fn early_data() {
    for phase in 0..6 {
        let mut chip = chip(&PRESCALERS[0]);
        write(&mut chip, 0x24, 0xFF);
        run(&mut chip, phase);
        // This starts timer A.
        for (address, data) in [(ADDRESS, 0x27), (DATA, 0x05)] {
            chip.set_bus(Access { address, data, is_read: false, is_write: true });
            run(&mut chip, 3);
            chip.set_bus(Access::default());
            run(&mut chip, 13);
        }
        run(&mut chip, 5 * 72);
        assert!(chip.irq(), "phase {phase}");
    }
}

/// Address 2D only leaves the division that 2F selects, and not the one of 2E. The manual gives a division of 3 for 2D
/// and 2E together, but not their order (table 3-3, p. 20), so this is the behavior of the model of nukeykt.
#[test_case::test_case(&[], 6; "none")]
#[test_case::test_case(&[0x2E], 3; "2E")]
#[test_case::test_case(&[0x2E, 0x2D], 3; "2E 2D")]
#[test_case::test_case(&[0x2E, 0x2F], 2; "2E 2F")]
#[test_case::test_case(&[0x2F, 0x2E], 2; "2F 2E")]
#[test_case::test_case(&[0x2F, 0x2E, 0x2D], 3; "2F 2E 2D")]
#[test_case::test_case(&[0x2E, 0x2F, 0x2D], 6; "2E 2F 2D")]
fn prescaler_sequences(addresses: &'static [u8], division: usize) {
    let mut chip = chip(&super::Prescaler { addresses, fm: 0, ssg: 0 });
    assert_eq!(16 * division, busy_periods(&mut chip, DATA, 0).len());

    chip.set_reset(true);
    run(&mut chip, 72);
    chip.set_reset(false);
    run(&mut chip, 24);
    assert_eq!(16 * 6, busy_periods(&mut chip, DATA, 0).len());
}

/// The bits that a register does not have return the last byte that was written, and so do registers 10 to FF
/// (okuyam2y, pull request 159 of PC88_MiSTer).
#[test]
fn unused_bits() {
    let mut chip = chip(&PRESCALERS[0]);
    write(&mut chip, 0x01, 0xFF);
    assert_eq!(0xFF, read(&mut chip, DATA));
    write_byte(&mut chip, ADDRESS, 0x01);
    assert_eq!(0x0F, read(&mut chip, DATA));
    write_byte(&mut chip, DATA, 0xA5);
    assert_eq!(0xA5, read(&mut chip, DATA));
    write_byte(&mut chip, ADDRESS, 0x01);
    assert_eq!(0x05, read(&mut chip, DATA));

    write_byte(&mut chip, ADDRESS, 0x10);
    assert_eq!(0x10, read(&mut chip, DATA));
    write_byte(&mut chip, DATA, 0xA5);
    assert_eq!(0xA5, read(&mut chip, DATA));

    // Those of the status return the last byte that was read, rather than written.
    write_byte(&mut chip, ADDRESS, 0x18);
    assert_eq!(0xA4 & 0x7C, read(&mut chip, ADDRESS));
}

/// These bits fade. Bit 5 of data is gone after 20 to 100 ms, and the others after 3.0 to 4.4 s. Those of the status
/// were there after 120 ms and gone after 140 ms, but stayed if software read it every 5 ms (okuyam2y, pull requests
/// 215 and 219 of PC88_MiSTer).
#[test]
fn retention() {
    let mut chip = chip(&PRESCALERS[0]);
    write_byte(&mut chip, ADDRESS, 0xFF);
    let mut time = 0;
    for (milliseconds, data) in [(20, 0xFF), (100, 0xDF), (3000, 0xDF), (4400, 0x00)] {
        run(&mut chip, (milliseconds - time) * MILLISECOND);
        time = milliseconds;
        assert_eq!(data, read(&mut chip, DATA));
    }

    for (interval, reads, status) in [(120, 1, 0x7C), (140, 1, 0), (5, 40, 0x7C), (20, 7, 0)] {
        write_byte(&mut chip, ADDRESS, 0xFF);
        read(&mut chip, DATA);
        for _ in 1..reads {
            run(&mut chip, interval * MILLISECOND);
            read(&mut chip, ADDRESS);
        }
        run(&mut chip, interval * MILLISECOND);
        assert_eq!(status, read(&mut chip, ADDRESS));
    }
}

/// The ports are inputs until bits 6 and 7 of register 7 are set (p. 41). Their pins have pull-up resistors (data
/// sheet, p. 8).
#[test]
fn ports() {
    for (port, register, direction) in [(Port::A, 0x0E, 0x40), (Port::B, 0x0F, 0x80)] {
        let mut chip = chip(&PRESCALERS[0]);
        write(&mut chip, register, 0x5A);
        assert_eq!(None, chip.output(port));
        assert_eq!(0xFF, read(&mut chip, DATA));
        chip.set_inputs(port, 0x3C);
        assert_eq!(0x3C, read(&mut chip, DATA));

        // Reading an output gives the levels of its pins, which the circuit around the chip can pull low.
        write(&mut chip, 0x07, direction);
        assert_eq!(Some(0x5A), chip.output(port));
        write_byte(&mut chip, ADDRESS, register);
        assert_eq!(0x18, read(&mut chip, DATA));
        chip.set_inputs(port, 0xFF);
        assert_eq!(0x5A, read(&mut chip, DATA));
    }
}

/// A reset clears every register (p. 15).
#[test]
fn reset() {
    let mut chip = chip(&PRESCALERS[0]);
    for (register, data) in [(0x26, 0xFF), (0x27, 0x0A), (0x00, 0xFF), (0x07, 0xFF), (0x08, 0x0F)] {
        write(&mut chip, register, data);
    }
    run(&mut chip, 32 * 72);
    assert!(chip.irq());
    assert_eq!(Some(0), chip.output(Port::A));

    chip.set_reset(true);
    run(&mut chip, 72);
    assert!(!chip.irq());
    assert_eq!(None, chip.output(Port::A));
    assert_eq!([0.0; 3], chip.analog_outputs());
    chip.set_reset(false);
    run(&mut chip, 32 * 72);
    assert!(!chip.irq());
    write_byte(&mut chip, ADDRESS, 0x00);
    assert_eq!(0, read(&mut chip, DATA));
}
