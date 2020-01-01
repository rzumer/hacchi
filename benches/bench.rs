#[macro_use]
extern crate criterion;

use criterion::{BenchmarkId, Criterion};
use dez80::{Instruction, RegisterPairType};
use hacchi::cpu::CPU;
use std::io::Read;
use std::time::Duration;

const ZEXALL: &[u8] = include_bytes!("../tests/exerciser/zexall.com");

fn run_zexall_test(test_idx: usize, instruction_cap: usize) {
    let mut cpu: CPU = CPU::default();
    cpu.reset();

    cpu.memory[0x100..ZEXALL.len() + 0x100].copy_from_slice(ZEXALL);
    cpu.memory[5] = 0xC9; // set the RET opcode at the system call memory location so the program can resume
    cpu.registers[RegisterPairType::PC].set_full(0x1AE2);
    cpu.registers[RegisterPairType::SP].set_full(0xFFFE);
    cpu.registers[RegisterPairType::HL].set_full(0x013A + 2 * test_idx as u16);

    let mut input_at_pc = &cpu.memory[cpu.registers[RegisterPairType::PC].full() as usize..];
    let mut instruction_count = 0; // used to cap the number of executed instructions for benchmarking

    while let Some(instruction) = Instruction::decode(&mut input_at_pc.bytes()) {
        instruction_count += 1;
        cpu.work_queue.push_back(instruction);
        cpu.flush();

        match cpu.registers[RegisterPairType::PC].full() {
            0 => break, // Test execution has completed.
            5 => {}     // PC/M BDOS system call, ignored.
            val => assert!(
                val > 0x100,
                "infinite loop detected (jump before the program)"
            ),
        };

        if instruction_count >= instruction_cap {
            return;
        }

        input_at_pc = &cpu.memory[cpu.registers[RegisterPairType::PC].full() as usize..];
    }
}

fn bench_zexall(c: &mut Criterion) {
    let instruction_cap = 1_000_000;
    let mut group = c.benchmark_group("ZEXALL");
    group.sample_size(10);
    group.measurement_time(Duration::new(10, 0));

    for i in 0..67 {
        group.bench_with_input(BenchmarkId::from_parameter(i), &i, |b, &i| {
            b.iter(|| run_zexall_test(i, instruction_cap));
        });
    }

    group.finish();
}

criterion_group!(bench, bench_zexall);
criterion_main!(bench);
