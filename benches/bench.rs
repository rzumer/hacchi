#[macro_use]
extern crate criterion;

use criterion::{BatchSize, BenchmarkId, Criterion, Throughput};
use dez80::register::RegisterPairType;
use dez80::Instruction;
use hacchi::cpu::{ClockEdges, ClockTick, Z80};
use std::time::Duration;

const INSTRUCTION_STREAM: &[u8] = include_bytes!("benchstream.bin");

/// Benchmarks the duration of a single fetch-decode-execute instruction cycle.
fn bench_instruction_cycle(c: &mut Criterion) {
    let bench_stream = Instruction::decode_all(&mut &INSTRUCTION_STREAM[..]);
    let mut group = c.benchmark_group("Fetch-Decode-Execute");

    fn count_throughput_elements(instruction: &Instruction) -> u64 {
        let mut cpu = Z80::default();
        let instruction_bytes = instruction.to_bytes();
        let mut total_edges = ClockEdges(0);
        cpu.sync = Box::new(|edges, _| {
            total_edges += edges;
        });
        cpu.memory.chips.get_mut("RAM").unwrap()[..instruction_bytes.len()]
            .copy_from_slice(&instruction_bytes);
        cpu.reset();
        cpu.step();
        drop(cpu);

        total_edges.to_cycles().0 as u64
    }

    for instruction in bench_stream {
        group.throughput(Throughput::Elements(count_throughput_elements(
            &instruction,
        )));

        group.bench_with_input(
            BenchmarkId::from_parameter(instruction.to_string()),
            &instruction,
            |b, instruction| {
                let instruction_bytes = instruction.to_bytes();

                b.iter_batched(
                    || {
                        let mut cpu = Z80::default();
                        cpu.memory.chips.get_mut("RAM").unwrap()[..instruction_bytes.len()]
                            .copy_from_slice(&instruction_bytes);
                        cpu.reset();
                        cpu
                    },
                    |mut cpu| cpu.step(),
                    BatchSize::PerIteration,
                );
            },
        );
    }

    group.finish();
}

/// Benchmarks the duration of executing a single instruction.
fn bench_execute_instruction(c: &mut Criterion) {
    let bench_stream = Instruction::decode_all(&mut &INSTRUCTION_STREAM[..]);
    let mut group = c.benchmark_group("Execute");

    fn count_throughput_elements(instruction: &Instruction) -> u64 {
        let mut cpu = Z80::default();
        let instruction_bytes = instruction.to_bytes();
        let mut total_edges = ClockEdges(0);
        cpu.sync = Box::new(|edges, _| {
            total_edges += edges;
        });
        cpu.memory.chips.get_mut("RAM").unwrap()[..instruction_bytes.len()]
            .copy_from_slice(&instruction_bytes);
        cpu.reset();
        cpu.instruction = instruction.clone();
        cpu.registers[RegisterPairType::PC] = instruction_bytes.len() as u16;
        cpu.execute_instruction();
        cpu.tick(ClockTick::InstructionCycle);
        drop(cpu);

        (total_edges.0 / 2) as u64
    }

    for instruction in bench_stream {
        group.throughput(Throughput::Elements(count_throughput_elements(
            &instruction,
        )));

        group.bench_with_input(
            BenchmarkId::from_parameter(instruction.to_string()),
            &instruction,
            |b, instruction| {
                let instruction_bytes = instruction.to_bytes();

                b.iter_batched(
                    || {
                        let mut cpu = Z80::default();
                        cpu.memory.chips.get_mut("RAM").unwrap()[..instruction_bytes.len()]
                            .copy_from_slice(&instruction_bytes);
                        cpu.reset();
                        cpu.instruction = instruction.clone();
                        cpu.registers[RegisterPairType::PC] = instruction_bytes.len() as u16;
                        cpu
                    },
                    |mut cpu| cpu.execute_instruction(),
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
    let mut cpu = Z80::default();
    cpu.reset();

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
    targets = bench_instruction_cycle, bench_execute_instruction, bench_step_nop
}
criterion_main!(benches);
