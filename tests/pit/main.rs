//! Tests of the 8253 through its registers and pins. Page numbers refer to the data sheet of Intel (8253/8253-5,
//! Peripheral Design Handbook, 1981), unless another document is given.

use hacchi::pit::I8253;

const CONTROL: u8 = 3;

/// Returns a timer whose first counter has the given mode, a high gate and the given count.
fn timer(mode: u8, count: u16) -> I8253 {
    let mut timer = I8253::default();
    timer.set_gate(0, true);
    timer.write(CONTROL, 0x30 | mode << 1);
    write_count(&mut timer, count);
    timer
}

fn write_count(timer: &mut I8253, count: u16) {
    for byte in count.to_le_bytes() {
        timer.write(0, byte);
    }
}

/// Runs the first counter one edge at a time, and returns its output after each of the given number of cycles, as
/// `H` or `L`.
fn outputs(timer: &mut I8253, cycles: usize) -> String {
    let mut outputs = String::new();
    for _ in 0..cycles {
        timer.run(0, 1);
        timer.run(0, 1);
        outputs.push(if timer.output(0) { 'H' } else { 'L' });
    }
    outputs
}

fn read_count(timer: &mut I8253) -> u16 {
    u16::from_le_bytes([(); 2].map(|()| timer.read(0).unwrap()))
}

/// A counter ignores the counts that software writes before it sets the mode.
#[test]
fn missing_mode() {
    let mut timer = I8253::default();
    timer.set_gate(0, true);
    write_count(&mut timer, 2);
    assert_eq!("LLLLLL", outputs(&mut timer, 6));
    assert_eq!(0, read_count(&mut timer));
}

/// The first cycle loads the count, and the output rises after as many cycles as the count (p. 1-312). The gate
/// suspends the counter.
#[test]
fn interrupt_on_terminal_count() {
    let mut timer = timer(0, 4);
    assert_eq!("LLLLHHH", outputs(&mut timer, 7));

    write_count(&mut timer, 5);
    assert!(!timer.output(0));
    assert_eq!("LL", outputs(&mut timer, 2));
    timer.set_gate(0, false);
    assert_eq!("LL", outputs(&mut timer, 2));
    timer.set_gate(0, true);
    assert_eq!("LLLH", outputs(&mut timer, 4));
}

/// The gate triggers a pulse as long as the count, and extends it if it rises again (p. 1-312).
#[test]
fn one_shot() {
    let mut timer = timer(1, 4);
    assert_eq!("HHHHHH", outputs(&mut timer, 6));
    timer.set_gate(0, false);
    timer.set_gate(0, true);
    assert_eq!("LL", outputs(&mut timer, 2));
    timer.set_gate(0, false);
    assert_eq!("L", outputs(&mut timer, 1));
    timer.set_gate(0, true);
    assert_eq!("LLLLHH", outputs(&mut timer, 6));
}

/// The output is low for the last cycle of each period, and a new count applies from the next one (p. 1-312).
#[test]
fn rate_generator() {
    assert_eq!("HHHHH", outputs(&mut timer(2, 1), 5));

    let mut timer = timer(2, 4);
    assert_eq!("HHHLHHHLH", outputs(&mut timer, 9));
    write_count(&mut timer, 3);
    assert_eq!("HHLHHLHHL", outputs(&mut timer, 9));

    // A low gate sets the output, and the period starts again once it rises.
    timer.set_gate(0, false);
    assert!(timer.output(0));
    assert_eq!("HHHH", outputs(&mut timer, 4));
    timer.set_gate(0, true);
    assert_eq!("HHLHHL", outputs(&mut timer, 6));
}

/// The high half of an odd count is a cycle longer than the low one (p. 1-311).
#[test]
fn square_wave() {
    assert_eq!("HHLLHHLLH", outputs(&mut timer(3, 4), 9));
    assert_eq!("HHHLLHHHLLH", outputs(&mut timer(3, 5), 11));

    // A new count applies from the next half period.
    let mut timer = timer(3, 4);
    assert_eq!("H", outputs(&mut timer, 1));
    write_count(&mut timer, 6);
    assert_eq!("HLLLHHHL", outputs(&mut timer, 8));
    timer.set_gate(0, false);
    assert!(timer.output(0));
    assert_eq!("HHHH", outputs(&mut timer, 4));
    timer.set_gate(0, true);
    assert_eq!("HHHLLLH", outputs(&mut timer, 7));
}

