//! Tests of the memory map, of the I/O ports, of the serial links and of the reset button.

use super::expansion::{pc8011, PC8011};
use super::mk2::{sr::MK2SR, MK2};
use super::*;
use hacchi::cpu::register::{RegisterPairType, SingleRegisterType};
use hacchi::pc8001::SerialRate;
use hacchi::printer::{Pc8023, Shape};
use hacchi::serial::{Link, SerialInputs};
use hacchi::tape::{Mode, Recorder, Tape};
use test_case::test_case;

/// A piece of program that waits for about 4 ms, which leaves the printer the time to acknowledge a byte:
/// LD HL, 0x0200; DEC HL; LD A, H; OR L; JR NZ, -5.
pub const WAIT: [u8; 8] = [0x21, 0x00, 0x02, 0x2B, 0x7C, 0xB5, 0x20, 0xFB];

/// Runs a program, then returns the value of the A register.
pub fn run(machine: &mut Pc8001) -> u8 {
    run_until_halt(machine);
    machine.cpu().registers[SingleRegisterType::A]
}

/// Returns the values of registers A, B and C.
pub fn registers(machine: &Pc8001) -> [u8; 3] {
    [SingleRegisterType::A, SingleRegisterType::B, SingleRegisterType::C]
        .map(|register| machine.cpu().registers[register])
}

/// With LPEN held high, the controller records just one position. Reading both coordinates clears LP.
#[test_case(Configuration::default(); "PC-8001")]
#[test_case(MK2; "PC-8001mkII")]
fn light_pen(configuration: impl Into<Model>) {
    let mut program = display_program(FORMAT_25_ROWS);
    let start = program.len() as u16;
    program.extend([0; 8]); // Give the controller time to latch the position.
    program.extend([0xDB, CRTC_COMMAND, 0x47]); // IN A,(51); LD B,A
    program.extend(out(CRTC_COMMAND, 0x60));
    program.extend([0xDB, CRTC_PARAMETER, 0xDB, CRTC_COMMAND, 0x4F]); // column, then status into C
    program.extend([0xDB, CRTC_PARAMETER, 0xDB, CRTC_COMMAND, HALT]); // row, then status into A
    let mut machine = machine_with_configuration(&program, &[0; CHARACTER_ROM_SIZE], configuration);
    while machine.cpu().registers[RegisterPairType::PC] != start {
        machine.step();
    }
    machine.set_light_pen(true);
    run_until_halt(&mut machine);
    let [after, before, between] = registers(&machine);
    assert_eq!(1, before & 1);
    assert_eq!(1, between & 1);
    assert_eq!(0, after & 1);
}

/// The lower half of the memory map belongs to ROM sockets, which can be empty, and the third quarter to RAM sockets,
/// which can be empty as well. The last quarter always has RAM.
#[test]
fn memory_map() {
    let mut machine = machine(&[
        0x3E, 0x12, // LD A, 0x12
        0x32, 0x00, 0x00, // LD (0x0000), A
        0x32, 0x00, 0x20, // LD (0x2000), A
        0x32, 0x00, 0x80, // LD (0x8000), A
        0x32, 0x00, 0xC0, // LD (0xC000), A
        0x32, 0xFF, 0xFF, // LD (0xFFFF), A
        HALT,
    ]);
    run_until_halt(&mut machine);

    assert_eq!(0x3E, machine.peek(0x0000));
    assert_eq!(0xFF, machine.peek(0x2000));
    assert_eq!(0xFF, machine.peek(0x8000));
    assert_eq!(0x12, machine.peek(0xC000));
    assert_eq!(0x12, machine.peek(0xFFFF));
}

/// Keys pull a bit of their row down. Rows are selected by A0-A3, and there are only 10 of them.
#[test_case(0x01, 0x7F; "row of the RETURN key")]
#[test_case(0x00, 0xFF; "other row")]
#[test_case(0x0A, 0xFF; "unused row")]
fn keyboard(port: u8, expected: u8) {
    let program = [0xDB, port, HALT]; // IN A, (port)
    let (row, column) = Keyboard::RETURN;
    let mut pressed = machine(&program);
    pressed.keyboard().set_key(row, column, true);
    assert_eq!(expected, run(&mut pressed));

    let mut released = machine(&program);
    released.keyboard().set_key(row, column, true);
    released.keyboard().set_key(row, column, false);
    assert_eq!(0xFF, run(&mut released));
}

/// The printer is busy and the expansion unit is absent when nothing is connected, and unused bits are floating.
/// The strobe signal of the printer sets bit 1 for as long as it is active, which is the case of a latch full of zeros.
/// Bit 2 is the data that the cassette interface receives, which is high until a tone of 1200 Hz comes in.
/// Port 40 is repeated up to port 4F.
#[test_case(0x40)]
#[test_case(0x4F)]
fn status(port: u8) {
    assert_eq!(0b1100_1111, run(&mut machine(&[0xDB, port, HALT])));
}

