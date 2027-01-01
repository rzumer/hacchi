#[macro_use]
extern crate criterion;

#[path = "../tests/common/mod.rs"]
mod common;
mod stress;

use common::System;
use criterion::{Criterion, Throughput};
use dez80::register::RegisterPairType;
use hacchi::disk_unit::{self, Model, Pc8031};
use hacchi::pc8001::{
    self, Configuration, Expansion, Mk2Configuration, Pc8001, CHARACTER_ROM_SIZE, N80SR_ROM_SIZE,
    PC8012_SLOTS, ROM_SIZE,
};
use hacchi::tape::{Mode, Recorder, Tape};
use std::time::Duration;

/// Benchmarks the CPU by itself, connected to memory and ports that do nothing else, for a pass of short programs that
/// each cover a kind of instruction.
fn bench_cpu(c: &mut Criterion) {
    /// The programs, which start from address 0 and end with a jump back to it.
    #[rustfmt::skip]
    const PROGRAMS: [(&str, &[u8]); 7] = [
        ("No operation", &[
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, // NOP
            0xC3, 0x00, 0x00,                   // JP 0
        ]),
        ("Loads", &[
            0x21, 0x00, 0x40, // LD HL, 0x4000
            0x7E,             // LD A, (HL)
            0x47,             // LD B, A
            0x70,             // LD (HL), B
            0x3A, 0x01, 0x40, // LD A, (0x4001)
            0x32, 0x02, 0x40, // LD (0x4002), A
            0x2A, 0x04, 0x40, // LD HL, (0x4004)
            0xEB,             // EX DE, HL
            0xC3, 0x00, 0x00, // JP 0
        ]),
        ("Arithmetic", &[
            0x80,             // ADD A, B
            0x89,             // ADC A, C
            0x92,             // SUB D
            0xE6, 0x7F,       // AND 0x7F
            0xAB,             // XOR E
            0xB7,             // OR A
            0x27,             // DAA
            0x3C,             // INC A
            0x09,             // ADD HL, BC
            0xED, 0x52,       // SBC HL, DE
            0x13,             // INC DE
            0xFE, 0x20,       // CP 0x20
            0xC3, 0x00, 0x00, // JP 0
        ]),
        ("Index registers", &[
            0xDD, 0x21, 0x00, 0x40, // LD IX, 0x4000
            0xDD, 0x7E, 0x05,       // LD A, (IX+5)
            0xDD, 0x34, 0x06,       // INC (IX+6)
            0xDD, 0xCB, 0x07, 0xC6, // SET 0, (IX+7)
            0xDD, 0x23,             // INC IX
            0xC3, 0x00, 0x00,       // JP 0
        ]),
        ("Bits and rotations", &[
            0x21, 0x00, 0x40, // LD HL, 0x4000
            0xCB, 0x47,       // BIT 0, A
            0xCB, 0xC8,       // SET 1, B
            0xCB, 0x86,       // RES 0, (HL)
            0xCB, 0x11,       // RL C
            0xCB, 0x3A,       // SRL D
            0x07,             // RLCA
            0xED, 0x6F,       // RLD
            0xC3, 0x00, 0x00, // JP 0
        ]),
        ("Calls and stack", &[
            0x31, 0x00, 0x50, // LD SP, 0x5000
            0xE5,             // PUSH HL
            0xCD, 0x0B, 0x00, // CALL 0x000B
            0xE1,             // POP HL
            0xC3, 0x00, 0x00, // JP 0
            0x37,             // 0x000B: SCF
            0xD0,             // RET NC
            0x18, 0x00,       // JR 0
            0xC9,             // RET
        ]),
        ("Block copy", &[
            0x21, 0x00, 0x40, // LD HL, 0x4000
            0x11, 0x00, 0x48, // LD DE, 0x4800
            0x01, 0x10, 0x00, // LD BC, 16
            0xED, 0xB0,       // LDIR
            0xC3, 0x00, 0x00, // JP 0
        ]),
    ];

    /// Runs a pass of the program, and returns its duration in clock cycles.
    fn run_pass(system: &mut System) -> u64 {
        let start = system.bus.elapsed_edges;
        loop {
            system.step();
            if system.cpu.registers[RegisterPairType::PC] == 0 {
                return (system.bus.elapsed_edges - start) as u64 / 2;
            }
        }
    }

    let mut group = c.benchmark_group("CPU");
    for (name, program) in PROGRAMS {
        let mut system = System::default();
        system.bus.memory[..program.len()].copy_from_slice(program);
        system.cpu.power_on();
        run_pass(&mut system);

        group.throughput(Throughput::Elements(run_pass(&mut system)));
        group.bench_function(name, |b| b.iter(|| run_pass(&mut system)));
    }
}

