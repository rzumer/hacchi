//! Tests of the YM2203 of the PC-8001mkIISR.

use super::{mk2sr, SR_MODE};
use crate::expansion::program_with_handler;
use crate::ports::{registers, run};
use crate::*;
use hacchi::speaker::SAMPLE_RATE;
use test_case::test_case;

/// The ports of the chip. Reading the first one gives its status.
const ADDRESS: u8 = 0x44;
const DATA: u8 = 0x45;

/// The registers of timer B and of the control of the timers.
const TIMER_B: u8 = 0x26;
const TIMER_CONTROL: u8 = 0x27;
/// The value of the latter that starts timer B, lets it set its flag, and resets this flag.
const START_TIMER_B: u8 = 0b0010_1010;

/// The bit of port 33 that masks the interrupt, whose level is 4.
const MASK: u8 = 1 << 1;
const VECTOR: u8 = 4 << 1;

/// Returns instructions that write to a register of the chip, then wait for more than the 83 clock cycles that the chip
/// takes (YM2203 manual, p. 9).
pub fn write(register: u8, data: u8) -> Vec<u8> {
    let wait = [0x06, 0x08, 0x10, 0xFE]; // LD B, 8; DJNZ -2
    [out(ADDRESS, register), out(DATA, data), wait].concat()
}

/// Port 44 selects a register, and port 45 writes and reads it. A reset clears the registers.
#[test]
fn ports() {
    let mut program = out(ADDRESS, 0x02).to_vec();
    program.extend([0xDB, DATA, 0x47]); // IN A, (DATA); LD B, A
    program.extend(out(DATA, 0x5A));
    program.extend([0xDB, DATA, HALT]); // IN A, (DATA)
    let mut machine = mk2sr(&program);
    for _ in 0..2 {
        run_until_halt(&mut machine);
        assert_eq!([0x5A, 0x00], registers(&machine)[..2]);
        machine.set_reset_button(true);
        machine.set_reset_button(false);
        machine.step();
    }
}

/// The pins of the I/O ports of the chip are open. They read as high while they are inputs, and as the levels that the
/// chip gives them while they are outputs (YM2203 manual, p. 41).
#[test]
fn open_pins() {
    let mut program = [write(0x0E, 0x5A), write(0x0F, 0x3C)].concat();
    program.extend([0x21, 0x00, 0xC1]); // LD HL, 0xC100
    for directions in [0x3F, 0xFF] {
        program.extend(write(0x07, directions));
        for register in [0x0E, 0x0F] {
            program.extend(out(ADDRESS, register));
            program.extend([0xDB, DATA, 0x77, 0x23]); // IN A, (DATA); LD (HL), A; INC HL
        }
    }
    program.push(HALT);
    let mut machine = mk2sr(&program);
    run_until_halt(&mut machine);
    let values = [0xC100, 0xC101, 0xC102, 0xC103].map(|address| machine.peek(address));
    assert_eq!([0xFF, 0xFF, 0x5A, 0x3C], values);
}

/// Timer B overflows every 1152 * (256 - NB) clock cycles (YM2203 manual, p. 17), and interrupts the CPU each time that
/// it sets its flag. The interrupt only comes once if the handler does not reset the flag.
#[test_case(START_TIMER_B, 100; "flag reset")]
#[test_case(0b1010, 1; "flag not reset")]
fn timer_interrupts(control: u8, expected: u8) {
    const PERIOD: u64 = 1152 * 4;
    let mut instructions = [write(TIMER_B, 0xFC), write(TIMER_CONTROL, START_TIMER_B)].concat();
    instructions.extend(out(0xE4, 0xFF));
    instructions.extend([0xFB, 0x18, 0xFE]); // EI; JR -2
    let mut handler = [0x21, 0x00, 0xC1, 0x34].to_vec(); // LD HL, 0xC100; INC (HL)
    handler.extend([out(DATA, control), out(0xE4, 0xFF)].concat());
    handler.extend([0xFB, 0xED, 0x4D]); // EI; RETI
    let mut machine = mk2sr(&program_with_handler(&instructions, VECTOR, &handler));
    while machine.peek(0xC100) == 0 {
        machine.step();
    }
    let start = machine.elapsed_cycles();
    while machine.elapsed_cycles() - start < 199 * PERIOD / 2 {
        machine.step();
    }
    assert_eq!(expected, machine.peek(0xC100));
}

/// Bit 1 of port 33 masks the interrupt, which only comes once the mask ends if the flag of the timer is still set.
/// Port E4 keeps it waiting as well, and a mask that comes later does not cancel it. The values of these two ports are
/// given before and after the timer sets its flag.
#[test_case([0, 0xFF], [0, 0xFF], true; "enabled")]
#[test_case([MASK, 0xFF], [MASK, 0xFF], false; "masked")]
#[test_case([MASK, 0xFF], [0, 0xFF], true; "end of the mask")]
#[test_case([0, 4], [0, 4], false; "level 4 stopped")]
#[test_case([0, 4], [0, 5], true; "level 4 accepted again")]
#[test_case([0, 4], [MASK, 5], true; "masked while it waits")]
fn interrupt_mask(before: [u8; 2], after: [u8; 2], expected: bool) {
    let set_ports = |[mode, level]: [u8; 2]| [out(SR_MODE, mode), out(0xE4, level)].concat();
    let mut instructions = set_ports(before);
    instructions.extend([write(TIMER_B, 0xFF), write(TIMER_CONTROL, START_TIMER_B)].concat());
    instructions.extend([0xDB, ADDRESS, 0xE6, 0x02, 0x28, 0xFA]); // IN A, (ADDRESS); AND 2; JR Z, -6
    instructions.extend(set_ports(after));
    instructions.extend([0xFB, 0x00, HALT]); // EI; NOP
    let handler = [0x3E, 0x5A, HALT]; // LD A, 0x5A
    let mut machine = mk2sr(&program_with_handler(&instructions, VECTOR, &handler));
    assert_eq!(expected, run(&mut machine) == 0x5A);
}