/// Bit 1 remains set after the strobe signal of the printer, until the printer acknowledges it or the machine is reset.
/// It is always set on the PC-8001mkII.
#[test_case(Configuration::default(), 0b1100_1101; "PC-8001")]
#[test_case(MK2, 0b1100_1111; "PC-8001mkII")]
fn printer_strobe(configuration: impl Into<Model>, expected: u8) {
    let program = [&out(0x40, 0x01)[..], &[0xDB, 0x40, HALT]].concat();
    let mut machine = machine_with_configuration(&program, &[0; CHARACTER_ROM_SIZE], configuration);
    assert_eq!(0b1100_1111, run(&mut machine));

    machine.set_reset_button(true);
    machine.set_reset_button(false);
    machine.step();
    assert_eq!(expected, run(&mut machine));
}

/// The DSR input of the USART is active when nothing is connected to the serial interface, and its transmitter is
/// empty.
#[test]
fn usart_status() {
    assert_eq!(0b1000_0101, run(&mut machine(&[0xDB, 0x21, HALT])));
}

/// The display starts at the end of the frame during which it was requested, which sets bit 4 of the status register of
/// the CRT controller. Vertical retraces are visible on bit 5 of port 40.
#[test]
fn crtc_status() {
    let mut program = display_program(FORMAT_25_ROWS);
    program.extend([0xDB, CRTC_COMMAND, 0x32, 0x00, 0xC0]); // IN A, (0x51); LD (0xC000), A
    program.extend([0xDB, 0x40, 0xE6, 0x20, 0x28, 0xFA]); // IN A, (0x40); AND 0x20; JR Z, -6
    program.extend([0xDB, CRTC_COMMAND, HALT]);

    let mut machine = machine(&program);
    assert_eq!(0x10, run(&mut machine));
    assert_eq!(0x00, machine.peek(0xC000));
}

/// A register of the DMA controller is read one byte at a time. It only moves on to the upper byte at the end of a read
/// cycle, however long the cycle lasts.
#[test]
fn dmac_register() {
    let mut program =
        [out(DMAC_CHANNEL_2_ADDRESS, 0x34), out(DMAC_CHANNEL_2_ADDRESS, 0x12)].concat();
    program.extend([0xDB, DMAC_CHANNEL_2_ADDRESS, 0x32, 0x00, 0xC0]); // IN A, (0x64); LD (0xC000), A
    program.extend([0xDB, DMAC_CHANNEL_2_ADDRESS, HALT]);

    let mut machine = machine(&program);
    assert_eq!(0x12, run(&mut machine));
    assert_eq!(0x34, machine.peek(0xC000));
}

/// The DMA controller has no register above port 68, so nothing drives the data bus while these ports are read.
#[test_case(0x68, 0x00)]
#[test_case(0x69, 0xFF)]
#[test_case(0x6F, 0xFF)]
fn dmac_ports(port: u8, expected: u8) {
    assert_eq!(expected, run(&mut machine(&[0xDB, port, HALT])));
}

/// Bit 5 of port 40 lets a tone of 2400 Hz reach the speaker. Its duty cycle is 50%.
#[test_case(0x20, 240; "on")]
#[test_case(0x00, 0; "off")]
fn speaker(control: u8, expected_periods: usize) {
    let mut machine = machine(&[&out(0x40, control)[..], &[HALT]].concat());
    run_until_halt(&mut machine);
    machine.speaker().take_samples();
    let start = machine.elapsed_cycles();
    while machine.elapsed_cycles() - start < 399_360 {
        machine.step();
    }

    let samples = machine.speaker().take_samples();
    assert_eq!(4800, samples.len());
    let periods = samples.windows(2).filter(|pair| pair[0] < 0.5 && pair[1] >= 0.5).count();
    assert_eq!(expected_periods, periods);
    let average = samples.iter().sum::<f32>() / samples.len() as f32;
    assert!((average - if control == 0 { 0.0 } else { 0.5 }).abs() < 0.01, "{average}");
}

/// A printer receives the byte of port 10 when bit 0 of port 40 is cleared. It is busy until it acknowledges the byte,
/// which takes 0.3 ms and clears bit 1. It prints the line once it has received a carriage return.
#[test]
fn printer() {
    #[rustfmt::skip]
    let program = [
        &out(0x40, 0x01)[..], &out(0x10, b'A'), &out(0x40, 0x00), &out(0x40, 0x01),
        &[0xDB, 0x40, 0x32, 0x00, 0xC0], // IN A, (0x40); LD (0xC000), A
        &WAIT,
        &[0xDB, 0x40, 0x32, 0x01, 0xC0], // IN A, (0x40); LD (0xC001), A
        &out(0x10, b'\r'), &out(0x40, 0x00), &out(0x40, 0x01),
        &WAIT,
        &[0xDB, 0x40, HALT],
    ]
    .concat();

    let mut machine = machine(&program);
    machine.connect_printer(Pc8023::new(Default::default()));
    // Bit 5 follows the vertical retrace, which comes and goes in the meantime.
    let last = run(&mut machine);
    let statuses = [machine.peek(0xC000), machine.peek(0xC001), last].map(|status| status & !0x20);
    assert_eq!([0b1100_1111, 0b1100_1100, 0b1100_1100], statuses);
    // The head takes 10 ms to go over the character, and the second frame is a whole one.
    (0..2).for_each(|_| machine.run_frame());
    let shapes: Vec<_> =
        machine.printer().unwrap().take_output().marks.iter().map(|mark| mark.shape).collect();
    assert_eq!(vec![Shape::Character(b'A')], shapes);

    // The printer can be taken away.
    assert!(machine.disconnect_printer().is_some());
    assert!(machine.printer().is_none());
}

