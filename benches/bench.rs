#[macro_use]
extern crate criterion;

#[path = "../tests/common/mod.rs"]
mod common;

use common::System;
use criterion::{BatchSize, BenchmarkId, Criterion, Throughput};
use dez80::Instruction;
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

criterion_group! {
    name = benches;
    config = Criterion::default().warm_up_time(Duration::from_millis(1500))
    .measurement_time(Duration::from_millis(2500))
    .noise_threshold(0.05)
    .sample_size(2000);
    targets = bench_instruction_cycle, bench_step_nop
}
criterion_main!(benches);
