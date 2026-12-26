//! Tests of the IEEE-488 interface of the PC-8011.

use super::expansion::{pc8011, PC8011};
use super::ports::{run, WAIT};
use super::*;
use hacchi::cpu::register::RegisterPairType;
use hacchi::pc8001::Ieee488Switches;
use test_case::test_case;

const DATA_OUTPUT: u8 = 0xD0;
const DATA_INPUT: u8 = 0xD1;
const CONTROL_OUTPUT: u8 = 0xD2;
const PPI_CONTROL: u8 = 0xD3;
const CONTROL_INPUT: u8 = 0xD8;
const SWITCHES: u8 = 0xDA;
const NRFD_RELEASE: u8 = 0xDC;
const INTERRUPT_ENABLE: u8 = 0xDE;

/// The control word of the 8255 that makes ports A and C outputs, and port B an input.
const SETUP: [u8; 4] = out(PPI_CONTROL, 0x82);

/// The bits of the control signals.
const SRQ: u8 = 1 << 7;
const ATN: u8 = 1 << 6;
const NRFD: u8 = 1 << 1;

/// Writes values to ports, and returns the value that another port then reads.
fn write_then_read(writes: &[[u8; 4]], port: u8) -> u8 {
    let mut machine =
        machine_with_expansion(&[&writes.concat()[..], &[0xDB, port, HALT]].concat(), PC8011);
    run(&mut machine)
}

/// The inputs give the state of the lines, which are those that the interface drives when nothing else is connected.
#[test]
fn lines() {
    for value in (0..8).map(|bit| 1 << bit) {
        let writes = [SETUP, out(DATA_OUTPUT, value), out(CONTROL_OUTPUT, !value)];
        assert_eq!(value, write_then_read(&writes, DATA_INPUT));
        assert_eq!(!value, write_then_read(&writes, CONTROL_INPUT));
    }
}

/// The outputs of the 8255 are floating after a reset, which activates every line.
#[test]
fn reset() {
    assert_eq!(0xFF, write_then_read(&[], DATA_INPUT));
    assert_eq!(0xFF, write_then_read(&[], CONTROL_INPUT));
    assert_eq!(0x00, write_then_read(&[SETUP], DATA_INPUT));
    assert_eq!(0x00, write_then_read(&[SETUP], CONTROL_INPUT));
}

/// The switches give the address and the mode of the interface. Bits 6 and 7 are high.
#[test_case(0, false, 0xC0)]
#[test_case(12, false, 0xCC)]
#[test_case(12, true, 0xEC)]
fn switches(address: u8, is_slave: bool, expected: u8) {
    let mut machine = machine_with_expansion(&[0xDB, SWITCHES, HALT], PC8011);
    pc8011(&mut machine).set_ieee488_switches(Ieee488Switches { address, is_slave });
    assert_eq!(expected, run(&mut machine));
}

/// ATN activates NRFD when its interrupt is enabled, until the program releases it or disables the interrupt.
#[test]
fn nrfd_flip_flop() {
    let enable = |value| out(INTERRUPT_ENABLE, value);
    let start = [SETUP, enable(0x01), out(CONTROL_OUTPUT, ATN)];
    let read = |writes: &[[u8; 4]]| write_then_read(writes, CONTROL_INPUT);
    assert_eq!(ATN | NRFD, read(&start));
    assert_eq!(NRFD, read(&[&start[..], &[out(CONTROL_OUTPUT, 0)]].concat()));
    assert_eq!(ATN, read(&[&start[..], &[out(NRFD_RELEASE, 0)]].concat()));
    assert_eq!(ATN, read(&[&start[..], &[enable(0x02)]].concat()));
    assert_eq!(ATN, read(&[&start[..], &[enable(0x02), enable(0x01)]].concat()));
    assert_eq!(ATN, read(&[SETUP, enable(0x02), out(CONTROL_OUTPUT, ATN)]));
}

/// ATN and SRQ request an interrupt each time that they become active, with vectors 00 and 02, if port DE enables it at
/// that time. The program writes the given values to the ports in turn, and counts each interrupt.
#[test_case(&[(INTERRUPT_ENABLE, 0x03), (CONTROL_OUTPUT, ATN)], [1, 0]; "ATN")]
#[test_case(&[(INTERRUPT_ENABLE, 0x03), (CONTROL_OUTPUT, SRQ)], [0, 1]; "SRQ")]
#[test_case(&[(INTERRUPT_ENABLE, 0x03), (CONTROL_OUTPUT, ATN | SRQ)], [1, 1]; "both")]
#[test_case(&[(INTERRUPT_ENABLE, 0x02), (CONTROL_OUTPUT, ATN | SRQ)], [0, 1]; "ATN disabled")]
#[test_case(&[(INTERRUPT_ENABLE, 0x01), (CONTROL_OUTPUT, ATN | SRQ)], [1, 0]; "SRQ disabled")]
#[test_case(&[(CONTROL_OUTPUT, ATN | SRQ), (INTERRUPT_ENABLE, 0x03)], [0, 0]; "enabled later")]
#[test_case(
    &[(INTERRUPT_ENABLE, 0x03), (CONTROL_OUTPUT, SRQ), (CONTROL_OUTPUT, 0), (CONTROL_OUTPUT, SRQ)],
    [0, 2];
    "twice"
)]
fn interrupts(writes: &[(u8, u8)], expected: [u8; 2]) {
    const HANDLERS: [u8; 2] = [0x80, 0x90];
    #[rustfmt::skip]
    let mut program = vec![
        0x31, 0x00, 0xFF,       // LD SP, 0xFF00
        0x3E, 0xC0,             // LD A, 0xC0
        0xED, 0x47,             // LD I, A
        0xED, 0x5E,             // IM 2
        0x21, HANDLERS[0], 0x00, // LD HL, HANDLERS[0]
        0x22, 0x00, 0xC0,       // LD (0xC000), HL
        0x21, HANDLERS[1], 0x00, // LD HL, HANDLERS[1]
        0x22, 0x02, 0xC0,       // LD (0xC002), HL
        0x01, 0x00, 0x00,       // LD BC, 0
    ];
    program.extend([SETUP, out(0xE4, 0xFF)].concat());
    program.push(0xFB); // EI
    for (port, value) in writes {
        program.extend(out(*port, *value));
        program.extend(WAIT);
    }
    program.push(HALT);
    assert!(program.len() <= HANDLERS[0].into());
    // INC B for the first handler, or INC C for the second one.
    for (handler, increment) in HANDLERS.into_iter().zip([0x04, 0x0C]) {
        program.resize(handler.into(), 0);
        #[rustfmt::skip]
        program.extend([
            increment,
            0xF5,               // PUSH AF
            0x3E, 0xFF,         // LD A, 0xFF
            0xD3, 0xE4,         // OUT (0xE4), A
            0xF1,               // POP AF
            0xFB,               // EI
            0xED, 0x4D,         // RETI
        ]);
    }
    let mut machine = machine_with_expansion(&program, PC8011);
    run_until_halt(&mut machine);
    assert_eq!(u16::from_be_bytes(expected), machine.cpu().registers[RegisterPairType::BC]);
}