/// A printer goes on when the machine is turned off and on: it prints what it has received, and its paper stays where
/// it is. It does not receive a byte from the strobe signal, which is active when a machine starts, and does not miss
/// the first byte that is sent. Here, this byte ends a command that begins before the machine is turned off, and that
/// enhances the next character.
#[test]
fn printer_with_its_own_power() {
    let send = |bytes: &[u8]| {
        let mut program = out(0x40, 0x01).to_vec();
        for byte in bytes {
            program.extend(
                [&out(0x10, *byte)[..], &out(0x40, 0x00), &out(0x40, 0x01), &WAIT].concat(),
            );
        }
        program.push(HALT);
        program
    };

    let mut machine = self::machine(&send(b"\nA\r\n\x1B"));
    machine.connect_printer(Pc8023::new(Default::default()));
    run(&mut machine);
    let mut printer = machine.disconnect_printer().unwrap();
    assert!(printer.take_output().marks.is_empty());

    let mut machine = self::machine(&send(b"!B\r"));
    machine.connect_printer(printer);
    run(&mut machine);
    let start = machine.elapsed_cycles();
    while machine.elapsed_cycles() < start + CPU_FREQUENCY {
        machine.step();
    }
    let marks = machine.printer().unwrap().take_output().marks;
    let marks: Vec<_> = marks.iter().map(|mark| (mark.shape, mark.y, mark.is_enhanced)).collect();
    assert_eq!(
        vec![(Shape::Character(b'A'), 24, false), (Shape::Character(b'B'), 48, true)],
        marks
    );
}

/// A byte that the USART sends through the cassette interface is recorded on a tape, and comes back when the tape is
/// played. Bit 3 of port 30 starts the motor of the recorder. Bits 4 and 5 select the cassette interface and its rate,
/// which the USART divides by 16.
#[test_case(Configuration::default(), 0x08, 600)]
#[test_case(Configuration::default(), 0x18, 300)]
#[test_case(MK2, 0x08, 600)]
#[test_case(MK2, 0x18, 1200)]
#[test_case(MK2SR, 0x08, 600)]
#[test_case(MK2SR, 0x18, 600)]
fn cassette_loopback(configuration: impl Into<Model>, settings: u8, baud_rate: usize) {
    const BYTE: u8 = 0x5A;
    const USART_DATA: u8 = 0x20;
    const USART_CONTROL: u8 = 0x21;

    #[rustfmt::skip]
    let program = [
        &out(0x30, settings)[..],
        // Reset the USART like N-BASIC does, then set it for 8 bits, 2 stop bits and a clock of 16 times the rate.
        &out(USART_CONTROL, 0x0E), &out(USART_CONTROL, 0x40), &out(USART_CONTROL, 0xCE),
        // Enable the transmitter and the receiver.
        &out(USART_CONTROL, 0x15),
        // Wait for about 30 ms, so that the receiver sees the tone of an idle line, then discard what it received.
        &[0x21, 0x00, 0x10, 0x2B, 0x7C, 0xB5, 0x20, 0xFB], // LD HL, 0x1000; DEC HL; LD A, H; OR L; JR NZ, -5
        &[0xDB, USART_DATA],
        &out(USART_DATA, BYTE),
        // Wait until a byte is received, which only happens while the tape plays.
        &[0xDB, USART_CONTROL, 0xE6, 0x02, 0x28, 0xFA], // IN A, (0x21); AND 2; JR Z, -6
        &[0xDB, USART_DATA, HALT],
    ]
    .concat();

    let model = configuration.into();
    let run = |tape: Tape, mode: Mode| {
        let mut recorder = Recorder::new(tape);
        recorder.set_mode(mode);
        let mut machine = machine_with_configuration(&program, &[0; CHARACTER_ROM_SIZE], model);
        machine.connect_recorder(recorder);
        while !machine.cpu().pins.halt.get() && machine.elapsed_cycles() < CPU_FREQUENCY / 4 {
            machine.step();
        }
        let is_received = machine.cpu().pins.halt.get();
        let byte = is_received.then_some(machine.cpu().registers[SingleRegisterType::A]);
        (byte, machine.disconnect_recorder().unwrap().tape())
    };
    let (byte, tape) = run(Tape::blank(10), Mode::Record);
    assert_eq!(None, byte);
    assert_eq!(Some(BYTE), run(tape.clone(), Mode::Play).0);

    // The signal changes 4800 times per second for a 1, and 2400 times for a 0. The motor starts and stops in the
    // middle of an interval. The one in which it starts can be the second one, as the first one is always low.
    // The last one is the rest of the tape.
    let intervals = &tape.intervals()[2..tape.intervals().len() - 2];
    assert!(intervals.iter().all(|interval| [832, 1664].contains(interval)), "{intervals:?}");
    // The byte has 4 bits at 0, as does its start bit.
    let space_intervals = intervals.iter().filter(|interval| **interval == 1664).count();
    assert_eq!(5 * 2400 / baud_rate, space_intervals);
}

