use dez80::instruction::Instruction;
use dez80::register::{RegisterPairType, SingleRegisterType};
use hacchi::cpu::CPU;
use std::collections::HashMap;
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
            let mut string = String::new();

            loop {
                let c = cpu.memory_at(addr)[0] as char;
                addr = addr.wrapping_add(1);
                if c != '$' {
                    print!("{}", c);
                    string.push(c);
                } else {
                    break;
                }
            }

            if string.trim().is_empty() {
                panic!("error detected");
            }
        }
        _ => {
            panic!(
                "unknown CP/M BDOS system call: 0x{:02X}",
                cpu.registers[SingleRegisterType::C]
            );
        }
    }
}

fn run_exerciser(input_bytes: &[u8]) {
    let mut cpu: CPU = CPU::default();
    cpu.reset();

    cpu.memory[0x100..input_bytes.len() + 0x100].copy_from_slice(input_bytes);
    cpu.memory[5] = 0xC9; // set the RET opcode at the system call memory location so the program can resume
    cpu.registers[RegisterPairType::PC].set_full(0x100);
    cpu.registers[RegisterPairType::SP].set_full(0xFFFE);

    let mut input_at_pc = &cpu.memory[0x100..];
    let mut seen_instructions: HashMap<String, usize> = HashMap::new();

    while let Some(instruction) = Instruction::decode(&mut input_at_pc.bytes().peekable()) {
        cpu.work_queue.push_back(instruction);
        let instruction_str = format!("{}", instruction.r#type);

        if seen_instructions.contains_key(&instruction_str) {
            *seen_instructions.get_mut(&instruction_str).unwrap() += 1;
            let times_seen = seen_instructions.get(&instruction_str).unwrap();
            if times_seen % 100000 == 0 {
                println!(
                    "Decoded instruction {} times: {}",
                    times_seen, instruction.r#type
                );
            }
        } else {
            seen_instructions.insert(instruction_str, 0);
            println!("Decoded new instruction: {}", instruction.r#type);
        }

        cpu.flush();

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