/// The counter goes past 0 in both halves of the wave with a count of 1.
#[test]
fn square_wave_of_1() {
    let mut timer = timer(3, 1);
    outputs(&mut timer, 1);
    for (cycles, next_count) in [(0x8001, 0), (0x8000, 0xFFFE), (0x8001, 0)] {
        assert_eq!(1, read_count(&mut timer));
        assert_eq!(2, timer.run(0, 2));
        assert_eq!(next_count, read_count(&mut timer));
        assert_eq!(2 * (cycles - 1), timer.run(0, u64::MAX));
    }
}

/// A low gate holds the output of a periodic mode high, whatever the count and the level of the clock when it falls.
/// Once it rises, the period starts again with its high part (NEC, 1981 Microcomputer Catalog, pp. 606-607).
#[test]
fn low_gate() {
    for (mode, high_cycles) in [(2, 3), (3, 2)] {
        for edges in 0..20 {
            let mut timer = timer(mode, 4);
            for _ in 0..edges {
                timer.run(0, 1);
            }
            timer.set_gate(0, false);
            assert!(timer.output(0));
            assert_eq!(8, timer.run(0, 8), "mode {mode}, {edges} edges");

            timer.set_gate(0, true);
            // The next rising edge takes the gate, and the falling edge that follows it loads the count.
            let load = if edges % 2 == 0 { 2 } else { 3 };
            assert_eq!(load + 2 * high_cycles, timer.run(0, u64::MAX));
        }
    }
}

/// The output is low for a cycle once the count is over, and only goes low again with another count (p. 1-312). The
/// gate suspends the counter, as in the table of p. 1-311 rather than the diagram of p. 1-312.
#[test]
fn software_triggered_strobe() {
    let mut timer = timer(4, 4);
    assert_eq!("HHHHLHHHHH", outputs(&mut timer, 10));
    write_count(&mut timer, 4);
    assert_eq!("HH", outputs(&mut timer, 2));
    timer.set_gate(0, false);
    assert_eq!("HHH", outputs(&mut timer, 3));
    timer.set_gate(0, true);
    assert_eq!("HHLH", outputs(&mut timer, 4));
}

/// In the modes that software triggers, the first byte of a count stops the counter, and the second one starts it
/// again (p. 1-310). The previous count does not change the output anymore, even if it was about to end.
#[test]
fn rewritten_count() {
    for mode in [0, 4] {
        for edges in 0..20 {
            let mut timer = timer(mode, 4);
            for _ in 0..edges {
                timer.run(0, 1);
            }
            timer.write(0, 3);
            // A strobe that has already begun still ends.
            outputs(&mut timer, 4);
            let is_over = edges >= 2 * (1 + 4);
            assert_eq!(mode == 4 || is_over, timer.output(0), "mode {mode}, {edges} edges");

            timer.write(0, 0);
            assert_eq!(mode == 4, timer.output(0));
            let load = if edges % 2 == 0 { 2 } else { 3 };
            assert_eq!(load + 2 * 3, timer.run(0, u64::MAX), "mode {mode}, {edges} edges");
            assert_eq!(mode == 0, timer.output(0));
        }
    }
}

/// The gate triggers the count, and starts it again if it rises before the end (p. 1-312).
#[test]
fn hardware_triggered_strobe() {
    let mut timer = timer(5, 4);
    assert_eq!("HHHHHH", outputs(&mut timer, 6));
    timer.set_gate(0, false);
    timer.set_gate(0, true);
    assert_eq!("HH", outputs(&mut timer, 2));
    timer.set_gate(0, false);
    timer.set_gate(0, true);
    assert_eq!("HHHHLH", outputs(&mut timer, 6));
}

/// The count is loaded by a falling edge that follows a rising one, and the gate is taken on rising edges.
#[test]
fn edges() {
    let mut timer = I8253::default();
    timer.set_gate(0, true);
    timer.write(CONTROL, 0x30);
    assert_eq!(1, timer.run(0, 1));
    // The clock is high.
    write_count(&mut timer, 1);
    assert_eq!(2, timer.run(0, 2));
    assert_eq!(0, read_count(&mut timer));
    assert_eq!(1, timer.run(0, 1));
    assert_eq!(1, read_count(&mut timer));
    assert_eq!(1, timer.run(0, 1));
    timer.set_gate(0, false);
    assert_eq!(1, timer.run(0, 1));
    assert!(timer.output(0));
}

