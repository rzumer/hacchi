//! Tests of saved states.

use super::expansion::PC8011;
use super::mk2::sr::sound::{write, FM_NOTE};
use super::mk2::{sr::MK2SR, MK2};
use super::pcg::machine_with_pcg;
use super::*;
use flate2::read::ZlibDecoder;
use hacchi::disk::{Disk, Pulse, Track};
use hacchi::pc8001::{
    ExpansionUnit, Mk2Card, Mk2Configuration, Mk2SrConfiguration, PlotterPort, RamCard, StateError,
    KANJI_ROM_SIZE,
};
use hacchi::pcg::{Model::*, Voices};
use hacchi::printer::Pc8023;
use hacchi::sound_board::{Model as SoundBoardModel, Ports, SoundBoard};
use hacchi::tape::{Mode, Recorder, Tape};
use std::io::Read;
use test_case::test_case;

/// A program that keeps the machine busy: it turns the display on, then keeps changing the text and sounds the
/// speaker.
fn program() -> Vec<u8> {
    let mut program = display_program(FORMAT_25_ROWS);
    #[rustfmt::skip]
    program.extend([
        0x21, 0x00, 0xF3,       // LD HL, 0xF300
        0x34, 0x7E, 0xD3, 0x40, // loop: INC (HL); LD A, (HL); OUT (0x40), A
        0x2C, 0x18, 0xF9,       // INC L; JR loop
    ]);
    program
}

/// Returns a machine that runs the program, with characters made of stripes.
fn busy_machine() -> Pc8001 {
    busy_machine_with(Configuration::default())
}

/// Returns a machine with the given configuration that runs the program, like [`busy_machine`].
fn busy_machine_with(configuration: impl Into<Model>) -> Pc8001 {
    machine_with_configuration(&program(), &[0xAA; CHARACTER_ROM_SIZE], configuration)
}

/// Runs a machine for a number of instructions.
fn run(machine: &mut Pc8001, steps: usize) {
    (0..steps).for_each(|_| machine.step());
}

/// Save before the next character clock samples LPEN and before the CPU reads the connector.
#[test]
fn external_inputs() {
    use hacchi::pc8001::GeneralPurposeInputs;

    for (model, port, expected) in
        [(Model::from(MK2), 0x30, 0x7F), (Model::from(MK2SR), 0x0A, 0xF7)]
    {
        let mut program = display_program(FORMAT_25_ROWS);
        let start = program.len() as u16;
        program.extend([0xDB, port, 0x47, 0xDB, CRTC_COMMAND, HALT]); // IN A,(port); LD B,A; IN A,(51)
        let mut machine = machine_with_configuration(&program, &[0; CHARACTER_ROM_SIZE], model);
        while machine.cpu().registers[hacchi::cpu::register::RegisterPairType::PC] != start {
            machine.step();
        }
        machine.set_light_pen(true);
        machine
            .set_general_purpose_inputs(GeneralPurposeInputs { uip2: false, ..Default::default() });
        machine.set_external_keys(&[(10, 3)]);
        let state = machine.save_state();
        let mut other = machine_with_configuration(&program, &[0; CHARACTER_ROM_SIZE], model);
        other.load_state(&state).unwrap();
        run_until_halt(&mut other);
        let [status, input, _] = super::ports::registers(&other);
        assert_eq!(expected, input);
        assert_eq!(1, status & 1);
        run_until_halt(&mut machine);
        assert!(machine.save_state() == other.save_state());
    }
}

