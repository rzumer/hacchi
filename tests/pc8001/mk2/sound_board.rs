//! Tests of the sound boards, through programs that use their ports.

use super::sr::sound::frequency;
use super::*;
use crate::expansion::program_with_handler;
use crate::n_basic::{boot_with_configuration, run_tape, type_text};
use hacchi::pc8001::Mk2SrConfiguration;
use hacchi::sound_board::{Model as SoundBoard, Ports};
use hacchi::tape::{Mode, Recorder, Tape};
use std::fs;
use test_case::test_case;

const PC8801_10: Mk2Card = Mk2Card::SoundBoard(SoundBoard::Pc8801_10);

/// The number of clock cycles that a byte takes on a MIDI cable: 10 bits at 31,250 baud, rounded down.
const MIDI_BYTE: u64 = 10 * CPU_FREQUENCY / 31_250;

/// Returns a machine whose slots have a sound board at each of the given ports.
fn machine_with_boards(program: &[u8], ports: [Option<Ports>; MK2_SLOTS]) -> Pc8001 {
    let cards =
        ports.map(|ports| ports.map(|ports| Mk2Card::SoundBoard(SoundBoard::Gsx8800(ports))));
    let configuration = Mk2Configuration { cards, ..MK2 };
    machine_with_configuration(program, &[0; CHARACTER_ROM_SIZE], configuration)
}

/// Each chip has its own registers at its own ports, which is how software can look for a board. A reset clears them.
#[test]
fn ports() {
    #[rustfmt::skip]
    let program = [
        0x21, 0x00, 0xC1,       // LD HL, 0xC100
        0x0E, 0xA0,             // LD C, 0xA0
        0xAF,                   // XOR A
        0xED, 0x79,             // OUT (C), A
        0x0C,                   // INC C
        0xED, 0xA2,             // INI
        0x79,                   // LD A, C
        0xED, 0x79,             // OUT (C), A
        0x0C,                   // INC C
        0xFE, 0xA7,             // CP 0xA7
        0x20, 0xF1,             // JR NZ, -15
        0x0E, 0xA1,             // LD C, 0xA1
        0xED, 0xA2,             // INI
        0x0C,                   // INC C
        0x0C,                   // INC C
        0x3E, 0xA9,             // LD A, 0xA9
        0xB9,                   // CP C
        0x20, 0xF7,             // JR NZ, -9
        HALT,
    ];
    use Ports::*;
    for (ports, values) in [
        ([None, None], [0xFF; 4]),
        ([Some(A0), None], [0xA1, 0xA3, 0xFF, 0xFF]),
        ([None, Some(A4)], [0xFF, 0xFF, 0xA5, 0xA7]),
        ([Some(A4), Some(A0)], [0xA1, 0xA3, 0xA5, 0xA7]),
    ] {
        let mut machine = machine_with_boards(&program, ports);
        for _ in 0..2 {
            run_until_halt(&mut machine);
            let read = |address| std::array::from_fn(|index| machine.peek(address + index as u16));
            let initial = values.map(|value| if value == 0xFF { 0xFF } else { 0 });
            assert_eq!([initial, values], [read(0xC100), read(0xC104)]);
            machine.set_reset_button(true);
            machine.set_reset_button(false);
            machine.step();
        }
    }
}

/// A read of the port that selects a register has the chip take its number from the bus, which nothing drives, so that
/// no register is selected any more.
#[test]
fn address_read() {
    let mut program = [out(0xA0, 0), out(0xA1, 0x5A)].concat();
    program.extend([0xDB, 0xA1, 0x47]); // IN A, (0xA1); LD B, A
    program.extend([0xDB, 0xA0, 0x4F]); // IN A, (0xA0); LD C, A
    program.extend([0xDB, 0xA1, HALT]); // IN A, (0xA1)
    let mut machine = machine_with_boards(&program, [Some(Ports::A0), None]);
    run_until_halt(&mut machine);
    assert_eq!([0xFF, 0x5A, 0xFF], registers(&machine));
}