/// Software reads the count while the counter runs, or holds it first. A single byte can be read and written.
#[test]
fn reading() {
    let mut timer = timer(2, 0x1234);
    outputs(&mut timer, 1 + 0x35);
    assert_eq!(0x11FF, read_count(&mut timer));

    timer.write(CONTROL, 0);
    outputs(&mut timer, 0x100);
    // The count is held until it has been read.
    timer.write(CONTROL, 0);
    assert_eq!(0x11FF, read_count(&mut timer));
    assert_eq!(0x10FF, read_count(&mut timer));

    // Writing a count starts an unfinished read again.
    assert_eq!(Some(0xFF), timer.read(0));
    write_count(&mut timer, 0x1234);
    assert_eq!(0x10FF, read_count(&mut timer));

    // The low byte of 12h - 2, then the high byte of 1200h - 2.
    for (control, expected) in [(0x14, 0x10), (0x24, 0x11)] {
        timer.write(CONTROL, control);
        timer.write(0, 0x12);
        outputs(&mut timer, 3);
        assert_eq!([Some(expected); 2], [timer.read(0), timer.read(0)]);
    }
    assert_eq!(None, timer.read(CONTROL));
}

/// A decimal counter goes from 0 to 9999, and 0 is its highest count.
#[test]
fn decimal() {
    let mut timer = I8253::default();
    timer.set_gate(0, true);
    timer.write(CONTROL, 0x35);
    write_count(&mut timer, 0x1000);
    outputs(&mut timer, 2);
    assert_eq!(0x0999, read_count(&mut timer));

    timer.write(CONTROL, 0x35);
    write_count(&mut timer, 0);
    outputs(&mut timer, 2);
    assert_eq!(0x9999, read_count(&mut timer));
    assert_eq!(2 * 9998, timer.run(0, u64::MAX));

    // The digits above 9 also go down one at a time.
    timer.write(CONTROL, 0x31);
    write_count(&mut timer, 0x100F);
    outputs(&mut timer, 1 + 16);
    assert_eq!(0x0999, read_count(&mut timer));
    write_count(&mut timer, 0xFFFF);
    outputs(&mut timer, 1 + 9);
    assert_eq!(0xFFF6, read_count(&mut timer));
    assert_eq!(2 * (16_665 - 9), timer.run(0, u64::MAX));
}

/// The counters are independent, and each one has its own control word.
#[test]
fn independence() {
    let mut timer = I8253::default();
    for counter in 0..3 {
        timer.set_gate(counter.into(), true);
        timer.write(CONTROL, counter << 6 | 0x16);
        timer.write(counter, 10 * (counter + 1));
    }
    for counter in 0..3 {
        // The first cycle loads the count.
        assert_eq!(2 + 10 * (counter as u64 + 1), timer.run(counter, u64::MAX));
    }
}

/// Running for many edges at once gives the same result as running for one edge at a time, and stops when the output
/// changes.
#[test]
fn skipped_cycles() {
    for control in (0x30..0x3C).chain([0x16, 0x24]) {
        for count in [0, 1, 2, 3, 7, 10, 0x99, 0xAF, 0x150] {
            let case = format!("control word {control:02X}, count {count:X}");
            let (mut slow, mut fast) = (I8253::default(), I8253::default());
            let mut random = 1u32;
            for _ in 0..200 {
                random = random.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                for timer in [&mut slow, &mut fast] {
                    match random >> 16 & 0xF {
                        0 => timer.write(CONTROL, control),
                        1 | 2 => write_count(timer, count),
                        3 => timer.write(0, count as u8),
                        4..=6 => timer.set_gate(0, false),
                        7..=10 => timer.set_gate(0, true),
                        _ => {}
                    }
                }
                let mut edges = u64::from(random >> 20 & 0x3FF);
                while edges > 0 {
                    let output = fast.output(0);
                    let elapsed = fast.run(0, edges);
                    for _ in 0..elapsed {
                        assert_eq!(output, slow.output(0), "{case}");
                        slow.run(0, 1);
                    }
                    assert_eq!(slow, fast, "{case}");
                    edges -= elapsed;
                }
            }
        }
    }
}
