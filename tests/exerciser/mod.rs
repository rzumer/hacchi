use dez80::instruction::Instruction;
use dez80::register::{RegisterPairType, SingleRegisterType};
use hacchi::cpu::CPU;
use std::io::Read;

/// Emulates CP/M BDOS calls needed by the Z80 instruction exerciser.
/// Reference: [rz80](https://docs.rs/crate/rz80/0.1.1/source/tests/test_zex.rs)
fn bdos_syscall(cpu: &mut CPU) {
    match cpu.registers[SingleRegisterType::C] {
        2 => {
            // output a character
            print!("{}", cpu.registers[SingleRegisterType::E] as char);
        }
        9 => {
            // output a string
            let mut addr = cpu.registers[RegisterPairType::DE].full();

            loop {
                let c = cpu.memory_at(addr)[0];
                addr = addr.wrapping_add(1);
                if c != b'$' {
                    print!("{}", c as char);
                } else {
                    break;
                }
            }
        }
        _ => {
            panic!(
                "unknown CP/M BDOS system call: 0x{:02X}",
                cpu.registers[SingleRegisterType::C]
            );
        }
    }

    cpu.ret(None);
}

fn run_exerciser(input_bytes: &[u8]) {
    let mut cpu: CPU = CPU::default();
    cpu.reset();

    cpu.memory[0x100..input_bytes.len() + 0x100].copy_from_slice(input_bytes);
    cpu.registers[RegisterPairType::PC].set_full(0x100);
    cpu.registers[RegisterPairType::SP].set_full(0xF000);

    let mut input_at_pc = &cpu.memory[0x100..];

    while let Some(instruction) = Instruction::decode(&mut input_at_pc.bytes().peekable()) {
        cpu.work_queue.push_back(instruction);

        while !cpu.work_queue.is_empty() {
            cpu.run(4);
        }

        match cpu.registers[RegisterPairType::PC].full() {
            5 => bdos_syscall(&mut cpu),
            0 => break,
            val => assert!(
                val > 0x100,
                "infinite loop detected (jump before the program)"
            ),
        };

        input_at_pc = &cpu.memory[cpu.registers[RegisterPairType::PC].full() as usize..];
    }
}

#[test]
#[ignore]
fn zexdoc() {
    let input_bytes: &[u8] = include_bytes!("zexdoc.com");
    run_exerciser(input_bytes);
}

#[test]
#[ignore]
fn zexall() {
    let input_bytes: &[u8] = include_bytes!("zexall.com");
    run_exerciser(input_bytes);
}
