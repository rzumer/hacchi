use dez80::instruction::Instruction;
use dez80::register::{RegisterPairType, SingleRegisterType};
use hacchi::cpu::CPU;
use std::io::Read;

/// Emulates CP/M BDOS calls needed by the Z80 instruction exerciser.
/// Reference: [rz80](https://docs.rs/crate/rz80/0.1.1/source/tests/test_zex.rs)
fn bdos_syscall(cpu: &mut CPU) -> String {
    let mut string = String::new();

    match cpu.registers[SingleRegisterType::C] {
        2 => {
            // output a character
            let character = cpu.registers[SingleRegisterType::E] as char;
            string.push(character);
        }
        9 => {
            // output a string
            let mut mem = cpu.memory_at(cpu.registers[RegisterPairType::DE].full());

            while mem[0] as char != '$' {
                string.push(mem[0] as char); // add a character to the string
                mem = &mem[1..]; // move to the next character
            }
        }
        _ => {
            panic!(
                "unknown CP/M BDOS system call: 0x{:02X}",
                cpu.registers[SingleRegisterType::C]
            );
        }
    }

    print!("{}", string);
    string
}

fn run_exerciser(input_bytes: &[u8]) {
    let mut cpu: CPU = CPU::default();
    cpu.reset();

    cpu.memory[0x100..input_bytes.len() + 0x100].copy_from_slice(input_bytes);
    cpu.memory[5] = 0xC9; // set the RET opcode at the system call memory location so the program can resume
    cpu.registers[RegisterPairType::PC].set_full(0x100);
    cpu.registers[RegisterPairType::SP].set_full(0xFFFE);

    let mut input_at_pc = &cpu.memory[0x100..];

    while let Some(instruction) = Instruction::decode(&mut input_at_pc.bytes()) {
        cpu.work_queue.push_back(instruction);
        cpu.flush();

        match cpu.registers[RegisterPairType::PC].full() {
            5 => {
                if bdos_syscall(&mut cpu).trim().is_empty() {
                    // This behavior is unique to ZEXDOC/ZEXALL tests.
                    // A whitespace-only string is output after printing
                    // checksums following an error. We could detect
                    // strings that contain "ERROR" as well, but this
                    // would not allow the rest of the line, including
                    // checksums, to be displayed.
                    panic!("error detected");
                }
            }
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