/// A machine that restores a state goes on exactly like the one that saved it, whenever the state is taken, including
/// in the middle of a frame and during the reset that follows the power on.
#[test]
fn restored_machine() {
    for steps in [0, 1, 2, 777, 54_321, 200_000] {
        let mut machine = busy_machine();
        run(&mut machine, steps);
        let state = machine.save_state();

        // The other machine is in another state to begin with.
        let mut other = busy_machine();
        run(&mut other, 1000);
        assert_ne!(state, other.save_state());
        assert_eq!(Ok(()), other.load_state(&state));
        assert_eq!(state, other.save_state(), "after {steps} steps");

        for _ in 0..3 {
            machine.run_frame();
            other.run_frame();
        }
        assert_eq!(machine.elapsed_cycles(), other.elapsed_cycles(), "after {steps} steps");
        assert_eq!(machine.monitor().picture(), other.monitor().picture(), "after {steps} steps");
        assert_eq!(machine.speaker().take_samples(), other.speaker().take_samples());
        assert!(machine.save_state() == other.save_state(), "after {steps} steps");
    }
}

/// A machine that is replaced again and again by another one with its state goes on like one that keeps running, while
/// its program writes random values to random ports and addresses, and stores what it reads from them.
#[test_case(Configuration {
    expansion: Some(PC8011), pcg: Some(Voices::Three), ..Configuration::default()
}; "PC-8011")]
#[test_case(Configuration {
    expansion: Some(Expansion::Pc8012 { ram_cards: Default::default() }), ..Configuration::default()
}; "PC-8012")]
#[test_case(Mk2Configuration {
    cards: [Some(Mk2Card::Ram(RamCard::Pc8801_02 { number: 1 })), Some(Mk2Card::Pcg8200)], ..MK2
}; "PC-8001mkII")]
#[test_case(Mk2Configuration {
    cards: [SoundBoardModel::Gsx8800(Ports::A4), SoundBoardModel::Pc8801_10]
        .map(|model| Some(Mk2Card::SoundBoard(model))),
    ..MK2
}; "PC-8001mkII with sound boards")]
#[test_case(Mk2SrConfiguration {
    card: Some(Mk2Card::Ram(RamCard::Pc8801_02 { number: 1 })), ..MK2SR
}; "PC-8001mkIISR")]
fn random_ports(configuration: impl Into<Model>) {
    let model = configuration.into();
    let mut seed = 1u32;
    let mut random = || {
        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        (seed >> 16) as usize
    };
    let mut program = display_program(FORMAT_25_ROWS);
    // The program runs from RAM, as the ports may disable the ROM. The random bytes follow it, at C100-DFFF. It only
    // writes to random addresses at 0000-3FFF and 8000-BFFF, so as not to change itself.
    #[rustfmt::skip]
    program.extend([
        0x21, 0x00, 0x00,       // LD HL, 0
        0x11, 0x00, 0xC0,       // LD DE, 0xC000
        0x01, 0x00, 0x20,       // LD BC, 0x2000
        0xED, 0xB0,             // LDIR
        0xC3, 0x46, 0xC0,       // JP 0xC046
        0x21, 0x00, 0xC1,       // LD HL, 0xC100
        0x4E,                   // LD C, (HL)
        0x23,                   // INC HL
        0x46,                   // LD B, (HL)
        0x23,                   // INC HL
        0xED, 0x41,             // OUT (C), B
        0xED, 0x78,             // IN A, (C)
        0x12,                   // LD (DE), A
        0x1C,                   // INC E
        0x0A,                   // LD A, (BC)
        0x12,                   // LD (DE), A
        0x1C,                   // INC E
        0xCB, 0xB0,             // RES 6, B
        0x02,                   // LD (BC), A
        0xCB, 0x6C,             // BIT 5, H
        0x28, 0xEC,             // JR Z, -20
        0x18, 0xE7,             // JR -25
    ]);
    program.resize_with(ROM_SIZE, || random() as u8);

    let new_machine = || {
        let mut machine = machine_with_configuration(&program, &[0xAA; CHARACTER_ROM_SIZE], model);
        machine.connect_printer(Pc8023::new(Default::default()));
        machine.connect_serial_link();
        machine.serial_link().unwrap().send(&[0x5A; 100]);
        if let Some(midi) = machine.sound_boards().iter_mut().find_map(SoundBoard::midi) {
            midi.set_connected(true);
            midi.send(50_000, &[0x5A; 100]);
        }
        if let Some(ExpansionUnit::Pc8011(unit)) = machine.expansion() {
            unit.connect_serial_link(0);
            machine.connect_plotter(PlotterPort::Pc8011, Default::default());
        }
        machine
    };
    let (mut machine, mut expected) = (new_machine(), new_machine());
    for round in 0..50 {
        let steps = random() % 2000;
        run(&mut machine, steps);
        run(&mut expected, steps);
        let state = machine.save_state();
        assert!(expected.save_state() == state, "after {round} states");
        machine = new_machine();
        assert_eq!(Ok(()), machine.load_state(&state));
    }
}