/// Returns a ROM that contains the given bytes, from its beginning.
fn rom<const SIZE: usize>(contents: impl IntoIterator<Item = u8>) -> [u8; SIZE] {
    let mut rom = [0; SIZE];
    rom.iter_mut().zip(contents).for_each(|(byte, value)| *byte = value);
    rom
}

/// Returns a machine that displays 80x25 characters and runs the given loop.
fn create_pc8001(configuration: impl Into<pc8001::Model>, main_loop: &[u8]) -> Pc8001 {
    #[rustfmt::skip]
    const DISPLAY: [(u8, u8); 15] = [
        (0x51, 0x00), (0x50, 0xCE), (0x50, 0x98), (0x50, 0x67), (0x50, 0xDE), (0x50, 0x13), (0x51, 0x43),
        (0x68, 0x80), (0x64, 0x00), (0x64, 0xF3), (0x65, 0xB7), (0x65, 0x8B), (0x68, 0xC4), (0x51, 0x20),
        (0x30, 0x03),
    ];

    // LD A, value; OUT (port), A
    let display = DISPLAY.iter().flat_map(|&(port, value)| [0x3E, value, 0xD3, port]);
    let rom: [u8; ROM_SIZE] = rom(display.chain(main_loop.iter().copied()));
    let mut machine = Pc8001::with_configuration(
        [Some(&rom), None, None, None],
        &[0; CHARACTER_ROM_SIZE],
        configuration,
    );
    // The program continues at the same address if it switches a PC-8001mkIISR to the N80SR mode.
    let mut n80sr_rom = [0; N80SR_ROM_SIZE];
    n80sr_rom[..ROM_SIZE].copy_from_slice(&rom);
    machine.set_n80sr_rom(&n80sr_rom);
    for _ in 0..3 {
        machine.run_frame();
    }
    machine
}