/// The tape moves from the clock cycle in which bit 3 of port 30 is set to the one in which it is cleared. The
/// instructions that clear it take 22 cycles: LD A, 0; OUT (0x30), A.
#[test_case(Mode::Play)]
#[test_case(Mode::Record)]
fn tape_motor(mode: Mode) {
    let mut machine = machine(&[&out(0x30, 0x08)[..], &out(0x30, 0x00), &[HALT]].concat());
    let mut recorder = Recorder::new(Tape::from_intervals(vec![1000]));
    recorder.set_mode(mode);
    machine.connect_recorder(recorder);
    run_until_halt(&mut machine);
    assert_eq!(22, machine.disconnect_recorder().unwrap().position());
}

/// A change of the signal of the tape reaches the cassette interface in the clock cycle in which it takes place. The
/// first one ends a long interval, which clears bit 2 of port 40. IN A, (0x40) samples this bit 14 cycles after the
/// motor starts, so it only sees the changes that come before.
#[test]
fn tape_signal() {
    let program = [&out(0x30, 0x08)[..], &[0xDB, 0x40, HALT]].concat();
    for time in 1..30 {
        let mut machine = machine(&program);
        let mut recorder = Recorder::new(Tape::from_intervals(vec![time, 1000]));
        recorder.set_mode(Mode::Play);
        machine.connect_recorder(recorder);
        assert_eq!(time >= 14, run(&mut machine) & 0x04 != 0, "{time}");
    }
}

/// Each edge of the tape holds the counter that measures the next interval in reset for 7 clock cycles. If the counter
/// misses an edge of its clock, which has a period of 52 cycles, an interval of 24 periods is still a short one, which
/// sets bit 2 of port 40.
#[test]
fn tape_interval_reset() {
    let program = [&out(0x30, 0x08)[..], &WAIT, &[0xDB, 0x40, HALT]].concat(); // IN A, (0x40)
    let is_short = |phase: &u64| {
        let mut machine = machine(&program);
        let mut recorder = Recorder::new(Tape::from_intervals(vec![52 + phase, 24 * 52, 100_000]));
        recorder.set_mode(Mode::Play);
        machine.connect_recorder(recorder);
        run(&mut machine) & 0x04 != 0
    };
    assert_eq!(7, (0..52).filter(is_short).count());
}

/// The cassette interface does not take the end of the signal for an edge when the motor stops. The only edge of this
/// tape ends a long interval, which clears bit 2 of port 40. Another one would end a short interval, and set the bit.
#[test]
fn stopped_tape() {
    let program = [&out(0x30, 0x08)[..], &out(0x30, 0x00), &[0xDB, 0x40, HALT]].concat();
    let mut machine = machine(&program);
    let mut recorder = Recorder::new(Tape::from_intervals(vec![10, 1000]));
    recorder.set_mode(Mode::Play);
    machine.connect_recorder(recorder);
    assert_eq!(0, run(&mut machine) & 0x04);
}

/// While the motor of the recorder is off, the PC-8001mkII receives the signal that it sends. Bit 2 of port 30 holds
/// this signal at 1200 Hz, which clears bit 2 of port 40.
#[test_case(MK2, 0x00, 0x04)]
#[test_case(MK2, 0x04, 0x00)]
#[test_case(MK2, 0x0C, 0x04; "motor on")]
#[test_case(Configuration::default(), 0x04, 0x04; "PC-8001")]
fn received_tone_without_motor(configuration: impl Into<Model>, settings: u8, expected: u8) {
    let program = [&out(0x30, settings)[..], &WAIT, &[0xDB, 0x40, HALT]].concat(); // IN A, (0x40)
    let characters = [0; CHARACTER_ROM_SIZE];
    let mut machine = machine_with_configuration(&program, &characters, configuration.into());
    assert_eq!(expected, run(&mut machine) & 0x04);
}

/// The tape is heard while it plays and while it is recorded. The samples of the recorder have the same times as those
/// of the machine, which goes on without a recorder.
#[test]
fn tape_sound() {
    // Bit 2 of port 30 holds the signal that is recorded at 1200 Hz. The program then waits: JR -2.
    let mut machine = machine(&[&out(0x30, 0x0C)[..], &[0x18, 0xFE]].concat());
    for mode in [None, Some(Mode::Play), Some(Mode::Record)] {
        if let Some(mode) = mode {
            let mut recorder = Recorder::new(Tape::from_intervals(vec![1664; 1000]));
            recorder.set_mode(mode);
            machine.connect_recorder(recorder);
        }
        (0..6).for_each(|_| machine.run_frame());
        let samples = machine.recorder_speaker().take_samples();
        assert_eq!(machine.speaker().take_samples().len(), samples.len());
        // A tone of 1200 Hz has 40 samples per period.
        let periods = samples.windows(2).filter(|pair| pair[0] < 0.5 && pair[1] >= 0.5).count();
        let expected = if mode.is_some() { samples.len() / 40 } else { 0 };
        assert!(periods.abs_diff(expected) <= 1, "{mode:?}: {periods}");
    }
}

