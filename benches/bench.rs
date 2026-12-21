#[macro_use]
extern crate criterion;

#[path = "../tests/common/mod.rs"]
mod common;

use common::System;
use criterion::{BatchSize, BenchmarkId, Criterion, Throughput};
use dez80::Instruction;
use hacchi::disk_unit::{self, Model, Pc8031};
use hacchi::pc8001::{
    Configuration, Expansion, Pc8001, CHARACTER_ROM_SIZE, PC8012_SLOTS, ROM_SIZE,
};
use std::time::Duration;

const INSTRUCTION_STREAM: &[u8] = include_bytes!("benchstream.bin");

/// Benchmarks the duration of a single fetch-decode-execute instruction cycle.
fn bench_instruction_cycle(c: &mut Criterion) {
    let bench_stream = Instruction::decode_all(&mut &INSTRUCTION_STREAM[..]);
    let mut group = c.benchmark_group("Fetch-Decode-Execute");

    fn create_system(instruction: &Instruction) -> System<'static> {
        let mut cpu = System::default();
        let instruction_bytes = instruction.to_bytes();
        cpu.bus.memory[..instruction_bytes.len()].copy_from_slice(&instruction_bytes);
        cpu.power_on();
        cpu
    }

    fn count_throughput_elements(instruction: &Instruction) -> u64 {
        let mut cpu = create_system(instruction);
        cpu.step();
        cpu.bus.elapsed_cycles() as u64
    }

    for instruction in bench_stream {
        group.throughput(Throughput::Elements(count_throughput_elements(&instruction)));

        group.bench_with_input(
            BenchmarkId::from_parameter(instruction.to_string()),
            &instruction,
            |b, instruction| {
                b.iter_batched(
                    || create_system(instruction),
                    |mut cpu| cpu.step(),
                    BatchSize::PerIteration,
                );
            },
        );
    }

    group.finish();
}

/// Benchmarks the duration of a single NOP instruction step with no per-iteration setup,
/// by allowing the CPU to maintain its state between each step in a stream of NOPs.
fn bench_step_nop(c: &mut Criterion) {
    let mut group = c.benchmark_group("Step");
    group.throughput(Throughput::Elements(4)); // 4 clock cycles per NOP step
    let mut cpu = System::default();
    cpu.power_on();

    group.bench_function("NOP", |b| {
        b.iter(|| {
            cpu.step();
        });
    });
}

/// Returns a ROM that contains the given bytes, from its beginning.
fn rom<const SIZE: usize>(contents: impl IntoIterator<Item = u8>) -> [u8; SIZE] {
    let mut rom = [0; SIZE];
    rom.iter_mut().zip(contents).for_each(|(byte, value)| *byte = value);
    rom
}

/// Benchmarks the PC-8001 for the duration of a frame, while it displays 80x25 characters and runs a loop, alone and with
/// each expansion unit. The CPU has to run at 4 MHz for the machine to keep up with real time.
///
/// The loop reads and writes memory, except in the last benchmark, where it reads the port of the disk unit all the time,
/// as it does during a transfer.
fn bench_pc8001(c: &mut Criterion) {
    #[rustfmt::skip]
    const DISPLAY: [(u8, u8); 15] = [
        (0x51, 0x00), (0x50, 0xCE), (0x50, 0x98), (0x50, 0x67), (0x50, 0xDE), (0x50, 0x13), (0x51, 0x43),
        (0x68, 0x80), (0x64, 0x00), (0x64, 0xF3), (0x65, 0xB7), (0x65, 0x8B), (0x68, 0xC4), (0x51, 0x20),
        (0x30, 0x03),
    ];
    // LD HL, 0xC000; LD A, (HL); LD (HL), A; INC L; JR -5
    const MEMORY_LOOP: &[u8] = &[0x21, 0x00, 0xC0, 0x7E, 0x77, 0x2C, 0x18, 0xFB];
    // IN A, (0xFE); JR -4
    const PORT_LOOP: &[u8] = &[0xDB, 0xFE, 0x18, 0xFC];
    // LD HL, 0x4000; LD A, (HL); LD (HL), A; INC L; JR -5
    const DISK_UNIT_LOOP: [u8; 8] = [0x21, 0x00, 0x40, 0x7E, 0x77, 0x2C, 0x18, 0xFB];

    let pc8011 = Expansion::Pc8011 {
        mode_switch: Default::default(),
        memory_packs: 2,
        serial_rates: Default::default(),
    };
    let pc8012 = Expansion::Pc8012 { ram_cards: [None; PC8012_SLOTS] };
    let machines = [
        ("Frame", None, false, MEMORY_LOOP),
        ("Frame with a PC-8033", Some(Expansion::Pc8033), false, MEMORY_LOOP),
        ("Frame with a PC-8011", Some(pc8011), false, MEMORY_LOOP),
        ("Frame with a PC-8012", Some(pc8012), false, MEMORY_LOOP),
        ("Frame with a disk unit", Some(Expansion::Pc8033), true, MEMORY_LOOP),
        ("Frame that polls a disk unit", Some(Expansion::Pc8033), true, PORT_LOOP),
    ];

    let mut group = c.benchmark_group("PC-8001");
    group.sample_size(100);
    for (name, expansion, has_disk_unit, main_loop) in machines {
        // LD A, value; OUT (port), A
        let display = DISPLAY.iter().flat_map(|&(port, value)| [0x3E, value, 0xD3, port]);
        let rom: [u8; ROM_SIZE] = rom(display.chain(main_loop.iter().copied()));
        let mut machine = Pc8001::with_configuration(
            [Some(&rom), None, None, None],
            &[0; CHARACTER_ROM_SIZE],
            Configuration { expansion, ..Configuration::default() },
        );
        if has_disk_unit {
            let firmware: [u8; disk_unit::ROM_SIZE] = self::rom(DISK_UNIT_LOOP);
            let unit = Pc8031::new(&firmware, Model::Pc8031_2W, false);
            assert!(machine.connect_disk_unit(unit).is_ok(), "the unit has a port for a disk unit");
        }
        for _ in 0..3 {
            machine.run_frame();
        }
        let start = machine.elapsed_cycles();
        machine.run_frame();

        group.throughput(Throughput::Elements(machine.elapsed_cycles() - start));
        group.bench_function(name, |b| b.iter(|| machine.run_frame()));
    }
}

criterion_group! {
    name = benches;
    config = Criterion::default().warm_up_time(Duration::from_millis(1500))
    .measurement_time(Duration::from_millis(2500))
    .noise_threshold(0.05)
    .sample_size(2000);
    targets = bench_instruction_cycle, bench_step_nop, bench_pc8001
}
criterion_main!(benches);