/// Benchmarks the PC-8001 for the duration of a frame, while it displays 80x25 characters and runs a loop, alone and
/// with each expansion unit, and the PC-8001mkII with and without graphics. Those of the PC-8001mkIISR are in
/// [`stress`]. The CPU has to run at 4 MHz for the machine to keep up with real time.
///
/// The loop reads and writes memory, except in the benchmark that reads the port of the disk unit all the time, as
/// during a transfer.
fn bench_pc8001(c: &mut Criterion) {
    // LD HL, 0xC000; LD A, (HL); LD (HL), A; INC L; JR -5
    const MEMORY_LOOP: &[u8] = &[0x21, 0x00, 0xC0, 0x7E, 0x77, 0x2C, 0x18, 0xFB];
    // LD A, 0x0C; OUT (0x31), A, which displays the graphics, then the same loop
    const GRAPHICS_LOOP: &[u8] =
        &[0x3E, 0x0C, 0xD3, 0x31, 0x21, 0x00, 0xC0, 0x7E, 0x77, 0x2C, 0x18, 0xFB];
    // IN A, (0xFE); JR -4
    const PORT_LOOP: &[u8] = &[0xDB, 0xFE, 0x18, 0xFC];
    // LD HL, 0x4000; LD A, (HL); LD (HL), A; INC L; JR -5
    const DISK_UNIT_LOOP: [u8; 8] = [0x21, 0x00, 0x40, 0x7E, 0x77, 0x2C, 0x18, 0xFB];

    let pc8011 = Expansion::Pc8011 { reset_mode: Default::default(), memory_packs: 2 };
    let pc8012 = Expansion::Pc8012 { ram_cards: [None; PC8012_SLOTS] };
    let with_expansion =
        |expansion| Configuration { expansion: Some(expansion), ..Configuration::default() }.into();
    let mk2 = pc8001::Model::from(Mk2Configuration::default());
    let machines = [
        ("Frame", Configuration::default().into(), false, MEMORY_LOOP),
        ("Frame with a PC-8033", with_expansion(Expansion::Pc8033), false, MEMORY_LOOP),
        ("Frame with a PC-8011", with_expansion(pc8011), false, MEMORY_LOOP),
        ("Frame with a PC-8012", with_expansion(pc8012), false, MEMORY_LOOP),
        ("Frame with a disk unit", with_expansion(Expansion::Pc8033), true, MEMORY_LOOP),
        ("Frame that polls a disk unit", with_expansion(Expansion::Pc8033), true, PORT_LOOP),
        ("Frame of a PC-8001mkII", mk2, false, MEMORY_LOOP),
        ("Frame of a PC-8001mkII with graphics", mk2, false, GRAPHICS_LOOP),
    ];

    let mut group = c.benchmark_group("PC-8001");
    for (name, model, has_disk_unit, main_loop) in machines {
        let mut machine = create_pc8001(model, main_loop);
        if has_disk_unit {
            let firmware: [u8; disk_unit::ROM_SIZE] = rom(DISK_UNIT_LOOP);
            let unit = Pc8031::new(&firmware, Model::Pc8031_2W, false);
            assert!(machine.connect_disk_unit(unit).is_ok(), "the unit has a port for a disk unit");
        }
        let start = machine.elapsed_cycles();
        machine.run_frame();

        group.throughput(Throughput::Elements(machine.elapsed_cycles() - start));
        group.bench_function(name, |b| b.iter(|| machine.run_frame()));
    }
    stress::bench(&mut group);
}

/// Benchmarks the PC-8001 for the duration of a frame, while a cassette recorder plays a tape to it.
fn bench_tape(c: &mut Criterion) {
    // LD A, 0x0B; OUT (0x30), A, which lets the motor of the recorder run; JR -2
    const LOOP: &[u8] = &[0x3E, 0x0B, 0xD3, 0x30, 0x18, 0xFE];

    let mut machine = create_pc8001(Configuration::default(), LOOP);
    // Two minutes of a tone of 2400 Hz, which is more than the benchmark plays.
    let mut recorder =
        Recorder::new(Tape::from_intervals(vec![(Tape::RATE / 4800).into(); 2 * 60 * 4800]));
    recorder.set_mode(Mode::Play);
    machine.connect_recorder(recorder);
    let start = machine.elapsed_cycles();
    machine.run_frame();
    assert!(machine.is_tape_motor_on(), "the tape is playing");

    let mut group = c.benchmark_group("PC-8001");
    group.throughput(Throughput::Elements(machine.elapsed_cycles() - start));
    group.bench_function("Frame with a tape", |b| b.iter(|| machine.run_frame()));
    let recorder = machine.disconnect_recorder().unwrap();
    assert_eq!(Mode::Play, recorder.mode(), "the tape has not reached its end");
}

criterion_group! {
    name = benches;
    config = Criterion::default()
        .warm_up_time(Duration::from_millis(500))
        .measurement_time(Duration::from_millis(2000))
        .noise_threshold(0.05);
    targets = bench_cpu, bench_pc8001, bench_tape
}
criterion_main!(benches);