/// Each chip plays through the speaker of its own board. The chips count half of the CPU clock, so a tone has the
/// frequency of 1.9968 MHz divided by 16 * TP. The boards always have as many samples as the speaker of the machine.
#[test_case(0xA0, 0; "first chip")]
#[test_case(0xA2, 0; "second chip")]
#[test_case(0xA4, 1; "third chip")]
#[test_case(0xA6, 1; "fourth chip")]
fn tone(port: u8, expected_board: usize) {
    const PERIOD: u8 = 100;
    const SAMPLE_RATE: u64 = 44_100;
    let mut program = Vec::new();
    for (register, data) in [(0, PERIOD), (7, 0x3E), (8, 0x0F)] {
        program.extend([out(port, register), out(port + 1, data)].concat());
    }
    program.push(HALT);
    let mut machine = machine_with_boards(&program, [Some(Ports::A0), Some(Ports::A4)]);
    run_until_halt(&mut machine);
    machine.speaker().set_sample_rate(SAMPLE_RATE);
    machine
        .sound_boards()
        .iter_mut()
        .for_each(|board| board.speaker().set_sample_rate(SAMPLE_RATE));

    let mut samples = [Vec::new(), Vec::new()];
    for frame in 0..100 {
        run_frames(&mut machine, 1);
        let count = machine.speaker().take_samples().len();
        for (samples, board) in samples.iter_mut().zip(machine.sound_boards()) {
            assert!(board.take_stereo_samples().is_none());
            let new_samples = board.speaker().take_samples();
            assert_eq!(count, new_samples.len(), "frame {frame}");
            samples.extend(new_samples);
        }
    }
    assert!(samples[1 - expected_board].iter().all(|&sample| sample == 0.0));
    let frequency = frequency(&samples[expected_board]) * SAMPLE_RATE as f64 / 48_000.0;
    let expected = 1_996_800.0 / 16.0 / f64::from(PERIOD);
    assert!((frequency / expected - 1.0).abs() < 0.001, "{frequency} Hz");
}

/// The initialization of the USART of a PC-8801-10 by N80SR-BASIC (ROM 63D8): 8 data bits, no parity and 1 stop bit,
/// with a clock factor of 16.
const MIDI_SETUP: [u8; 6] = [0x00, 0x00, 0x00, 0x40, 0x6E, 0x15];

/// Returns a machine that runs a program after this initialization, with a PC-8801-10 that has MIDI cables.
fn machine_with_midi(program: &[u8]) -> Pc8001 {
    let mut program = [MIDI_SETUP.map(|data| out(0xC3, data)).concat(), program.to_vec()].concat();
    program.push(HALT);
    let cards = [None, Some(PC8801_10)];
    let configuration = Mk2Configuration { cards, ..MK2 };
    let mut machine = machine_with_configuration(&program, &[0; CHARACTER_ROM_SIZE], configuration);
    machine.sound_boards()[0].midi().unwrap().set_connected(true);
    machine
}

/// Plays a different tone on each of the selected chips of a PC-8801-10.
fn playing_board(voice: u8, enabled: [bool; 2]) -> Pc8001 {
    let mut program = Vec::new();
    for (port, period, on) in [(0xA0, 100, enabled[0]), (0xA2, 200, enabled[1])] {
        if on {
            let mixer = 0x3F ^ (1 << voice);
            for (register, data) in [(2 * voice, period), (7, mixer), (8 + voice, 0x0F)] {
                program.extend([out(port, register), out(port + 1, data)].concat());
            }
        }
    }
    let mut machine = machine_with_midi(&program);
    run_until_halt(&mut machine);
    machine
}

/// Stereo follows the ports, and the same output through the speaker is the sum of the two chips.
#[test_case(0; "voice A")]
#[test_case(1; "voice B")]
#[test_case(2; "voice C")]
fn stereo(voice: u8) {
    for enabled in [[true, false], [false, true], [true, true]] {
        let mut machine = playing_board(voice, enabled);
        let mut reference = playing_board(voice, enabled);
        for rate in [44_100, 48_000] {
            for m in [&mut machine, &mut reference] {
                m.speaker().set_sample_rate(rate);
                m.sound_boards()[0].speaker().set_sample_rate(rate);
                run_frames(m, 2);
            }
            let samples = machine.sound_boards()[0].take_stereo_samples().unwrap();
            assert_eq!(samples.len(), machine.speaker().take_samples().len());
            assert!(machine.sound_boards()[0].speaker().take_samples().is_empty());
            for (channel, on) in enabled.into_iter().enumerate() {
                assert_eq!(on, samples.iter().any(|pair| pair[channel] != 0.0));
            }
            assert_eq!(
                reference.sound_boards()[0].speaker().take_samples(),
                samples.iter().map(|[a, b]| a + b).collect::<Vec<_>>()
            );
        }
    }
}

#[cfg(feature = "state")]
#[test]
fn stereo_state() {
    let mut machine = playing_board(0, [true; 2]);
    run_frames(&mut machine, 1);
    machine.step();
    let state = machine.save_state();
    let play = |m: &mut Pc8001| {
        run_frames(m, 1);
        m.sound_boards()[0].take_stereo_samples().unwrap()
    };
    let before = play(&mut machine);
    machine.load_state(&state).unwrap();
    assert_eq!(before, play(&mut machine));
}