/// A byte that the USART sends through the serial connector comes back when its data lines are connected to each
/// other, at the rate of the jumper. Bit 5 of port 30 selects the connector, whether or not bit 4 is set on
/// a PC-8001mkII. The CD line is then bit 2 of port 40, which a PC-8001mkII inverts.
#[test_case(Configuration::default(), 0x20, SerialRate::Baud300, 300, 0)]
#[test_case(Configuration::default(), 0x20, SerialRate::Baud4800, 4800, 0)]
#[test_case(MK2, 0x20, SerialRate::Baud75, 75, 0x04)]
#[test_case(MK2, 0x20, SerialRate::Baud300, 300, 0x04)]
#[test_case(MK2, 0x20, SerialRate::Baud9600, 9600, 0x04)]
#[test_case(MK2, 0x30, SerialRate::Baud300, 300, 0x04)]
fn serial_loopback(
    configuration: impl Into<Model>,
    settings: u8,
    rate: SerialRate,
    baud_rate: u64,
    carrier: u8,
) {
    const BYTE: u8 = 0xA5;
    const USART_DATA: u8 = 0x20;
    const USART_CONTROL: u8 = 0x21;

    #[rustfmt::skip]
    let program = [
        &out(0x30, settings)[..],
        // Reset the USART, set it for 8 bits, 2 stop bits and a clock of 16 times the rate, and enable it.
        &out(USART_CONTROL, 0x0E), &out(USART_CONTROL, 0x40), &out(USART_CONTROL, 0xCE), &out(USART_CONTROL, 0x15),
        // Wait for about 30 ms, so that the receiver sees an idle line, then discard what it received.
        &[0x21, 0x00, 0x10, 0x2B, 0x7C, 0xB5, 0x20, 0xFB], // LD HL, 0x1000; DEC HL; LD A, H; OR L; JR NZ, -5
        &[0xDB, USART_DATA],
        &out(USART_DATA, BYTE),
        &[0xDB, USART_CONTROL, 0xE6, 0x02, 0x28, 0xFA], // IN A, (0x21); AND 2; JR Z, -6
        &[0xDB, 0x40, 0x32, 0x00, 0xC0], // IN A, (0x40); LD (0xC000), A
        &[0xDB, USART_DATA, HALT],
    ]
    .concat();

    let mut machine = machine_with_configuration(&program, &[0; CHARACTER_ROM_SIZE], configuration);
    machine.set_serial_rate(rate);
    // The time for which the data line is low, which begins with the start bit.
    let mut spacing_cycles = 0;
    while !machine.cpu().pins.halt.get() {
        let start = machine.elapsed_cycles();
        machine.step();
        let outputs = machine.serial_outputs();
        machine.set_serial_inputs(SerialInputs {
            rxd: outputs.txd,
            cd: false,
            ..Default::default()
        });
        // The line is high for a 0.
        if outputs.txd {
            spacing_cycles += machine.elapsed_cycles() - start;
        }
        assert!(machine.elapsed_cycles() < CPU_FREQUENCY, "nothing was received");
    }
    assert_eq!(BYTE, machine.cpu().registers[SingleRegisterType::A]);
    assert_eq!(carrier, machine.peek(0xC000) & 0x04);

    // The byte has 4 bits at 0, as does its start bit.
    let bit_cycles = CPU_FREQUENCY / baud_rate;
    assert!(spacing_cycles.abs_diff(5 * bit_cycles) < bit_cycles / 8, "{spacing_cycles}");
}

/// While nothing is connected to the serial connector, DSR and CD are high. DSR is then active in the status of the
/// USART, and CD is bit 2 of port 40, which a PC-8001mkII inverts.
#[test_case(Configuration::default(), 0x04)]
#[test_case(MK2, 0x00)]
fn unconnected_serial_connector(configuration: impl Into<Model>, carrier: u8) {
    #[rustfmt::skip]
    let program = [
        &out(0x30, 0x20)[..],
        &[0xDB, 0x40, 0x47, 0xDB, 0x21, HALT], // IN A, (0x40); LD B, A; IN A, (0x21)
    ]
    .concat();
    let mut machine = machine_with_configuration(&program, &[0; CHARACTER_ROM_SIZE], configuration);
    run_until_halt(&mut machine);
    assert_eq!(0x80, machine.cpu().registers[SingleRegisterType::A] & 0x80);
    assert_eq!(carrier, machine.cpu().registers[SingleRegisterType::B] & 0x04);
}

/// The PC-8001mkII does not send the data of the cassette interface to the serial connector, whose line stays low.
#[test_case(Configuration::default(), true)]
#[test_case(MK2, false)]
fn cassette_data_on_serial_connector(configuration: impl Into<Model>, is_sent: bool) {
    #[rustfmt::skip]
    let program = [
        &out(0x30, 0x00)[..],
        &out(0x21, 0x0E), &out(0x21, 0x40), &out(0x21, 0xCE), &out(0x21, 0x11),
        &[0xDB, 0x21, 0xE6, 0x01, 0x28, 0xFA], // IN A, (0x21); AND 1; JR Z, -6
        &out(0x20, 0x00),
        &[0x18, 0xFE], // JR -2
    ]
    .concat();
    let mut machine = machine_with_configuration(&program, &[0; CHARACTER_ROM_SIZE], configuration);
    let mut was_high = false;
    while machine.elapsed_cycles() < CPU_FREQUENCY / 5 {
        machine.step();
        was_high |= machine.serial_outputs().txd;
    }
    assert_eq!(is_sent, was_high);
}

