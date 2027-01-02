//! Tests of the disk unit, of the printer, of the cassette interface and of the serial connector.

use super::ports::store;
use super::*;
use hacchi::disk_unit::{Model, Pc8031, ROM_SIZE as DISK_UNIT_ROM_SIZE};
use hacchi::pc8801::SerialRate;
use hacchi::printer::{Pc8023, Shape};
use hacchi::serial::SerialInputs;
use hacchi::tape::{Mode, Recorder, Tape};
use test_case::test_case;

const USART_DATA: u8 = 0x20;
const USART_CONTROL: u8 = 0x21;

/// Waits for about 30 ms.
#[rustfmt::skip]
const WAIT: [u8; 8] = [
    0x21, 0x00, 0x10, // LD HL, 0x1000
    0x2B,             // DEC HL
    0x7C,             // LD A, H
    0xB5,             // OR L
    0x20, 0xFB,       // JR NZ, -5
];

/// A disk unit clears bit 3 of port 40. Its 8255 exchanges bytes with the one at ports FC to FF: port B of each one goes
/// to port A of the other, and the upper half of port C of each one to the lower half of the other.
#[test]
fn disk_unit() {
    #[rustfmt::skip]
    let firmware = [
        &out(0xFF, 0x91)[..],   // Ports A and C0-C3 as inputs
        &[
            0xDB, 0xFC,         // IN A, (0xFC)
            0x2F,               // CPL
            0xD3, 0xFD,         // OUT (0xFD), A
            0xDB, 0xFE,         // IN A, (0xFE)
            0x07, 0x07, 0x07, 0x07, // RLCA x4
            0xD3, 0xFE,         // OUT (0xFE), A
            0x18, 0xF1,         // JR -15
        ],
    ]
    .concat();
    let mut rom = [0; DISK_UNIT_ROM_SIZE];
    rom[..firmware.len()].copy_from_slice(&firmware);

    #[rustfmt::skip]
    let program = [
        &store(0x40, 0xC000)[..],
        &out(0xFF, 0x91),
        &out(0xFD, 0x5A),
        &out(0xFE, 0x90),
        &[
            0x10, 0xFE,         // DJNZ -2
            0x10, 0xFE,         // DJNZ -2
        ],
        &store(0xFC, 0xC001),
        &store(0xFE, 0xC002),
        &[HALT],
    ]
    .concat();
    let mut machine = machine(&program);
    machine.connect_disk_unit(Pc8031::new(&rom, Model::default(), false));
    run(&mut machine);
    assert_eq!(0, machine.peek(0xC000) & 0x08);
    assert_eq!([0xA5, 0x99], [machine.peek(0xC001), machine.peek(0xC002)]);

    assert!(machine.disconnect_disk_unit().is_some());
    assert!(machine.disk_unit().is_none());
    machine.step();
}

/// A printer receives the byte of port 10 when bit 0 of port 40 is cleared, and is busy until it has taken it. It prints
/// the line once it has received a carriage return.
#[test]
fn printer() {
    let send = |byte| [out(0x10, byte), out(0x40, 0x00), out(0x40, 0x01)].concat();
    #[rustfmt::skip]
    let program = [
        &out(0x40, 0x01)[..],
        &send(b'A'),
        &store(0x40, 0xC000),
        &WAIT,
        &store(0x40, 0xC001),
        &send(b'\r'),
        &[HALT],
    ]
    .concat();
    let mut machine = machine(&program);
    machine.connect_printer(Pc8023::new(Default::default()));
    run(&mut machine);
    assert_eq!([1, 0], [0xC000, 0xC001].map(|address| machine.peek(address) & 0x01));
    (0..10).for_each(|_| machine.run_frame());
    let marks = machine.printer().unwrap().take_output().marks;
    assert_eq!(
        [Shape::Character(b'A')][..],
        marks.iter().map(|mark| mark.shape).collect::<Vec<_>>()
    );

    assert!(machine.disconnect_printer().is_some());
    assert!(machine.printer().is_none());
}