/// Bytes follow each other at the rate of MIDI. Those that are sent without a cable are lost.
#[test]
fn midi_output() {
    #[rustfmt::skip]
    let program = [
        0x21, 0x40, 0x00,       // LD HL, 0x40
        0x06, 0x10,             // LD B, 16
        0xDB, 0xC3,             // IN A, (0xC3)
        0xE6, 0x01,             // AND 1
        0x28, 0xFA,             // JR Z, -6
        0x0E, 0xC2,             // LD C, 0xC2
        0xED, 0xA3,             // OUTI
        0x20, 0xF4,             // JR NZ, -12
    ];
    let mut machine = machine_with_midi(&program);
    run_until_halt(&mut machine);
    run_frames(&mut machine, 1);
    let bytes = machine.sound_boards()[0].midi().unwrap().take_sent();
    let expected: Vec<_> = (0x40..0x50).map(|address| machine.peek(address)).collect();
    assert_eq!(expected, bytes.iter().map(|byte| byte.data).collect::<Vec<_>>());
    let duration = bytes[15].time - bytes[0].time;
    assert!(duration.abs_diff(15 * 10 * CPU_FREQUENCY / 31_250) <= 1, "{duration}");
    assert!(bytes.iter().all(|byte| byte.time < machine.elapsed_cycles()));

    let mut machine = machine_with_midi(&program);
    machine.sound_boards()[0].midi().unwrap().set_connected(false);
    run_until_halt(&mut machine);
    run_frames(&mut machine, 1);
    machine.sound_boards()[0].midi().unwrap().set_connected(true);
    run_frames(&mut machine, 1);
    assert!(machine.sound_boards()[0].midi().unwrap().take_sent().is_empty());
}

/// Software receives bytes through port C2 once RxRDY, bit 1 of port C3, is active. They come at the time that they were
/// sent for, or at once if it has passed. A byte lasts for 10 bits.
#[test]
fn midi_input() {
    #[rustfmt::skip]
    let program = [
        0x21, 0x00, 0xC1,       // LD HL, 0xC100
        0x06, 0x03,             // LD B, 3
        0xDB, 0xC3,             // IN A, (0xC3)
        0xE6, 0x02,             // AND 2
        0x28, 0xFA,             // JR Z, -6
        0x0E, 0xC2,             // LD C, 0xC2
        0xED, 0xA2,             // INI
        0x20, 0xF4,             // JR NZ, -12
    ];
    const TIME: u64 = 500_000;
    let mut machine = machine_with_midi(&program);
    let midi = machine.sound_boards()[0].midi().unwrap();
    midi.send(0, &[0x90]);
    midi.send(TIME, &[0x3C, 0x7F]);
    let mut times = Vec::new();
    for address in 0xC100..0xC103 {
        while machine.peek(address) == 0 {
            machine.step();
        }
        times.push(machine.elapsed_cycles());
    }
    assert_eq!([0x90, 0x3C, 0x7F], [0xC100, 0xC101, 0xC102].map(|address| machine.peek(address)));
    // The program waits for the first byte from the end of the power-on reset, and needs a few instructions to take it.
    let is_after = |time: u64, start: u64| (0..200).contains(&(time as i64 - start as i64));
    assert!(times[0] < TIME && is_after(times[1], TIME + MIDI_BYTE * 19 / 20), "{times:?}");
    assert!(is_after(times[2], TIME + MIDI_BYTE * 39 / 20), "{times:?}");
}

