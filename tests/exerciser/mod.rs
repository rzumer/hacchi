use dez80::instruction::Instruction;
use dez80::register::RegisterPairType;
use hacchi::cpu::CPU;
use std::io::Read;

fn run_exerciser(input_bytes: &[u8]) {
    let mut cpu: CPU = CPU::default();
    cpu.reset();

    let mut input_at_pc = &input_bytes[0..]; // TODO: find a better way to traverse the ROM

    while let Some(instruction) = Instruction::decode(&mut input_at_pc.bytes().peekable()) {
        cpu.work_queue.push_back(instruction);

        while !cpu.work_queue.is_empty() {
            cpu.run(4);
        }

        input_at_pc = &input_bytes[cpu.registers[RegisterPairType::PC].full() as usize..];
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