/// A byte that the USART sends through the cassette interface is recorded on a tape, and comes back when the tape is
/// played. Bit 4 of port 30 selects 1200 baud instead of 600.
#[test_case(0x08)]
#[test_case(0x18)]
fn tape(settings: u8) {
    const BYTE: u8 = 0x5A;
    let set_up = |command| {
        [out(0x30, settings), out(USART_CONTROL, 0xCE), out(USART_CONTROL, command)].concat()
    };
    let wait = |mask| [0xDB, USART_CONTROL, 0xE6, mask, 0x28, 0xFA]; // IN A, (0x21); AND mask; JR Z, -6

    // The tone has to last for long enough that the receiver sees an idle line before the byte.
    let send = [&set_up(0x11)[..], &WAIT, &WAIT, &out(USART_DATA, BYTE), &WAIT, &[HALT]].concat();
    let mut sender = machine(&send);
    let mut recorder = Recorder::new(Tape::blank(1));
    recorder.set_mode(Mode::Record);
    sender.connect_recorder(recorder);
    run(&mut sender);
    assert!(sender.is_tape_motor_on());
    let tape = sender.disconnect_recorder().unwrap().tape();

    let receive = [
        &set_up(0x14)[..],
        &WAIT,
        &[0xDB, USART_DATA], // Discard what was received while the tape had yet to start.
        &wait(0x02),
        &[0xDB, USART_DATA, HALT],
    ]
    .concat();
    let mut receiver = machine(&receive);
    let mut recorder = Recorder::new(tape);
    recorder.set_mode(Mode::Play);
    receiver.connect_recorder(recorder);
    assert_eq!(BYTE, run(&mut receiver));
}

/// The signal of the recorder stays connected while its motor is off, unlike on the PC-8001mkII. The machine does not
/// receive the signal that it sends, which bit 2 of port 30 holds at 1200 Hz here. This would clear bit 2 of port 40.
#[test]
fn received_tone_without_motor() {
    let program = [&out(0x30, 0x04)[..], &WAIT, &[0xDB, 0x40, HALT]].concat(); // IN A, (0x40)
    assert_eq!(0x04, run(&mut machine(&program)) & 0x04);
}

/// A byte that the USART sends through the serial connector comes back when its data lines are connected to each
/// other, at the rate of the jumper. Bit 5 of port 30 selects the connector, whether or not bit 4 is set. Bit 2 of port
/// 40 is then the inverse of the CD line.
#[test_case(0x20, SerialRate::Baud75, 75)]
#[test_case(0x20, SerialRate::Baud9600, 9600)]
#[test_case(0x30, SerialRate::Baud300, 300)]
fn serial_loopback(settings: u8, rate: SerialRate, baud_rate: u64) {
    const BYTE: u8 = 0xA5;
    #[rustfmt::skip]
    let program = [
        &out(0x30, settings)[..],
        // 8 bits, 2 stop bits and a clock of 16 times the rate
        &out(USART_CONTROL, 0xCE), &out(USART_CONTROL, 0x15),
        &WAIT,
        &[0xDB, USART_DATA], // Discard what was received before the line was idle.
        &out(USART_DATA, BYTE),
        &[0xDB, USART_CONTROL, 0xE6, 0x02, 0x28, 0xFA], // IN A, (0x21); AND 2; JR Z, -6
        &store(0x40, 0xC000),
        &[0xDB, USART_DATA, HALT],
    ]
    .concat();
    let mut machine = machine(&program);
    machine.set_serial_rate(rate);
    // The time for which the data line is high, which begins with the start bit.
    let mut spacing_cycles = 0;
    while !machine.cpu().pins.halt.get() {
        let start = machine.elapsed_cycles();
        machine.step();
        let rxd = machine.serial_outputs().txd;
        machine.set_serial_inputs(SerialInputs { rxd, cd: false, ..Default::default() });
        if rxd {
            spacing_cycles += machine.elapsed_cycles() - start;
        }
        assert!(machine.elapsed_cycles() < CPU_FREQUENCY, "nothing was received");
    }
    assert_eq!(BYTE, machine.cpu().registers[SingleRegisterType::A]);
    assert_eq!(0x04, machine.peek(0xC000) & 0x04);
    // The byte has 4 bits at 0, as does its start bit.
    let bit_cycles = CPU_FREQUENCY / baud_rate;
    assert!(spacing_cycles.abs_diff(5 * bit_cycles) < bit_cycles / 8, "{spacing_cycles}");
}
