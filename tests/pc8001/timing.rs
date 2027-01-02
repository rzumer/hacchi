//! Tests of the duration of instructions, which depends on the WAIT circuit and on DMA transfers.

use super::*;
use test_case::test_case;

const LD_SP_E000: [u8; 3] = [0x31, 0x00, 0xE0];

/// Returns the duration of the instruction that follows the given ones, in CPU clock cycles.
fn duration_after(setup: &[u8], setup_instructions: usize, instruction: &[u8]) -> u64 {
    let mut machine = machine(&[setup, instruction].concat());
    for _ in 0..setup_instructions {
        machine.step();
    }
    let start = machine.elapsed_cycles();
    machine.step();
    machine.elapsed_cycles() - start
}

/// A WAIT state is inserted in opcode fetches and when reading from ROM, but not in other memory accesses.
#[test_case(&[], 0, &[0x00], 4 + 1; "NOP")]
#[test_case(&[], 0, &[0x3E, 0x00], 7 + 2; "LD A, n")]
#[test_case(&[], 0, &[0x3A, 0x00, 0x00], 13 + 4; "LD A, (nn) from ROM")]
#[test_case(&[], 0, &[0x3A, 0x00, 0xC0], 13 + 3; "LD A, (nn) from RAM")]
#[test_case(&[], 0, &[0x32, 0x00, 0x00], 13 + 3; "LD (nn), A to ROM")]
#[test_case(&[], 0, &[0x32, 0x00, 0xC0], 13 + 3; "LD (nn), A to RAM")]
#[test_case(&LD_SP_E000, 1, &[0xE3], 19 + 1; "EX (SP), HL")]
#[test_case(&[], 0, &[0xDD, 0xCB, 0x00, 0x46], 20 + 4; "BIT 0, (IX + d) from RAM")]
#[test_case(&[], 0, &[0xD3, 0x10], 11 + 2; "OUT (n), A")]
fn wait_states(setup: &[u8], setup_instructions: usize, instruction: &[u8], expected: u64) {
    assert_eq!(expected, duration_after(setup, setup_instructions, instruction));
}

/// I/O read cycles get a WAIT state depending on A15, according to the schematic.
#[test_case(0x7F, 11 + 3)]
#[test_case(0x80, 11 + 2)]
fn io_read_wait_states(a: u8, expected: u64) {
    assert_eq!(expected, duration_after(&[0x3E, a], 1, &[0xDB, 0x00]));
}

/// Opcode fetches also get a WAIT state in RAM, unlike operand fetches.
#[test]
fn wait_states_in_ram() {
    // LD HL, 0x003E; LD (0xC000), HL; JP 0xC000
    let mut machine = machine(&[0x21, 0x3E, 0x00, 0x22, 0x00, 0xC0, 0xC3, 0x00, 0xC0]);
    for _ in 0..3 {
        machine.step();
    }
    let start = machine.elapsed_cycles();
    machine.step(); // LD A, 0
    assert_eq!(7 + 1, machine.elapsed_cycles() - start);
}

/// The frame rate is set by the CRT controller, with 112 characters of 8 dots per line, and 256 lines per frame in the
/// format with 25 rows. Every byte that it displays takes 6 clock cycles away from the CPU, also in burst mode, where
/// all the bytes of a row are transferred at once.
#[test_case(FORMAT_25_ROWS[0]; "character mode")]
#[test_case(FORMAT_25_ROWS[0] & 0x7F; "burst mode")]
fn display(mode: u8) {
    const FRAMES: u64 = 50;
    const BYTES_PER_FRAME: u64 = 25 * (80 + 2 * 20);

    let mut format = FORMAT_25_ROWS;
    format[0] = mode;
    let mut program = display_program(format);
    program.push(HALT);
    let mut machine = machine(&program);
    run_until_halt(&mut machine);
    let mut count_instructions = |frames| {
        let mut instructions = 0;
        for is_retrace in [true, false].repeat(frames) {
            while machine.is_vertical_retrace() == is_retrace {
                machine.step();
                instructions += 1;
            }
        }
        (machine.elapsed_cycles(), instructions)
    };
    // The display starts at the end of the first full frame.
    let (start, _) = count_instructions(3);
    let (end, instructions) = count_instructions(FRAMES as usize);
    let cycles = end - start;

    let dot_frequency = 4.0 * 315_000_000.0 / 88.0;
    let frame_rate = dot_frequency / f64::from(112 * 8 * 256);
    let expected_cycles = CPU_FREQUENCY as f64 / frame_rate * FRAMES as f64;
    assert!((expected_cycles - cycles as f64).abs() < 10.0);

    // The CPU repeatedly fetches an opcode from ROM while it is halted.
    assert_eq!(6 * BYTES_PER_FRAME * FRAMES, cycles - (4 + 1) * instructions);
}

/// Every line lasts for one more dot while the character clock synchronizes with the CRT controller, which bit 3 of
/// port 40 enables.
#[test]
fn synchronized_character_clock() {
    const FRAMES: u64 = 50;

    let mut program = display_program(FORMAT_25_ROWS);
    program.extend(out(0x40, 0x08));
    program.push(HALT);
    let mut machine = machine(&program);
    run_until_halt(&mut machine);
    machine.run_frame();

    let start = machine.elapsed_cycles();
    for _ in 0..FRAMES {
        machine.run_frame();
    }
    let cycles = machine.elapsed_cycles() - start;

    let dot_frequency = 4.0 * 315_000_000.0 / 88.0;
    let dots = (112 * 8 + 1) * 256 * FRAMES;
    let expected_cycles = dots as f64 / dot_frequency * CPU_FREQUENCY as f64;
    assert!((expected_cycles - cycles as f64).abs() < 10.0, "{expected_cycles} != {cycles}");
}

/// A program that resets the counters of the CRT controller over and over keeps it from reaching the vertical retrace.
/// The machine still runs for a limited time.
#[test]
fn frame_without_retrace() {
    // LD A, 0xC0; OUT (0x51), A; JR -4
    let mut machine = machine(&[0x3E, 0xC0, 0xD3, CRTC_COMMAND, 0x18, 0xFC]);
    for _ in 0..2 {
        let start = machine.elapsed_cycles();
        machine.run_frame();
        let cycles = machine.elapsed_cycles() - start;
        assert!(cycles.abs_diff(CPU_FREQUENCY / 4) < 20, "{cycles}");
    }
}
