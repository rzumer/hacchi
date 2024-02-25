#[macro_use]
extern crate criterion;

use criterion::{BenchmarkId, Criterion};
use dez80::Instruction;
use hacchi::cpu::Z80;

const INSTRUCTION_STREAM: &[u8] = include_bytes!("allinstructions.bin");

fn bench_fetch_decode_execute(c: &mut Criterion) {
    let mut group = c.benchmark_group("Fetch-Decode-Execute");
    let all_instructions = Instruction::decode_all(&mut &INSTRUCTION_STREAM[..]);

    for instruction in all_instructions {
        group.bench_with_input(
            BenchmarkId::from_parameter(instruction.to_string()),
            &instruction,
            |b, instruction| {
                let instruction_bytes = instruction.to_bytes();

                b.iter_with_setup(
                    || {
                        let mut cpu = Z80::default();
                        cpu.memory.chips.get_mut("RAM").unwrap()[..instruction_bytes.len()]
                            .copy_from_slice(&instruction_bytes);
                        cpu.reset();
                        cpu
                    },
                    |mut cpu| cpu.step(),
                );
            },
        );
    }
}

criterion_group!(bench, bench_fetch_decode_execute);
criterion_main!(bench);
