#[macro_use]
extern crate criterion;

use criterion::{BenchmarkId, Criterion};
use dez80::instruction::InstructionDecoder;
use dez80::{Instruction, RegisterPairType};
use hacchi::cpu::{InstructionExt, Z80};
use std::time::Duration;

const ZEXALL: &[u8] = include_bytes!("../tests/exerciser/zexall.com");

fn run_zexall_test(test_idx: usize, instruction_cap: usize) {
    let mut cpu: Z80 = Z80::default();
    cpu.reset();

    cpu.memory.chips.get_mut("RAM").unwrap()[0x100..ZEXALL.len() + 0x100].copy_from_slice(ZEXALL);
    cpu.memory.write_byte(5, 0xC9); // set the RET opcode at the system call memory location so the program can resume
    cpu.registers[RegisterPairType::PC] = 0x1AE2;
    cpu.registers[RegisterPairType::SP] = 0xFFFE;
    cpu.registers[RegisterPairType::HL] = 0x013A + 2 * test_idx as u16;

    let mut decoder = InstructionDecoder::new();
    let mut instruction_count = 0; // used to cap the number of executed instructions for benchmarking

    loop {
        let mut instruction = None;
        for i in 0..std::u16::MAX {
            instruction = decoder.decode_byte(
                cpu.memory
                    .read_byte(cpu.registers[RegisterPairType::PC].wrapping_add(i)),
            );

            if instruction.is_some() {
                break;
            }
        }

        instruction_count += 1;
        cpu.work_queue
            .push_back(instruction.expect("instruction decoding failed"));
        cpu.flush();

        match cpu.registers[RegisterPairType::PC] {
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

fn bench_instruction_length(c: &mut Criterion) {
    const INSTRUCTION_STREAM: &[u8] = &[
        0x00, // NOP
        0x01, 0x02, 0x03, // LD BC, **
        0x04, // INC B
        0x05, // DEC B
        0x06, 0x07, // LD B, *
        0x08, // RLCA
        0x09, // ADD HL, BC
        0x0A, // LD A, (BC)
        0xED, 0x5E, // IM 2
        0xED, 0x61, // OUT (C), H
        0xCB, 0x00, // RLC B
        0xCB, 0x46, // BIT 0, (HL)
        0xFD, 0x39, // ADD IY, SP
        0xDD, 0x77, 0x11, // LD (IX + 0x11), A
        0xDD, 0xCB, 0x22, 0x06, // RLC (IX + 0x22)
        0xFD, 0xCB, 0x33, 0x46, // BIT 0, (IY + 0x33)
    ];

    let instructions = Instruction::decode_all(&mut INSTRUCTION_STREAM);

    c.bench_function("Instruction::length", |b| {
        b.iter(|| {
            instructions.iter().for_each(|i| {
                i.length();
            })
        })
    });
}

criterion_group!(bench, bench_instruction_length, bench_zexall);
criterion_main!(bench);
