//! Tests of the YM2203 of the PC-8001mkIISR.

use super::{mk2sr, SR_MODE};
use crate::expansion::program_with_handler;
use crate::ports::{registers, run};
use crate::*;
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
fn write(register: u8, data: u8) -> Vec<u8> {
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