/// The timer of a PC-8801-10 interrupts a PC-8001mkII at level 3 when counter 0 ends in mode 0. It counts half of the
/// CPU clock, and starts again when the handler writes a new count. The interrupt is not connected on a PC-8001mkIISR.
#[test_case(Mk2Configuration { cards: [Some(PC8801_10), None], ..MK2 }, 100; "PC-8001mkII")]
#[test_case(Mk2SrConfiguration { card: Some(PC8801_10), ..MK2SR }, 0; "PC-8001mkIISR")]
fn timer_interrupts(configuration: impl Into<Model>, expected: u8) {
    /// The count, and the number of clock cycles that it lasts.
    const COUNT: [u8; 2] = 1000u16.to_le_bytes();
    const DURATION: u64 = 2 * 1000;
    let start_timer = [out(0xC7, 0x30), out(0xC4, COUNT[0]), out(0xC4, COUNT[1])].concat();
    let mut instructions = [out(0xE4, 0xFF).to_vec(), start_timer.clone()].concat();
    instructions.extend([0x21, 0x00, 0xC1, 0xFB, 0x18, 0xFE]); // LD HL, 0xC100; EI; JR -2
    let mut handler = [0x34].to_vec(); // INC (HL)
    handler.extend([start_timer, out(0xE4, 0xFF).to_vec()].concat());
    handler.extend([0xFB, 0xED, 0x4D]); // EI; RETI
    let program = program_with_handler(&instructions, 3 << 1, &handler);
    let mut machine = machine_with_configuration(&program, &[0; CHARACTER_ROM_SIZE], configuration);
    let mut interrupts = Vec::new();
    while machine.elapsed_cycles() < 1_000_000 && machine.peek(0xC100) < 100 {
        let count = machine.peek(0xC100);
        machine.step();
        if machine.peek(0xC100) != count {
            interrupts.push(machine.elapsed_cycles());
        }
    }
    assert_eq!(expected, machine.peek(0xC100));
    // The handler starts the timer again after a delay that is always the same.
    let durations: Vec<_> = interrupts.windows(2).map(|times| times[1] - times[0]).collect();
    assert!(durations.iter().all(|&duration| duration == durations[0]), "{durations:?}");
    assert!(durations.iter().all(|duration| (DURATION..DURATION + 150).contains(duration)));
}

/// The MIDI recorder of the demos, which `CLOAD` reads from its tape, plays its tune until the space bar is pressed. It
/// then records notes without the timing messages of a keyboard, and plays them with the same rhythm. It always ends with
/// the message "All Notes Off" (7B) on each channel.
#[test_case(Mk2Configuration { cards: [Some(PC8801_10), None], ..MK2 }; "PC-8001mkII")]
#[test_case(Mk2SrConfiguration { card: Some(PC8801_10), ..MK2SR }; "PC-8001mkIISR")]
#[ignore]
fn midi_recorder(configuration: impl Into<Model>) {
    /// The times of messages in ms, and the messages.
    const NOTES: [(u64, [u8; 3]); 4] =
        [(0, [0x90, 60, 100]), (160, [0x90, 60, 0]), (400, [0x91, 64, 100]), (1500, [0x91, 64, 0])];
    const MILLISECOND: u64 = CPU_FREQUENCY / 1000;

    let mut machine = boot_with_configuration(&[0; CHARACTER_ROM_SIZE], configuration);
    type_text(&mut machine, "cload \"MIDI\"");
    let tape = fs::read("demos/midi.t88").unwrap();
    let mut recorder = Recorder::new(Tape::from_t88(&tape).unwrap());
    recorder.set_mode(Mode::Play);
    run_tape(&mut machine, &mut recorder);
    machine.sound_boards()[0].midi().unwrap().set_connected(true);
    type_text(&mut machine, "run\n");
    run_frames(&mut machine, 900);

    // Selects an entry of the menu, stops after the given number of frames, and returns what was sent.
    let mut run = |entry: &str, messages: &[(u64, [u8; 3])], frames| {
        type_text(&mut machine, entry);
        let start = machine.elapsed_cycles();
        let midi = machine.sound_boards()[0].midi().unwrap();
        for (time, message) in messages {
            midi.send(start + time * MILLISECOND, &[&[0xF8, 0xFE], &message[..]].concat());
        }
        run_frames(&mut machine, frames);
        type_text(&mut machine, " ");
        let mut sent = machine.sound_boards()[0].midi().unwrap().take_sent();
        let end = sent.split_off(sent.len() - 3 * 16);
        let expected: Vec<_> = (0xB0..=0xBF).flat_map(|status| [status, 0x7B, 0]).collect();
        assert_eq!(expected, end.iter().map(|byte| byte.data).collect::<Vec<_>>());
        sent
    };
    let tune = run("1", &[], 60);
    let tune: Vec<_> = tune.iter().map(|byte| byte.data).collect();
    let expected = [0xC0, 0, 0xC1, 48, 0x90, 64, 100, 0x91, 55, 60, 0x91, 36, 60, 0x90, 64, 0];
    assert_eq!(expected, tune[..expected.len()]);

    assert!(run("2", &NOTES, 120).is_empty());
    let notes = run("1", &[], 120);
    let expected: Vec<_> = NOTES.iter().flat_map(|note| note.1).collect();
    assert_eq!(expected, notes.iter().map(|byte| byte.data).collect::<Vec<_>>());
    for (note, bytes) in NOTES.iter().zip(notes.chunks(3)) {
        let time = (bytes[0].time - notes[0].time) / MILLISECOND;
        assert!(time.abs_diff(note.0) <= 10, "{time} ms instead of {}", note.0);
    }
}
