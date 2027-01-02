//! Tests of the duration of instructions and of frames.

use super::*;
use test_case::test_case;

/// Opcode fetches have a WAIT state, unlike the other cycles. The 4th ROM adds one to all reads while it is selected
/// and A13 and A14 are high, including those of I/O ports, whose address has the A register in its upper half (川村清,
/// PC-8801 N88-BASIC 解析マニュアル, p. 239). Each instruction is given with its duration without WAIT states, and with its
/// number of WAIT states while the 4th ROM is not selected, then while it is.
#[test_case(&[0x3E, 0x00], 7, [1, 1]; "LD A, n")]
#[test_case(&[0x3A, 0x00, 0x00], 13, [1, 1]; "LD A, (nn) from ROM")]
#[test_case(&[0x3A, 0x00, 0x60], 13, [1, 2]; "LD A, (nn) from the 4th ROM")]
#[test_case(&[0x3A, 0x00, 0xC0], 13, [1, 1]; "LD A, (nn) from RAM")]
#[test_case(&[0x3A, 0x00, 0xE0], 13, [1, 2]; "LD A, (nn) from RAM at the same address")]
#[test_case(&[0x32, 0x00, 0x60], 13, [1, 1]; "LD (nn), A")]
#[test_case(&[0xDB, 0x00], 11, [1, 2]; "IN A, (n)")]
#[test_case(&[0xD3, 0x00], 11, [1, 1]; "OUT (n), A")]
fn wait_states(instruction: &[u8], duration: u64, wait_states: [u64; 2]) {
    for (selection, wait_states) in [0xFF, 0xFE].into_iter().zip(wait_states) {
        let mut machine = machine(&[&out(0x71, selection), instruction].concat());
        (0..2).for_each(|_| machine.step());
        let start = machine.elapsed_cycles();
        machine.step();
        assert_eq!(duration + wait_states, machine.elapsed_cycles() - start);
    }
}

/// The WAIT state of an opcode fetch is the same everywhere, and the 4th ROM does not add another one to it.
#[test_case(0x0100, 0xFF; "ROM")]
#[test_case(0xC000, 0xFF; "RAM")]
#[test_case(0x6000, 0xFE; "4th ROM")]
#[test_case(0xE000, 0xFE; "RAM at the same address")]
fn opcode_fetch(address: u16, selection: u8) {
    let [low, high] = address.to_le_bytes();
    let mut machine = machine(&[&out(0x71, selection)[..], &[0xC3, low, high]].concat()); // JP address
    (0..3).for_each(|_| machine.step());
    let start = machine.elapsed_cycles();
    // The instruction is NOP, or LD B, H in the 4th ROM.
    machine.step();
    assert_eq!(4 + 1, machine.elapsed_cycles() - start);
}

/// The frame rates are those that were measured on a PC-8801FH, with the same formats: 62.422 and 61.462 Hz at 15 kHz,
/// and 55.416 and 56.424 Hz at 24 kHz. Every byte that the CRT controller displays takes 6 clock cycles away from the
/// CPU.
#[test_case(ScanRate::Khz15, FORMAT_25_ROWS, 62.422)]
#[test_case(ScanRate::Khz15, FORMAT_20_ROWS, 61.462)]
#[test_case(ScanRate::Khz24, FORMAT_25_ROWS_24_KHZ, 55.416)]
#[test_case(ScanRate::Khz24, FORMAT_20_ROWS_24_KHZ, 56.424)]
fn frames(scan_rate: ScanRate, format: [u8; 5], expected_rate: f64) {
    let program = [&display_program(format)[..], &[HALT]].concat();
    let (cycles, instructions) = measure_frames(scan_rate, &program);
    let rate = (CPU_FREQUENCY * FRAMES) as f64 / cycles as f64;
    assert!((rate - expected_rate).abs() < 0.001, "{rate}");

    // The CPU repeatedly fetches an opcode while it is halted.
    let bytes = (u64::from(format[1] & 0x3F) + 1) * 120 * FRAMES;
    assert_eq!(6 * bytes, cycles - (4 + 1) * instructions);
}

/// The character clock misses a dot of each line at 15 kHz while it synchronizes with the CRT controller, and two dots
/// at 24 kHz. The lines are then longer by as many dots.
#[test_case(ScanRate::Khz15, FORMAT_25_ROWS, 8 * 112, 1)]
#[test_case(ScanRate::Khz24, FORMAT_25_ROWS_24_KHZ, 8 * 106, 2)]
fn synchronization(scan_rate: ScanRate, format: [u8; 5], line: u32, missed_dots: u32) {
    let [free, synchronized] = [0x00, 0x08].map(|control| {
        let program = [&display_program(format)[..], &out(0x40, control), &[HALT]].concat();
        measure_frames(scan_rate, &program).0
    });
    let expected = f64::from(line + missed_dots) / f64::from(line);
    let ratio = synchronized as f64 / free as f64;
    assert!((ratio - expected).abs() < 0.00001, "{ratio}");
}

const FRAMES: u64 = 50;

/// Runs a program until it halts the CPU, then returns the numbers of clock cycles and of instructions in the next
/// frames.
fn measure_frames(scan_rate: ScanRate, program: &[u8]) -> (u64, u64) {
    let configuration = Configuration { scan_rate, ..Default::default() };
    let mut machine = machine_with_configuration(program, &[0; CHARACTER_ROM_SIZE], configuration);
    run(&mut machine);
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
    (end - start, instructions)
}