/// Returns the samples of the speaker for a tenth of a second, after the program has written the given registers of the
/// chip and the given value of port 40.
fn samples(chip_registers: &[(u8, u8)], control: u8) -> Vec<f32> {
    // The first sample of the FM part after a reset is always the lowest one, which this leaves out.
    let mut program = [0x06, 0x00, 0x10, 0xFE].to_vec(); // LD B, 0; DJNZ -2
    program.extend(chip_registers.iter().flat_map(|&(register, data)| write(register, data)));
    program.extend(out(0x40, control));
    program.push(HALT);
    let mut machine = mk2sr(&program);
    run_until_halt(&mut machine);
    machine.speaker().take_samples();
    let start = machine.elapsed_cycles();
    while machine.elapsed_cycles() - start < CPU_FREQUENCY / 10 {
        machine.step();
    }
    machine.speaker().take_samples()
}

/// The note A4 of slot 4 of channel 1, the only one that sounds, at its full level.
pub const FM_NOTE: &[(u8, u8)] = &[
    (0xB0, 0x07), // Algorithm 7, where every slot is heard
    (0x3C, 0x01), // The frequency of the note
    (0x5C, 0x1F), // The shortest attack
    (0xA4, 0x24), // Block 4, F-number 1040
    (0xA0, 0x10),
    (0x28, 0x80), // The key of the slot
];

/// The register that turns the tones and the noise of the SSG off, so that the outputs of its channels stay at their
/// volume.
const NO_TONE: (u8, u8) = (0x07, 0x3F);

/// The amplifier adds up the sounds with the levels of the circuit of the PC-8801mkIISR. It turns the tone of port 40,
/// from 0 to 5.8 V, into 5.04 V, a channel of the SSG at its full volume (1.237 V) into 1.89 V, and a slot of the FM
/// part at its full level (0.623 V) into 3.90 V. The lowest and highest samples are given relative to the tone.
#[test_case(&[NO_TONE], 0x00, [0.0, 0.0]; "silence")]
#[test_case(&[NO_TONE], 0x20, [0.0, 1.0]; "tone of port 40")]
#[test_case(&[NO_TONE, (0x08, 0x0F)], 0x00, [0.374, 0.374]; "SSG")]
#[test_case(&[NO_TONE, (0x08, 0x0F), (0x09, 0x0F), (0x0A, 0x0F)], 0x00, [1.123, 1.123]; "three channels")]
#[test_case(&[NO_TONE, (0x08, 0x0F)], 0x20, [0.374, 1.374]; "SSG and tone")]
#[test_case(FM_NOTE, 0x00, [-0.386, 0.386]; "FM")]
fn levels(chip_registers: &[(u8, u8)], control: u8, expected: [f32; 2]) {
    let samples = samples(chip_registers, control);
    assert_eq!(4800, samples.len());
    let lowest = samples.iter().copied().fold(f32::INFINITY, f32::min);
    let highest = samples.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let differences = [lowest - expected[0], highest - expected[1]];
    assert!(differences.iter().all(|difference| difference.abs() < 0.006), "{lowest} to {highest}");
}

/// The clock of the chip is that of the CPU. The tone of the SSG has a period of 32 * TP clock cycles (YM2203 manual,
/// p. 40), and that of the FM part 72 * 2^20 / (F * 2^(block - 1)) (p. 34).
#[test_case(&[(0x07, 0x3E), (0x08, 0x0F), (0x00, 0x1C), (0x01, 0x01)], 3_993_600.0 / 32.0 / 284.0; "SSG")]
#[test_case(FM_NOTE, 3_993_600.0 / 72.0 * 1040.0 * 8.0 / 1_048_576.0; "FM")]
fn frequencies(chip_registers: &[(u8, u8)], expected: f64) {
    let frequency = frequency(&samples(chip_registers, 0));
    assert!((frequency / expected - 1.0).abs() < 0.001, "{frequency} Hz");
}

/// Returns the frequency of a tone, in Hz, from its rising edges, which are interpolated between two samples.
pub fn frequency(samples: &[f32]) -> f64 {
    let average = samples.iter().sum::<f32>() / samples.len() as f32;
    let edges: Vec<f64> = samples
        .windows(2)
        .enumerate()
        .filter(|(_, pair)| pair[0] < average && pair[1] >= average)
        .map(|(index, pair)| index as f64 + f64::from((average - pair[0]) / (pair[1] - pair[0])))
        .collect();
    SAMPLE_RATE as f64 * (edges.len() - 1) as f64 / (edges[edges.len() - 1] - edges[0])
}
