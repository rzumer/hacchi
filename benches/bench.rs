#[macro_use]
extern crate criterion;

#[path = "../tests/common/mod.rs"]
mod common;

use common::System;
use criterion::{BatchSize, BenchmarkId, Criterion, Throughput};
use dez80::Instruction;
use hacchi::pc8001::{Pc8001, CHARACTER_ROM_SIZE, ROM_SIZE};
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

/// Benchmarks the PC-8001 for the duration of a frame, while it displays 80x25 characters and reads memory in a loop.
/// The CPU has to run at 4 MHz for the machine to keep up with real time.
fn bench_pc8001(c: &mut Criterion) {
    #[rustfmt::skip]
    const DISPLAY: [(u8, u8); 15] = [
        (0x51, 0x00), (0x50, 0xCE), (0x50, 0x98), (0x50, 0x67), (0x50, 0xDE), (0x50, 0x13), (0x51, 0x43),
        (0x68, 0x80), (0x64, 0x00), (0x64, 0xF3), (0x65, 0xB7), (0x65, 0x8B), (0x68, 0xC4), (0x51, 0x20),
        (0x30, 0x03),
    ];
    // LD HL, 0xC000; LD A, (HL); LD (HL), A; INC L; JR -5
    const LOOP: [u8; 8] = [0x21, 0x00, 0xC0, 0x7E, 0x77, 0x2C, 0x18, 0xFB];

    let mut rom = [0; ROM_SIZE];
    // LD A, value; OUT (port), A
    let display = DISPLAY.iter().flat_map(|&(port, value)| [0x3E, value, 0xD3, port]);
    rom.iter_mut().zip(display.chain(LOOP)).for_each(|(byte, value)| *byte = value);

    let mut machine = Pc8001::new([Some(&rom), None, None, None], &[0; CHARACTER_ROM_SIZE]);
    for _ in 0..3 {
        machine.run_frame();
    }
    let start = machine.elapsed_cycles();
    machine.run_frame();

    let mut group = c.benchmark_group("PC-8001");
    group.sample_size(100);
    group.throughput(Throughput::Elements(machine.elapsed_cycles() - start));
    group.bench_function("Frame", |b| b.iter(|| machine.run_frame()));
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