/// The cassette interface of the PC-8001mkII can read a tape that is played too slowly or too fast, as long as its
/// counter of 76.8 kHz reaches 24 to 39 between two edges of the tone of 1200 Hz, and at most 23 with that of 2400 Hz.
/// At 1200 baud, it has to reach 28 to 35 and 12 to 19.
#[test_case(0x08, 600, 85)]
#[test_case(0x08, 600, 125)]
#[test_case(0x18, 1200, 93)]
#[test_case(0x18, 1200, 110)]
fn cassette_speed(settings: u8, baud_rate: u64, speed_percentage: u64) {
    const BYTE: u64 = 0x5A;
    #[rustfmt::skip]
    let program = [
        &out(0x30, settings)[..],
        &out(0x21, 0x0E), &out(0x21, 0x40), &out(0x21, 0xCE), &out(0x21, 0x14),
        &[0x21, 0x00, 0x10, 0x2B, 0x7C, 0xB5, 0x20, 0xFB], // LD HL, 0x1000; DEC HL; LD A, H; OR L; JR NZ, -5
        &[0xDB, 0x20], // Discard what was received while the tape had yet to start.
        &[0xDB, 0x21, 0xE6, 0x02, 0x28, 0xFA], // IN A, (0x21); AND 2; JR Z, -6
        &[0xDB, 0x21, 0x47, 0xDB, 0x20, HALT], // IN A, (0x21); LD B, A; IN A, (0x20)
    ]
    .concat();
    let mut machine = machine_with_configuration(&program, &[0; CHARACTER_ROM_SIZE], MK2);

    // The bits from the first one, after 200 bits of idle line.
    let bits =
        (0..200).map(|_| 1).chain([0]).chain((0..8).map(|bit| BYTE >> bit & 1)).chain([1; 20]);
    let intervals = bits.flat_map(|bit| {
        let edge_rate = if bit == 1 { 4800 } else { 2400 };
        let interval = CPU_FREQUENCY * 100 / (edge_rate * speed_percentage);
        std::iter::repeat_n(interval, (edge_rate / baud_rate) as usize)
    });
    let mut recorder = Recorder::new(Tape::from_intervals(intervals.collect()));
    recorder.set_mode(Mode::Play);
    machine.connect_recorder(recorder);
    while !machine.cpu().pins.halt.get() {
        machine.step();
        assert!(machine.elapsed_cycles() < CPU_FREQUENCY, "nothing was received");
    }
    assert_eq!(BYTE as u8, machine.cpu().registers[SingleRegisterType::A]);
    let errors = 0x38;
    assert_eq!(0, machine.cpu().registers[SingleRegisterType::B] & errors);
}

/// Returns a program that sets a USART for 7 data bits with even parity, sends H and i with their eighth bit set and
/// clear, then stores the two bytes that it receives, and its status, from address C000.
pub fn link_program(data_port: u8, control_port: u8) -> Vec<u8> {
    let wait = |mask| [0xDB, control_port, 0xE6, mask, 0x28, 0xFA]; // IN A, (control_port); AND mask; JR Z, -6
    [
        // Asynchronous, 7 data bits, even parity, 1 stop bit and a clock of 16 times the rate, as with INIT%1,&H7A,&H37
        // in N-BASIC. Then, enable the transmitter and the receiver, and activate RTS and DTR.
        &out(control_port, 0x7A)[..],
        &out(control_port, 0x37),
        &wait(0x01),
        &out(data_port, 0x80 | b'H'),
        &wait(0x01),
        &out(data_port, b'i'),
        &wait(0x02),
        &[0xDB, data_port, 0x32, 0x00, 0xC0], // IN A, (data_port); LD (0xC000), A
        &wait(0x02),
        &[0xDB, data_port, 0x32, 0x01, 0xC0], // IN A, (data_port); LD (0xC001), A
        &[0xDB, control_port, 0x32, 0x02, 0xC0, HALT], // IN A, (control_port); LD (0xC002), A
    ]
    .concat()
}

/// Runs a program from [`link_program`] while a link sends 00 and FF to the machine. Returns the time for which the
/// link has kept the data line of the machine spacing, in CPU clock cycles.
pub fn run_link(machine: &mut Pc8001, mut link: impl FnMut(&mut Pc8001) -> &mut Link) -> u64 {
    link(machine).send(&[0x00, 0xFF]);
    let mut spacing_cycles = 0;
    while !machine.cpu().pins.halt.get() {
        let start = machine.elapsed_cycles();
        machine.step();
        // The line is high for a 0.
        if link(machine).inputs().rxd {
            spacing_cycles += machine.elapsed_cycles() - start;
        }
        assert!(machine.elapsed_cycles() < CPU_FREQUENCY, "nothing was received");
    }

    // The machine has sent its bytes without their eighth bit, and received those of the link with the parity bit that
    // it expects. Only 7 bits of FF were sent.
    assert_eq!(vec![b'H', b'i'], link(machine).take_received());
    assert_eq!([0x00, 0x7F], [machine.peek(0xC000), machine.peek(0xC001)]);
    let errors = 0x38;
    assert_eq!(0, machine.peek(0xC002) & errors, "{:02X}", machine.peek(0xC002));
    spacing_cycles
}