/// A printer that is connected to the machine is part of its state, with its configuration.
#[test]
fn printer() {
    use hacchi::printer::{Configuration, Country, Model, Pc8023};

    let british = Configuration { country: Country::UnitedKingdom, ..Model::Pc8023A_C.into() };
    for configuration in [Configuration::default(), british] {
        let mut machine = busy_machine();
        machine.connect_printer(Pc8023::new(configuration));
        run(&mut machine, 1000);
        let mut other = busy_machine();
        assert_eq!(Ok(()), other.load_state(&machine.save_state()));
        assert_eq!(Some(configuration), other.printer().map(|printer| printer.configuration()));
    }
}

/// A cassette recorder and its tape are part of the state. The tape goes on from where it was, also in a machine that
/// had no recorder.
#[test]
fn recorder() {
    let position = |machine: &mut Pc8001| {
        let recorder = machine.disconnect_recorder().unwrap();
        let position = recorder.position();
        machine.connect_recorder(recorder);
        position
    };

    // LD A, 8; OUT (0x30), A, which starts the motor; JR -2
    let program = [0x3E, 0x08, 0xD3, 0x30, 0x18, 0xFE];
    let mut machine = machine(&program);
    let mut recorder = Recorder::new(Tape::from_intervals(vec![1000; 1000]));
    recorder.set_mode(Mode::Play);
    machine.connect_recorder(recorder);
    run(&mut machine, 1000);
    let state = machine.save_state();
    let (start, start_position) = (machine.elapsed_cycles(), position(&mut machine));
    let mut other = super::machine(&program);
    run(&mut machine, 1000);
    let expected = (machine.elapsed_cycles(), position(&mut machine));
    assert_eq!(start_position + expected.0 - start, expected.1);
    for machine in [&mut machine, &mut other] {
        assert_eq!(Ok(()), machine.load_state(&state));
        assert!(state == machine.save_state());
        run(machine, 1000);
        assert_eq!(expected, (machine.elapsed_cycles(), position(machine)));
    }
}

/// The characters and the sound of a PCG-8100 or of a PCG-8200 are part of the state. A machine without the unit
/// refuses it.
#[test_case(Pcg8100(Voices::Three); "PCG-8100")]
#[test_case(Pcg8200; "PCG-8200")]
fn pcg(model: hacchi::pcg::Model) {
    #[rustfmt::skip]
    let program = [
        &out(0x03, 0x1C)[..], // Bank 1
        &out(0x0F, 0x36), // Counter 0, both bytes, mode 3
        &out(0x02, 0x08),
        &[0x21, 0x00, 0xF3], // LD HL, 0xF300
        // loop: INC HL; LD A, L; OUT (0x0C), A; OUT (0x01), A; OUT (0x00), A; LD (HL), A
        &[0x23, 0x7D, 0xD3, 0x0C, 0xD3, 0x01, 0xD3, 0x00, 0x77],
        &[0x3E, 0x18, 0xD3, 0x02, 0x3E, 0x08, 0xD3, 0x02], // LD A, 0x18; OUT (0x02), A; LD A, 8; OUT (0x02), A
        &[0x18, 0xED], // JR loop
    ].concat();
    let program = [display_program(FORMAT_25_ROWS), program].concat();
    let new_machine = || machine_with_pcg(&program, model);
    let mut machine = new_machine();
    machine.pcg().unwrap().set_switch(true);
    for steps in [1, 777, 54_321] {
        run(&mut machine, steps);
        let state = machine.save_state();
        let mut other = new_machine();
        assert_eq!(Ok(()), other.load_state(&state));
        assert!(other.pcg().unwrap().is_switch_on());
        for _ in 0..3 {
            machine.run_frame();
            other.run_frame();
        }
        assert_eq!(machine.monitor().picture(), other.monitor().picture(), "after {steps} steps");
        let samples = [&mut machine, &mut other].map(|m| m.pcg().unwrap().speaker().take_samples());
        assert_eq!(samples[0], samples[1]);
        assert!(machine.save_state() == other.save_state(), "after {steps} steps");
    }

    let mut other = super::machine(&program);
    assert_eq!(Err(StateError::Configuration), other.load_state(&machine.save_state()));
}

