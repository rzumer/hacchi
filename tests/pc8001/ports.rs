//! Tests of the memory map, of the I/O ports, of the serial links, of the expansion units and of the reset button.

use super::mk2::MK2;
use super::*;
use hacchi::cpu::register::{RegisterPairType, SingleRegisterType};
use hacchi::pc8001::{
    ExpansionUnit, ParallelInputs, ParallelOutputs, Pc8011, Pc8011ResetMode, RamCard,
    RamCardJumpers, SerialRate, PC8012_SLOTS, PC8013_SLOTS, PROM_SIZE,
};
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
fn registers(machine: &Pc8001) -> [u8; 3] {
    [SingleRegisterType::A, SingleRegisterType::B, SingleRegisterType::C]
        .map(|register| machine.cpu().registers[register])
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
/// it is. It neither takes the state of a machine that starts for a strobe, nor misses the first byte. Here, this byte
/// ends a command that begins before the machine is turned off, and that enhances the next character.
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
    let (byte, tape) = run(Tape::default(), Mode::Record);
    assert_eq!(None, byte);
    assert_eq!(Some(BYTE), run(tape.clone(), Mode::Play).0);

    // The signal changes 4800 times per second for a 1, and 2400 times for a 0. The motor starts and stops in the
    // middle of an interval. The one in which it starts can be the second one, as the first one is always low.
    let intervals = &tape.intervals()[2..tape.intervals().len() - 1];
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
fn link_program(data_port: u8, control_port: u8) -> Vec<u8> {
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
fn run_link(machine: &mut Pc8001, mut link: impl FnMut(&mut Pc8001) -> &mut Link) -> u64 {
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

/// Runs a program on a machine with a PC-8033, and returns the value of the A register.
fn run_with_pc8033(program: &[u8]) -> u8 {
    run(&mut machine_with_expansion(program, Expansion::Pc8033))
}

/// The PC-8033 activates EXTON, which clears bit 3 of port 40.
#[test]
fn pc8033_exton() {
    assert_eq!(0b1100_0111, run_with_pc8033(&[0xDB, 0x40, HALT]));
}

/// The 8255 of the PC-8033 is at ports FC to FF, in the mode that N-BASIC sets: port B is an output, which reads back
/// its latch, and port A an input, which reads high without a disk unit. Only the lower byte of the address is decoded.
#[test_case(0xFD, 0x5A; "port B")]
#[test_case(0xFC, 0xFF; "port A")]
fn pc8033_ports(port: u8, expected: u8) {
    #[rustfmt::skip]
    let program = [
        0x3E, 0x91,             // LD A, 0x91
        0xD3, 0xFF,             // OUT (0xFF), A
        0x3E, 0x5A,             // LD A, 0x5A
        0xD3, 0xFD,             // OUT (0xFD), A
        0x01, port, 0x12,       // LD BC, 0x1200 + port
        0xED, 0x78,             // IN A, (C)
        HALT,
    ];
    assert_eq!(expected, run_with_pc8033(&program));
}

/// Without an expansion unit, nothing answers at ports FC to FF.
#[test]
fn no_expansion_ports() {
    let program = [0x3E, 0x91, 0xD3, 0xFF, 0x3E, 0x5A, 0xD3, 0xFD, 0xDB, 0xFD, HALT];
    assert_eq!(0xFF, run(&mut machine(&program)));
}

/// A PC-8012-02 takes the writes to 0000-7FFF after a reset, and answers the reads once port E2 selects its bank. Port
/// E2 then reads 0 on the bit of this bank. A program that copies itself into the card keeps running when the card
/// replaces the ROM.
#[test]
fn pc8012_ram_card() {
    #[rustfmt::skip]
    let program = [
        0x21, 0x00, 0x00, // LD HL, 0x0000
        0x11, 0x00, 0x00, // LD DE, 0x0000
        0x01, 0x40, 0x00, // LD BC, 0x0040
        0xED, 0xB0,       // LDIR
        0x3E, 0x5A,       // LD A, 0x5A
        0x32, 0x00, 0x10, // LD (0x1000), A
        0x3E, 0x11,       // LD A, 0x11
        0xD3, 0xE2,       // OUT (0xE2), A
        0x3A, 0x00, 0x10, // LD A, (0x1000)
        0x47,             // LD B, A
        0xDB, 0xE2,       // IN A, (0xE2)
        0x4F,             // LD C, A
        0x3E, 0x10,       // LD A, 0x10
        0xD3, 0xE2,       // OUT (0xE2), A
        0x3A, 0x00, 0x10, // LD A, (0x1000)
        HALT,
    ];
    let mut ram_cards = [None; PC8012_SLOTS];
    ram_cards[0] = Some(RamCard::Pc8012_02(RamCardJumpers::bank(0)));
    let mut machine = machine_with_expansion(&program, Expansion::Pc8012 { ram_cards });
    run_until_halt(&mut machine);
    assert_eq!([0x00, 0x5A, 0xFE], registers(&machine));
}

/// Returns a program that copies the given instructions to C000 and runs them there, so that they can change what is
/// below 8000.
fn program_in_ram(instructions: &[u8]) -> Vec<u8> {
    #[rustfmt::skip]
    let mut program = vec![
        0x21, 0x0E, 0x00,       // LD HL, 0x000E
        0x11, 0x00, 0xC0,       // LD DE, 0xC000
        0x01, 0x00, 0x01,       // LD BC, 0x0100
        0xED, 0xB0,             // LDIR
        0xC3, 0x00, 0xC0,       // JP 0xC000
    ];
    program.extend(instructions);
    program
}

/// The jumpers of a PC-8012-02 can select different banks for reads and for writes. Port E2 reads 0 on the bit of the
/// first one.
#[test]
fn pc8012_02_jumpers() {
    #[rustfmt::skip]
    let instructions = [
        &out(0xE2, 0x40)[..],
        &[0x32, 0x00, 0x10],    // LD (0x1000), A
        &out(0xE2, 0x20),
        &[0x32, 0x00, 0x10],    // LD (0x1000), A
        &out(0xE2, 0x02),
        &[
            0x3A, 0x00, 0x10,   // LD A, (0x1000)
            0x47,               // LD B, A
            0xDB, 0xE2,         // IN A, (0xE2)
            HALT,
        ],
    ].concat();
    let mut ram_cards = [None; PC8012_SLOTS];
    ram_cards[0] = Some(RamCard::Pc8012_02(RamCardJumpers { read_bank: 1, write_bank: 2 }));
    let mut machine =
        machine_with_expansion(&program_in_ram(&instructions), Expansion::Pc8012 { ram_cards });
    run_until_halt(&mut machine);
    assert_eq!([0xFD, 0x40], registers(&machine)[..2]);
}

/// The values of port E3 that select each bank of PC-8801-02 cards 0 and 2, then a card that is not there.
pub const BANK_SELECTIONS: [u8; 9] = [0x00, 0x01, 0x02, 0x03, 0x08, 0x09, 0x0A, 0x0B, 0x04];

/// Writes to the banks of RAM at 0000-7FFF, and returns what is read back after each of these steps:
/// - Ports E2 and E3 after a reset, which lets the banks be written.
/// - Each of [`BANK_SELECTIONS`], which is written to the bank that it selects, followed by port E3.
/// - Port E2 while the last of them can be read.
/// - Port E2 while bank 1 can be read and the first of them written, and the contents of bank 1, which are 5A.
pub fn read_ram_banks(configuration: impl Into<Model>) -> Vec<u8> {
    let mut program = vec![0x21, 0x00, 0xD0]; // LD HL, 0xD000
    let read_port = |port: u8| [0xDB, port, 0x77, 0x23]; // IN A, (port); LD (HL), A; INC HL
    let read_variable = [0x3A, 0x00, 0x10, 0x77, 0x23]; // LD A, (0x1000); LD (HL), A; INC HL
    let write_variable = [0x32, 0x00, 0x10]; // LD (0x1000), A
    program.extend([read_port(0xE2), read_port(0xE3), out(0xE2, 0x10)].concat());
    for selection in BANK_SELECTIONS {
        program.extend(out(0xE3, selection));
        program.extend(write_variable);
    }
    program.extend(out(0xE2, 0x20));
    program.extend([0x3E, 0x5A]); // LD A, 0x5A
    program.extend(write_variable);
    program.extend(out(0xE2, 0x01));
    for selection in BANK_SELECTIONS {
        program.extend(out(0xE3, selection));
        program.extend(read_variable);
        program.extend(read_port(0xE3));
    }
    program.extend([read_port(0xE2), out(0xE3, 0x00), out(0xE2, 0x12), read_port(0xE2)].concat());
    program.extend(read_variable);
    program.push(HALT);

    let program = program_in_ram(&program);
    let mut machine = machine_with_configuration(&program, &[0; CHARACTER_ROM_SIZE], configuration);
    // The second time, the ports have other values before the reset.
    for _ in 0..2 {
        machine.set_reset_button(true);
        machine.set_reset_button(false);
        machine.step();
        run_until_halt(&mut machine);
    }
    (0xD000..0xD017).map(|address| machine.peek(address)).collect()
}

/// A PC-8801-02 has 4 banks. Port E3 selects one, along with the number of the card, and port E2 lets it be read and
/// written. A PC-8012-02 in bank 1 keeps its contents apart, and port E2 gives its state and that of the selected card.
/// When port E3 selects a card that is not there, the ROM is read, which holds 00, and port E3 gives FF.
#[test]
fn pc8801_02_ram_card() {
    let mut ram_cards = [None; PC8012_SLOTS];
    ram_cards[0] = Some(RamCard::Pc8801_02 { number: 0 });
    ram_cards[1] = Some(RamCard::Pc8801_02 { number: 2 });
    ram_cards[2] = Some(RamCard::Pc8012_02(RamCardJumpers::bank(1)));
    let results = read_ram_banks(Configuration {
        expansion: Some(Expansion::Pc8012 { ram_cards }),
        ..Configuration::default()
    });
    assert_eq!([0xEF, 0xF0], results[..2]);
    let mut expected = BANK_SELECTIONS.map(|selection| [selection, 0xF0 | selection]);
    expected[8] = [0x00, 0xFF];
    assert_eq!(expected.as_flattened(), &results[2..20]);
    assert_eq!([0xFF, 0xED, 0x5A], results[20..]);
}

/// The RAM of a PC-8011 takes the writes to 0000-7FFF in every mode, and replaces the ROM in mode 2, which an OUT to
/// port E2 selects. A program that copies itself into it keeps running when it replaces the ROM.
#[test]
fn pc8011_memory_modes() {
    #[rustfmt::skip]
    let program = [
        0x21, 0x00, 0x00, // LD HL, 0x0000
        0x11, 0x00, 0x00, // LD DE, 0x0000
        0x01, 0x40, 0x00, // LD BC, 0x0040
        0xED, 0xB0,       // LDIR
        0x3E, 0x5A,       // LD A, 0x5A
        0x32, 0x00, 0x10, // LD (0x1000), A
        0xD3, 0xE2,       // OUT (0xE2), A
        0x3A, 0x00, 0x10, // LD A, (0x1000)
        0x47,             // LD B, A
        0xD3, 0xE0,       // OUT (0xE0), A
        0x3A, 0x00, 0x10, // LD A, (0x1000)
        HALT,
    ];
    let expansion = Expansion::Pc8011 { reset_mode: Pc8011ResetMode::default(), memory_packs: 2 };
    let mut machine = machine_with_expansion(&program, expansion);
    run_until_halt(&mut machine);
    assert_eq!([0x00, 0x5A], registers(&machine)[..2]);
}

/// The PROMs of a PC-8011 are at 0000-1FFF in mode 1, in the place of the first ROM, and at 6000-7FFF in mode 3, which
/// an OUT to port E3 selects. The sockets that are empty leave the bus floating.
#[test]
fn pc8011_proms() {
    #[rustfmt::skip]
    let program = program_in_ram(&[
        0xD3, 0xE3,       // OUT (0xE3), A
        0x3A, 0x00, 0x60, // LD A, (0x6000)
        0x47,             // LD B, A
        0x3A, 0x00, 0x68, // LD A, (0x6800)
        0x4F,             // LD C, A
        0xD3, 0xE0,       // OUT (0xE0), A
        0x3A, 0x00, 0x60, // LD A, (0x6000)
        HALT,
    ]);
    let mut prom = [0; 0x800];
    prom[..program.len()].copy_from_slice(&program);
    let expansion = Expansion::Pc8011 { reset_mode: Pc8011ResetMode::Mode1, memory_packs: 0 };
    let configuration = Configuration { expansion: Some(expansion), ..Configuration::default() };
    let rom = [0x5A; ROM_SIZE];
    let mut machine = Pc8001::with_configuration(
        [None, None, None, Some(&rom)],
        &[0; CHARACTER_ROM_SIZE],
        configuration,
    );
    machine.set_expansion_proms(&prom);
    run_until_halt(&mut machine);
    assert_eq!([0x5A, program[0], 0xFF], registers(&machine));
}

/// A program for the PROM of an expansion unit, which loads A5 into A.
const PROM: [u8; 3] = [0x3E, 0xA5, HALT];

/// Runs the machine with the given PROM in an expansion unit, and with a program that loads 5A into A in the first ROM
/// of the PC-8001. Returns the value in A after power-on, which has to be the same after a reset.
fn run_after_reset(expansion: Expansion, prom: &[u8]) -> u8 {
    let mut rom = [0; ROM_SIZE];
    rom[..3].copy_from_slice(&[0x3E, 0x5A, HALT]);

    let configuration = Configuration { expansion: Some(expansion), ..Configuration::default() };
    let roms = [Some(&rom), None, None, None];
    let mut machine = Pc8001::with_configuration(roms, &[0; CHARACTER_ROM_SIZE], configuration);
    machine.set_expansion_proms(prom);
    run_until_halt(&mut machine);
    let value = machine.cpu().registers[SingleRegisterType::A];

    for is_pressed in [true, false] {
        machine.set_reset_button(is_pressed);
        machine.step();
    }
    run_until_halt(&mut machine);
    assert_eq!(value, machine.cpu().registers[SingleRegisterType::A]);
    value
}

/// Power-on and a reset give a PC-8011 the memory mode that it is set to.
#[test]
fn pc8011_reset_modes() {
    let modes = [
        (Pc8011ResetMode::Mode0, 0x5A),
        (Pc8011ResetMode::Mode1, 0xA5),
        (Pc8011ResetMode::Mode3, 0x5A),
    ];
    for (reset_mode, expected) in modes {
        let expansion = Expansion::Pc8011 { reset_mode, memory_packs: 0 };
        assert_eq!(expected, run_after_reset(expansion, &PROM));
    }
}

/// Power-on and a reset enable the PROM of a PC-8012 or of a PC-8013 if it has one.
#[test]
fn pc8012_prom_after_reset() {
    let pc8012 = Expansion::Pc8012 { ram_cards: [None; PC8012_SLOTS] };
    let pc8013 =
        Expansion::Pc8013 { ram_card: RamCardJumpers::bank(0), ram_cards: [None; PC8013_SLOTS] };
    for expansion in [pc8012, pc8013] {
        assert_eq!(0xA5, run_after_reset(expansion, &PROM));
        assert_eq!(0x5A, run_after_reset(expansion, &[]));
    }
}

/// A PC-8011 with a single memory pack has RAM at 0000-3FFF, and nothing at 4000-7FFF.
#[test]
fn pc8011_memory_packs() {
    #[rustfmt::skip]
    let program = [
        0x21, 0x00, 0x00, // LD HL, 0x0000
        0x11, 0x00, 0x00, // LD DE, 0x0000
        0x01, 0x40, 0x00, // LD BC, 0x0040
        0xED, 0xB0,       // LDIR
        0x3E, 0x5A,       // LD A, 0x5A
        0x32, 0xFF, 0x3F, // LD (0x3FFF), A
        0x32, 0x00, 0x40, // LD (0x4000), A
        0xD3, 0xE2,       // OUT (0xE2), A
        0x3A, 0xFF, 0x3F, // LD A, (0x3FFF)
        0x47,             // LD B, A
        0x3A, 0x00, 0x40, // LD A, (0x4000)
        HALT,
    ];
    let expansion = Expansion::Pc8011 { reset_mode: Pc8011ResetMode::default(), memory_packs: 1 };
    let mut machine = machine_with_expansion(&program, expansion);
    run_until_halt(&mut machine);
    assert_eq!([0xFF, 0x5A], registers(&machine)[..2]);
}

/// The PROM of a PC-8012 is at 0000-07FF while bit 0 of port E7 is 0, which disables the first ROM as a whole. The bus
/// floats at 0800-1FFF, and the second ROM stays.
#[test]
fn pc8012_prom() {
    #[rustfmt::skip]
    let program = program_in_ram(&[
        0xAF,             // XOR A
        0xD3, 0xE7,       // OUT (0xE7), A
        0x3A, 0xFF, 0x07, // LD A, (0x07FF)
        0x47,             // LD B, A
        0x3A, 0x00, 0x08, // LD A, (0x0800)
        0x4F,             // LD C, A
        0x3A, 0x00, 0x20, // LD A, (0x2000)
        0x57,             // LD D, A
        0x3E, 0x01,       // LD A, 0x01
        0xD3, 0xE7,       // OUT (0xE7), A
        0x3A, 0xFF, 0x07, // LD A, (0x07FF)
        HALT,
    ]);
    let mut rom = [0x5A; ROM_SIZE];
    rom[..program.len()].copy_from_slice(&program);
    let second_rom = [0x5A; ROM_SIZE];
    // The machine starts with the PROM if there is one, so it has the same program.
    let mut prom = [0xA5; PROM_SIZE];
    prom[..program.len()].copy_from_slice(&program);
    // The PROM of the PC-8013 is the same, beside its card.
    let units = [
        Expansion::Pc8012 { ram_cards: [None; PC8012_SLOTS] },
        Expansion::Pc8013 { ram_card: RamCardJumpers::bank(0), ram_cards: [None; PC8013_SLOTS] },
    ];
    for expansion in units {
        for (prom, expected) in [(&prom[..], 0xA5), (&[], 0xFF)] {
            let configuration =
                Configuration { expansion: Some(expansion), ..Configuration::default() };
            let mut machine = Pc8001::with_configuration(
                [Some(&rom), Some(&second_rom), None, None],
                &[0; CHARACTER_ROM_SIZE],
                configuration,
            );
            machine.set_expansion_proms(prom);
            run_until_halt(&mut machine);
            assert_eq!([0x5A, expected, 0xFF], registers(&machine));
            assert_eq!(0x5A, machine.cpu().registers[SingleRegisterType::D]);
        }
    }
}

/// The PROM of a PC-8013 gives way to its RAM card while the card can be read.
#[test]
fn pc8013_card_over_prom() {
    #[rustfmt::skip]
    let program = program_in_ram(&[
        &out(0xE7, 0x00)[..],
        &out(0xE2, 0x11),
        &[
            0x32, 0xFF, 0x07,   // LD (0x07FF), A
            0x3A, 0xFF, 0x07,   // LD A, (0x07FF)
            0x47,               // LD B, A
        ],
        &out(0xE2, 0x10),
        &[
            0x3A, 0xFF, 0x07,   // LD A, (0x07FF)
            HALT,
        ],
    ].concat());
    let expansion =
        Expansion::Pc8013 { ram_card: RamCardJumpers::bank(0), ram_cards: [None; PC8013_SLOTS] };
    let mut machine = machine_with_expansion(&program, expansion);
    machine.set_expansion_proms(&[0xA5; PROM_SIZE]);
    run_until_halt(&mut machine);
    assert_eq!([0xA5, 0x11], registers(&machine)[..2]);
}

/// Returns a program that counts the interrupts of a controller at C100, and the address of the loop in which it waits
/// for them. After the given setup, it sets interrupt mode 2 with a vector table at C000, and writes FF to port E4 and
/// the given mask to port E6. The handler writes the given status to port E4, as N-BASIC's handlers restore the level
/// that they interrupted.
pub fn interrupt_counter(setup: &[u8], vector: u8, mask: u8, status: u8) -> (Vec<u8>, u16) {
    const HANDLER: u16 = 0x0080;
    let mut program = vec![0xF3]; // DI
    program.extend(setup);
    #[rustfmt::skip]
    program.extend([
        0x31, 0x00, 0xFF,       // LD SP, 0xFF00
        0x3E, 0xC0,             // LD A, 0xC0
        0xED, 0x47,             // LD I, A
        0xED, 0x5E,             // IM 2
        0x21, HANDLER as u8, (HANDLER >> 8) as u8, // LD HL, HANDLER
        0x22, vector, 0xC0,     // LD (0xC000 + vector), HL
        0xAF,                   // XOR A
        0x32, 0x00, 0xC1,       // LD (0xC100), A
    ]);
    program.extend(out(0xE4, 0xFF));
    program.extend(out(0xE6, mask));
    let idle = program.len() as u16 + 1;
    program.extend([0xFB, 0x18, 0xFE]); // EI; JR -2
    program.resize(usize::from(HANDLER), 0);
    #[rustfmt::skip]
    program.extend([
        0xF5,                   // PUSH AF
        0x3A, 0x00, 0xC1,       // LD A, (0xC100)
        0x3C,                   // INC A
        0x32, 0x00, 0xC1,       // LD (0xC100), A
        0x3E, status,           // LD A, status
        0xD3, 0xE4,             // OUT (0xE4), A
        0xF1,                   // POP AF
        0xFB,                   // EI
        0xED, 0x4D,             // RETI
    ]);
    (program, idle)
}

/// Returns a program that sets interrupt mode 2, with its vector table at C000, then runs the given instructions. The
/// interrupt with the given vector runs the given handler.
fn program_with_handler(instructions: &[u8], vector: u8, handler: &[u8]) -> Vec<u8> {
    const HANDLER: u8 = 0x40;
    #[rustfmt::skip]
    let mut program = vec![
        0x31, 0x00, 0xFF,       // LD SP, 0xFF00
        0x3E, 0xC0,             // LD A, 0xC0
        0xED, 0x47,             // LD I, A
        0xED, 0x5E,             // IM 2
        0x21, HANDLER, 0x00,    // LD HL, HANDLER
        0x22, vector, 0xC0,     // LD (0xC000 + vector), HL
    ];
    program.extend(instructions);
    assert!(program.len() <= HANDLER.into());
    program.resize(HANDLER.into(), 0);
    program.extend(handler);
    program
}

/// A PC-8011 without RAM.
pub const PC8011: Expansion =
    Expansion::Pc8011 { reset_mode: Pc8011ResetMode::Mode0, memory_packs: 0 };

/// The real-time interrupt of the PC-8011 comes 600 times a second on level 2 of its first interrupt controller, whose
/// vector is 04. That of the PC-8012 is on level 0, with vector 00. A handler that writes the level of the interrupt
/// as the current status stops that level, so that it gets no other.
#[test_case(PC8011, 0x04, 0xFF, 59..=61; "PC-8011")]
#[test_case(Expansion::Pc8012 { ram_cards: [None; PC8012_SLOTS] }, 0x00, 0xFF, 59..=61; "PC-8012")]
#[test_case(PC8011, 0x04, 0x02, 1..=1; "PC-8011 level 2 stopped")]
fn real_time_interrupt(
    expansion: Expansion,
    vector: u8,
    status: u8,
    expected: std::ops::RangeInclusive<u8>,
) {
    let (program, idle) = interrupt_counter(&[], vector, 0x01, status);
    let mut machine = machine_with_expansion(&program, expansion);
    // A tenth of a second, from the end of the reset at power-on and of the setup.
    while machine.cpu().registers[RegisterPairType::PC] != idle {
        machine.step();
    }
    let start = machine.elapsed_cycles();
    while machine.elapsed_cycles() - start < CPU_FREQUENCY / 10 {
        machine.step();
    }
    assert!(expected.contains(&machine.peek(0xC100)), "{} interrupts", machine.peek(0xC100));
}

/// A write to port E4 that accepts a pending request gives an interrupt after the next instruction. The write starts
/// after the rising edge of T2, so the 8214 activates INT from TW to T3, and the CPU samples its INT input at the end
/// of this pulse, when the µPB8212 has yet to request the interrupt.
#[test_case(PC8011, 0x04; "PC-8011")]
#[test_case(Expansion::Pc8012 { ram_cards: [None; PC8012_SLOTS] }, 0x00; "PC-8012")]
fn accepted_pending_interrupt(expansion: Expansion, vector: u8) {
    #[rustfmt::skip]
    let instructions = [
        &out(0xE4, 0x00)[..],
        &out(0xE6, 0x01),
        &[
            // The real-time interrupt comes every 6656 cycles.
            0x06, 0x00,             // LD B, 0
            0x10, 0xFE,             // DJNZ $
            0x10, 0xFE,             // DJNZ $
            0x10, 0xFE,             // DJNZ $
            0xFB,                   // EI
        ],
        &out(0xE4, 0xFF),
        &[0x04, 0x04, 0x04, HALT],  // INC B; INC B; INC B; HALT
    ].concat();
    let program = program_with_handler(&instructions, vector, &[HALT]);
    let mut machine = machine_with_expansion(&program, expansion);
    run_until_halt(&mut machine);
    assert_eq!(1, machine.cpu().registers[SingleRegisterType::B]);
}

/// Returns the PC-8011 on the expansion bus of a machine.
pub fn pc8011(machine: &mut Pc8001) -> &mut Pc8011 {
    match machine.expansion() {
        Some(ExpansionUnit::Pc8011(unit)) => unit,
        _ => panic!("the machine has no PC-8011"),
    }
}

/// Port B0 reads 8 inputs and port B2 4, with the upper bits high. Port B1 writes 8 outputs and port B3 4, inverted.
#[test]
fn pc8011_parallel_ports() {
    #[rustfmt::skip]
    let program = [
        0xDB, 0xB0,             // IN A, (0xB0)
        0x47,                   // LD B, A
        0xDB, 0xB2,             // IN A, (0xB2)
        0x4F,                   // LD C, A
        0x3E, 0x5A,             // LD A, 0x5A
        0xD3, 0xB1,             // OUT (0xB1), A
        0x3E, 0x05,             // LD A, 0x05
        0xD3, 0xB3,             // OUT (0xB3), A
        HALT,
    ];
    let mut machine = machine_with_expansion(&program, PC8011);
    let unit = pc8011(&mut machine);
    assert_eq!(ParallelOutputs { data: 0, outputs: 0x0F }, unit.parallel_outputs());
    unit.set_parallel_inputs(ParallelInputs {
        data: 0x3C,
        inputs: 0x09,
        ..ParallelInputs::default()
    });
    run_until_halt(&mut machine);
    assert_eq!([0x3C, 0xF9], registers(&machine)[1..]);
    assert_eq!(
        ParallelOutputs { data: 0x5A, outputs: 0x0A },
        pc8011(&mut machine).parallel_outputs()
    );
}

/// Runs a program until it halts the CPU, with TxD of a serial channel of the PC-8011 connected to its RxD.
fn run_loopback(machine: &mut Pc8001, channel: usize) {
    while !machine.cpu().pins.halt.get() {
        machine.step();
        let unit = pc8011(machine);
        let rxd = unit.serial_outputs(channel).txd;
        unit.set_serial_inputs(channel, SerialInputs { rxd, ..SerialInputs::default() });
    }
}

/// The first serial channel receives the byte that it sends, when its TxD line is connected to its RxD line.
#[test]
fn pc8011_serial_loopback() {
    #[rustfmt::skip]
    let program = [
        0x3E, 0x4E,             // LD A, 0x4E: asynchronous, 8 bits, 1 stop bit, rate divided by 16
        0xD3, 0xC1,             // OUT (0xC1), A
        0x3E, 0x37,             // LD A, 0x37: transmitter and receiver enabled, RTS and DTR active
        0xD3, 0xC1,             // OUT (0xC1), A
        0x3E, 0xA5,             // LD A, 0xA5
        0xD3, 0xC0,             // OUT (0xC0), A
        0xDB, 0xC1,             // IN A, (0xC1)
        0xE6, 0x02,             // AND 0x02
        0x28, 0xFA,             // JR Z, -6
        0xDB, 0xC0,             // IN A, (0xC0)
        HALT,
    ];
    let mut machine = machine_with_expansion(&program, PC8011);
    run_loopback(&mut machine, 0);
    assert_eq!(0xA5, machine.cpu().registers[SingleRegisterType::A]);
    let outputs = pc8011(&mut machine).serial_outputs(0);
    assert!(outputs.rts && outputs.dtr);
}

/// A serial channel with nothing connected sees an idle line, so its receiver gets no character.
#[test]
fn pc8011_unconnected_serial_channel() {
    let mut program = [out(0xC1, 0x4E), out(0xC1, 0x37)].concat();
    program.extend([0xDB, 0xC1, 0x18, 0xFC]); // IN A, (0xC1); JR -4
    let mut machine = machine_with_expansion(&program, PC8011);
    let start = machine.elapsed_cycles();
    // A character lasts a thirtieth of a second at 300 baud.
    while machine.elapsed_cycles() - start < CPU_FREQUENCY / 10 {
        machine.step();
    }
    // DSR, TxEMPTY and TxRDY are active.
    assert_eq!(0x85, machine.cpu().registers[SingleRegisterType::A]);
}

/// A link on the second serial channel exchanges bytes with its USART at the rate of the channel, which the other
/// channel does not share.
#[test]
fn pc8011_serial_link() {
    let mut machine = machine_with_expansion(&link_program(0xC2, 0xC3), PC8011);
    pc8011(&mut machine).set_serial_rate(1, SerialRate::Baud4800);
    assert_eq!(SerialRate::Baud300, pc8011(&mut machine).serial_rate(0));
    pc8011(&mut machine).connect_serial_link(1);
    let spacing_cycles = run_link(&mut machine, |machine| pc8011(machine).serial_link(1).unwrap());
    let bit_cycles = CPU_FREQUENCY / 4800;
    assert!(spacing_cycles.abs_diff(10 * bit_cycles) < bit_cycles / 8, "{spacing_cycles}");
    assert!(pc8011(&mut machine).serial_link(0).is_none());
}

/// Lines 9 and 8 of the parallel connector request interrupts on levels 6 and 7 of the first interrupt controller. The
/// vector is twice the level.
#[test_case(ParallelInputs { int9: true, ..ParallelInputs::default() }, 0x0C; "line 9")]
#[test_case(ParallelInputs { int8: true, ..ParallelInputs::default() }, 0x0E; "line 8")]
fn pc8011_parallel_interrupts(inputs: ParallelInputs, vector: u8) {
    let instructions = [&out(0xE4, 0xFF)[..], &[0xFB, 0x18, 0xFE]].concat(); // EI; JR -2
    let program = program_with_handler(&instructions, vector, &[HALT]);
    let mut machine = machine_with_expansion(&program, PC8011);
    pc8011(&mut machine).set_parallel_inputs(inputs);
    for _ in 0..100 {
        machine.step();
    }
    // The program only halts in the handler.
    assert!(machine.cpu().pins.halt.get());
}

/// A byte received by a serial channel requests an interrupt until it is read, on level 4 for the first channel and on
/// level 5 for the second.
#[test_case(0, 0xC0, 0x08; "first channel")]
#[test_case(1, 0xC2, 0x0A; "second channel")]
fn pc8011_serial_interrupts(channel: usize, data: u8, vector: u8) {
    let control = data + 1;
    let mut instructions =
        [out(0xE4, 0xFF), out(control, 0x4E), out(control, 0x37), out(data, 0xA5)].concat();
    instructions.extend([0xFB, 0x18, 0xFE]); // EI; JR -2
    let handler = [0xDB, data, HALT]; // IN A, (data)
    let program = program_with_handler(&instructions, vector, &handler);
    let mut machine = machine_with_expansion(&program, PC8011);
    run_loopback(&mut machine, channel);
    assert_eq!(0xA5, machine.cpu().registers[SingleRegisterType::A]);
}