/// A link on the serial connector exchanges bytes with the USART at the rate of the jumper, as if it were set for the
/// same format of characters.
#[test]
fn serial_link() {
    let program = [&out(0x30, 0x20)[..], &link_program(0x20, 0x21)].concat();
    let mut machine = machine(&program);
    machine.set_serial_rate(SerialRate::Baud1200);
    machine.connect_serial_link();
    let spacing_cycles = run_link(&mut machine, |machine| machine.serial_link().unwrap());

    // 00 has 7 bits at 0, with its start bit and its parity bit, and FF only has its start bit.
    let bit_cycles = CPU_FREQUENCY / 1200;
    assert!(spacing_cycles.abs_diff(10 * bit_cycles) < bit_cycles / 8, "{spacing_cycles}");

    // Once the link is gone, the lines are those that were set without it, which are all high here.
    machine.disconnect_serial_link();
    assert!(machine.serial_link().is_none());
}

/// Returns a program that receives a byte, gives the USART a command that turns off RTS or DTR for the time of several
/// characters, then turns them on again and receives another byte. It stores the first byte, the status of the USART at
/// the end of the pause and the second byte from address C000.
fn pause_program(data_port: u8, control_port: u8, pause_command: u8) -> Vec<u8> {
    #[rustfmt::skip]
    let receive = |address: u8| [
        0xDB, control_port, 0xE6, 0x02, 0x28, 0xFA, // IN A, (control_port); AND 2; JR Z, -6
        0xDB, data_port, 0x32, address, 0xC0,       // IN A, (data_port); LD (0xC000 + address), A
    ];
    #[rustfmt::skip]
    let pause = [
        0x01, 0x00, 0x20,                     // LD BC, 0x2000
        0x0B, 0x78, 0xB1, 0x20, 0xFB,         // DEC BC; LD A, B; OR C; JR NZ, -5
        0xDB, control_port, 0x32, 0x01, 0xC0, // IN A, (control_port); LD (0xC001), A
    ];
    [
        &out(control_port, 0x7A)[..],
        &out(control_port, 0x37),
        &receive(0),
        &out(control_port, pause_command),
        &pause,
        &out(control_port, 0x37),
        &receive(2),
        &[HALT],
    ]
    .concat()
}

/// Runs a program from [`pause_program`] while a link sends two bytes to the machine, which only receives the second
/// one after the pause.
fn run_pause(machine: &mut Pc8001, mut link: impl FnMut(&mut Pc8001) -> &mut Link) {
    link(machine).send(b"AB");
    while !machine.cpu().pins.halt.get() {
        machine.step();
        assert!(machine.elapsed_cycles() < CPU_FREQUENCY, "nothing was received");
    }
    assert_eq!([b'A', b'B'], [0xC000, 0xC002].map(|address| machine.peek(address) & 0x7F));
    assert_eq!(0, machine.peek(0xC001) & 0x02, "a byte was received during the pause");
}

/// A program pauses a link by turning off RTS or DTR.
#[test_case(0x17; "rts")]
#[test_case(0x35; "dtr")]
fn serial_link_pause(pause_command: u8) {
    let program = [&out(0x30, 0x20)[..], &pause_program(0x20, 0x21, pause_command)].concat();
    let mut machine = machine(&program);
    machine.set_serial_rate(SerialRate::Baud1200);
    machine.connect_serial_link();
    run_pause(&mut machine, |machine| machine.serial_link().unwrap());

    let mut machine = machine_with_expansion(&pause_program(0xC0, 0xC1, pause_command), PC8011);
    pc8011(&mut machine).connect_serial_link(0);
    run_pause(&mut machine, |machine| pc8011(machine).serial_link(0).unwrap());
}

/// Sets the time of the calendar, then reads it back. Its inputs are spread over ports 10 and 40.
#[test]
fn calendar() {
    const SHIFT: u8 = 1;
    const TIME_SET: u8 = 2;
    const TIME_READ: u8 = 3;
    // December 17, a Thursday, at 23:45:06
    const TIME: u64 = 0xC4_17_23_45_06;

    let command = |command: u8| {
        [out(0x10, command), out(0x40, 0b011), out(0x40, 0b001), out(0x40, 0b001)].concat()
    };
    let shift_clock = || [out(0x40, 0b101), out(0x40, 0b001)].concat();

    let mut program = command(SHIFT);
    for bit in 0..40 {
        program.extend(out(0x10, ((TIME >> bit & 1) as u8) << 3 | SHIFT));
        program.extend(shift_clock());
    }
    program.extend(command(TIME_SET));
    program.extend(command(TIME_READ));
    program.extend(command(SHIFT));
    // Leaving the time read mode takes up to 40 µs.
    for _ in 0..8 {
        program.extend(command(SHIFT));
    }
    for bit in 0..40 {
        program.extend([0xDB, 0x40, 0x32, bit, 0xC0]); // IN A, (0x40); LD (0xC000 + bit), A
        program.extend(shift_clock());
    }
    program.push(HALT);

    let mut machine = machine(&program);
    run_until_halt(&mut machine);
    let time =
        (0..40).fold(0, |time, bit| time | u64::from(machine.peek(0xC000 + bit) >> 4 & 1) << bit);
    assert_eq!(TIME, time, "expected {TIME:010X}, got {time:010X}");
}