/// A state is refused by a machine with other ROMs, and anything else than a state is refused as well. The machine
/// is not affected.
#[test]
fn refused_states() {
    let mut machine = busy_machine();
    run(&mut machine, 1000);
    let state = machine.save_state();

    let mut other = super::machine(&[HALT]);
    let before = other.save_state();
    assert_eq!(Err(StateError::Roms), other.load_state(&state));
    assert_eq!(Err(StateError::Format), other.load_state(b"hacchi"));
    assert_eq!(Err(StateError::Format), other.load_state(&state[..state.len() / 2]));
    let mut damaged = state.clone();
    damaged[7] ^= 0xFF;
    assert_eq!(Err(StateError::Format), other.load_state(&damaged));
    assert!(before == other.save_state());

    // A machine with more RAM refuses it too, and the other way around.
    let mut large = busy_machine_with(Configuration { ram: Ram::Kb32, ..Configuration::default() });
    assert_eq!(Err(StateError::Configuration), large.load_state(&state));
    run(&mut large, 1000);
    let large_state = large.save_state();
    assert_eq!(Err(StateError::Configuration), machine.load_state(&large_state));
    // It restores its own state, with both banks of RAM.
    run(&mut large, 1000);
    assert_eq!(Ok(()), large.load_state(&large_state));
    assert!(large_state == large.save_state());

    // So does a machine of another model, whose ROMs also differ.
    let mut mk2 = machine_with_configuration(&[HALT], &[0; CHARACTER_ROM_SIZE], MK2);
    assert_eq!(Err(StateError::Configuration), mk2.load_state(&state));

    // So does a machine with another expansion unit.
    let mut expanded = busy_machine_with(Configuration {
        expansion: Some(Expansion::Pc8033),
        ..Configuration::default()
    });
    assert_eq!(Err(StateError::Configuration), expanded.load_state(&state));
    run(&mut expanded, 1000);
    let expanded_state = expanded.save_state();
    assert_eq!(Err(StateError::Configuration), machine.load_state(&expanded_state));
    run(&mut expanded, 1000);
    assert_eq!(Ok(()), expanded.load_state(&expanded_state));
    assert!(expanded_state == expanded.save_state());

    // The contents of the ROMs are not in the state, which is compressed after its header.
    let (rom, mut contents) = (program(), Vec::new());
    ZlibDecoder::new(&state[8..]).read_to_end(&mut contents).unwrap();
    assert!(!contents.windows(rom.len()).any(|bytes| bytes == rom));
}

