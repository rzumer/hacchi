//! Tests of the sound boards, through programs that use their ports.

use super::sr::sound::frequency;
use super::*;
use hacchi::sound_board::{Model, Ports};
use test_case::test_case;

/// Returns a machine whose slots have a sound board at each of the given ports.
fn machine_with_boards(program: &[u8], ports: [Option<Ports>; MK2_SLOTS]) -> Pc8001 {
    let cards = ports.map(|ports| ports.map(|ports| Mk2Card::SoundBoard(Model::Gsx8800(ports))));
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