/// The second bank of RAM, from address 8000, is only there in a machine with 32 KB. Its place reads as FF otherwise.
#[test_case(Ram::Kb16, 0xFF; "16 KB")]
#[test_case(Ram::Kb32, 0x5A; "32 KB")]
fn ram(ram: Ram, expected: u8) {
    #[rustfmt::skip]
    let program = [
        0x3E, 0x5A,       // LD A, 0x5A
        0x32, 0x00, 0x80, // LD (0x8000), A
        0x3A, 0xFF, 0xBF, // LD A, (0xBFFF)
        0x3A, 0x00, 0x80, // LD A, (0x8000)
        0x32, 0x00, 0xC0, // LD (0xC000), A
        HALT,
    ];
    let configuration = Configuration { ram, ..Configuration::default() };
    let mut machine = machine_with_configuration(&program, &[0; CHARACTER_ROM_SIZE], configuration);
    run_until_halt(&mut machine);
    assert_eq!(expected, machine.peek(0xC000));
    assert_eq!(expected, machine.peek(0x8000));
}

/// The CPU is held in reset for about 70 ms after the machine is powered on. Its first opcode fetch then triggers
/// the same pulse of about 20 µs as the reset button, after which the program starts over.
#[test]
fn power_on_reset() {
    let mut rom = [0; ROM_SIZE];
    rom[0] = HALT;
    let mut machine = Pc8001::new([Some(&rom), None, None, None], &[0; CHARACTER_ROM_SIZE]);
    let milliseconds =
        |machine: &Pc8001| 1000.0 * machine.elapsed_cycles() as f64 / CPU_FREQUENCY as f64;

    machine.step();
    let power_on = milliseconds(&machine);
    assert!((power_on - 70.0).abs() < 0.01, "{power_on} ms");

    machine.step();
    let pulse = milliseconds(&machine) - power_on;
    assert!((pulse - 0.020).abs() < 0.002, "{pulse} ms");
    assert!(!machine.cpu().pins.halt.get());

    machine.step();
    assert!(machine.cpu().pins.halt.get());
}

/// The reset button only takes effect once it is released. The CPU then starts over, and memory is preserved.
#[test]
fn reset_button() {
    // LD HL, 0xC000; INC (HL); LD SP, HL; HALT
    let mut machine = machine(&[0x21, 0x00, 0xC0, 0x34, 0xF9, HALT]);
    run_until_halt(&mut machine);
    assert_eq!(1, machine.peek(0xC000));

    machine.set_reset_button(true);
    for _ in 0..1000 {
        machine.step();
    }
    assert!(machine.cpu().pins.halt.get());
    assert_eq!(1, machine.peek(0xC000));

    machine.set_reset_button(false);
    machine.step();
    while machine.cpu().registers[RegisterPairType::PC] != 0 {
        machine.step();
    }
    assert!(!machine.cpu().pins.halt.get());
    run_until_halt(&mut machine);
    assert_eq!(2, machine.peek(0xC000));
}

/// A reset clears ports 10 and 40 of the PC-8001mkII. The tone of the speaker stops, and the strobe of the printer
/// begins with 00 on its data lines, rather than with the carriage return that would print the line. Port 30 keeps the
/// motor of the tape on. The PC-8001 does not clear any of them.
#[test_case(Configuration::default(), true; "PC-8001")]
#[test_case(MK2, false; "PC-8001mkII")]
fn reset_of_latches(configuration: impl Into<Model>, is_tone_kept: bool) {
    #[rustfmt::skip]
    let program = [
        // LD HL, 0xC000; INC (HL); LD A, (HL); DEC A; JR Z, 1; HALT, so that the rest only runs once
        &[0x21, 0x00, 0xC0, 0x34, 0x7E, 0x3D, 0x28, 0x01, HALT][..],
        &out(0x40, 0x01), &out(0x10, b'A'), &out(0x40, 0x00), &out(0x40, 0x21), &WAIT,
        &out(0x10, b'\r'), &out(0x30, 0x08), &[HALT],
    ]
    .concat();
    let mut machine = machine_with_configuration(&program, &[0; CHARACTER_ROM_SIZE], configuration);
    machine.connect_printer(Pc8023::new(Default::default()));
    let has_tone = |machine: &mut Pc8001| {
        run_until_halt(machine);
        machine.speaker().take_samples();
        (0..2).for_each(|_| machine.run_frame());
        machine.speaker().take_samples().iter().any(|sample| *sample > 0.5)
    };
    assert!(has_tone(&mut machine));

    machine.set_reset_button(true);
    machine.set_reset_button(false);
    machine.step();
    assert_eq!(is_tone_kept, has_tone(&mut machine));
    assert!(machine.is_tape_motor_on());
    assert!(machine.printer().unwrap().take_output().marks.is_empty());
}