/// The PROMs of an expansion unit are not in the state. The machine keeps its own, and a machine with others refuses
/// the state.
#[test]
fn expansion_proms() {
    let units = [
        Expansion::Pc8011 { reset_mode: Default::default(), memory_packs: 0 },
        Expansion::Pc8012 { ram_cards: Default::default() },
    ];
    for expansion in units {
        let configuration =
            Configuration { expansion: Some(expansion), ..Configuration::default() };
        let new_machine = |prom: u8| {
            let mut machine = busy_machine_with(configuration);
            machine.set_expansion_proms(&[prom; hacchi::pc8001::PROM_SIZE]);
            machine
        };
        let mut machine = new_machine(0x5A);
        run(&mut machine, 1000);
        let state = machine.save_state();

        let mut other = new_machine(0x5A);
        // The state is only accepted twice if the machine still has its PROMs after the first time.
        for _ in 0..2 {
            assert_eq!(Ok(()), other.load_state(&state));
        }
        assert!(state == other.save_state());
        assert_eq!(Err(StateError::Roms), new_machine(0x00).load_state(&state));
    }
}

/// The state of a PC-8001mkII holds its additional RAM, but neither its expansion ROM nor its kanji ROM.
#[test]
fn mk2() {
    let new_machine = |program: &[u8], expansion_rom: &[u8], kanji: u8| {
        let mut machine = machine_with_configuration(program, &[0xAA; CHARACTER_ROM_SIZE], MK2);
        machine.set_expansion_proms(expansion_rom);
        machine.connect_kanji_rom(&[kanji; KANJI_ROM_SIZE]);
        machine
    };
    let mut program = [out(0x5C, 0x00), out(0xE2, 0x10)].concat();
    // LD A, 0x5A; LD (0x1234), A; LD (0x9234), A; HALT
    program.extend([0x3E, 0x5A, 0x32, 0x34, 0x12, 0x32, 0x34, 0x92, HALT]);
    let expansion_rom = &[0x3C; ROM_SIZE];
    let mut machine = new_machine(&program, expansion_rom, 0x5A);
    run_until_halt(&mut machine);
    let state = machine.save_state();

    let mut other = new_machine(&program, expansion_rom, 0x5A);
    assert_eq!(Ok(()), other.load_state(&state));
    assert_eq!((0x5A, 0x3C), (other.peek(0x9234), other.peek(0x6000)));
    assert!(state == other.save_state());
    // The machine keeps its own ROMs.
    assert_eq!(Ok(()), other.load_state(&state));
    for mut machine in [new_machine(&program, &[], 0x5A), new_machine(&program, expansion_rom, 0)] {
        assert_eq!(Err(StateError::Roms), machine.load_state(&state));
    }
}

/// The state of a PC-8001mkIISR holds the planes of its graphics RAM, but not the ROM of N80SR-BASIC.
#[test]
fn mk2_sr() {
    // OUT (0x5E), A; LD A, 0x5A; LD (0x9234), A; HALT
    let program = [0xD3, 0x5E, 0x3E, 0x5A, 0x32, 0x34, 0x92, HALT];
    let new_machine = |rom: u8| {
        let mut machine = machine_with_configuration(&program, &[0xAA; CHARACTER_ROM_SIZE], MK2SR);
        machine.set_n80sr_rom(&[rom; N80SR_ROM_SIZE]);
        machine
    };
    let mut machine = new_machine(0x5A);
    run_until_halt(&mut machine);
    let state = machine.save_state();

    let mut other = new_machine(0x5A);
    // The machine keeps its own ROM.
    for _ in 0..2 {
        assert_eq!(Ok(()), other.load_state(&state));
        assert_eq!(0x5A, other.peek(0x9234));
        assert!(state == other.save_state());
    }
    assert_eq!(Err(StateError::Roms), new_machine(0x00).load_state(&state));

    // The contacts of a joystick are part of the state.
    other.set_joystick(&[(0, 6)]);
    assert!(state != other.save_state());
}

/// The YM2203 of a PC-8001mkIISR goes on in the middle of a note.
#[test]
fn ym2203() {
    // The note of the FM part decays, and the SSG has a tone with an envelope.
    let notes =
        [(0x6C, 0x08), (0x07, 0x3E), (0x00, 0x7F), (0x08, 0x10), (0x0C, 0x02), (0x0D, 0x0E)];
    let registers = notes.iter().chain(FM_NOTE);
    let mut program: Vec<u8> =
        registers.flat_map(|&(register, data)| write(register, data)).collect();
    program.extend([0x18, 0xFE]); // JR -2
    let new_machine = || machine_with_configuration(&program, &[0; CHARACTER_ROM_SIZE], MK2SR);
    let mut machine = new_machine();
    for steps in [100, 777, 54_321] {
        run(&mut machine, steps);
        let state = machine.save_state();
        let mut other = new_machine();
        assert_eq!(Ok(()), other.load_state(&state));
        run(&mut machine, 10_000);
        run(&mut other, 10_000);
        let samples = [&mut machine, &mut other].map(|machine| machine.speaker().take_samples());
        assert_eq!(samples[0], samples[1], "after {steps} steps");
        assert!(steps == 100 || samples[0].iter().any(|sample| *sample > 0.3));
        assert!(machine.save_state() == other.save_state(), "after {steps} steps");
    }
}

/// A state saved with a disk unit holds it, without its firmware, and is refused without a unit with the same firmware.
/// It can be saved in the middle of an instruction of the unit, and has its disks.
#[test]
fn disk_unit() {
    let firmware = |byte| {
        let mut rom = [byte; hacchi::disk_unit::ROM_SIZE];
        // LD HL, 0x4000; loop: INC (HL); LD B, (HL); SET 0, (IX+5); JR loop
        rom[..11]
            .copy_from_slice(&[0x21, 0x00, 0x40, 0x34, 0x46, 0xDD, 0xCB, 0x05, 0xC6, 0x18, 0xF8]);
        rom
    };
    let new_machine = |byte| {
        let configuration =
            Configuration { expansion: Some(Expansion::Pc8033), ..Configuration::default() };
        let mut machine = Pc8001::with_configuration(
            [Some(&[0x18; ROM_SIZE]), None, None, None],
            &[0; CHARACTER_ROM_SIZE],
            configuration,
        );
        assert!(machine
            .connect_disk_unit(hacchi::disk_unit::Pc8031::new(
                &firmware(byte),
                Default::default(),
                false
            ))
            .is_ok());
        machine
    };
    // One machine is replaced again and again by another one that restores its state, and the other one is not.
    let (mut machine, mut expected) = (new_machine(0x00), new_machine(0x00));
    let mut unfinished_instructions = 0;
    for steps in 1..200 {
        run(&mut machine, steps);
        run(&mut expected, steps);
        let state = machine.save_state();
        assert_eq!(expected.elapsed_cycles(), machine.elapsed_cycles());
        assert!(expected.save_state() == state, "after {steps} rounds");
        unfinished_instructions += u32::from(machine.disk_unit().unwrap().cpu().is_running());

        machine = new_machine(0x00);
        assert_eq!(Ok(()), machine.load_state(&state));
        assert!(state == machine.save_state());
    }
    assert!(unfinished_instructions > 100, "{unfinished_instructions}");

    // The disks are part of the state, with their weak pulses.
    let mut disk = Disk::unformatted(80);
    disk.is_write_protected = true;
    let pulse = |index: u32| Pulse { time: index * 163, is_weak: index % 7 == 0 };
    disk.tracks[5] = Some(Track::from_pulses((0..40_000).map(pulse)));
    machine.disk_unit().unwrap().drive(1).unwrap().insert(disk.clone());
    let state = machine.save_state();
    machine = new_machine(0x00);
    assert_eq!(Ok(()), machine.load_state(&state));
    assert_eq!(Some(&disk), machine.disk_unit().unwrap().drive(1).unwrap().disk());

    // Another firmware is refused, and so is a machine without a disk unit, as well as the other way around.
    let mut different = new_machine(0xFF);
    assert_eq!(Err(StateError::Roms), different.load_state(&state));
    different.disconnect_disk_unit();
    assert_eq!(Err(StateError::Configuration), different.load_state(&state));
    assert_eq!(Err(StateError::Configuration), machine.load_state(&different.save_state()));
}
