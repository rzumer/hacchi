use dez80::register::*;
use hacchi::cpu::Z80;

#[test]
fn test_nmi() {
    let opcodes = [0x00, 0x00]; // NOP, NOP

    let mut cpu: Z80 = Z80::default();
    cpu.registers[RegisterPairType::PC] = 0;

    // Make sure that B is initialized to 0.
    cpu.registers[SingleRegisterType::B] = 0;

    for i in 0..opcodes.len() {
        cpu.memory.write_byte(
            cpu.registers[RegisterPairType::PC].wrapping_add(i as u16),
            opcodes[i],
        );
    }

    // Set INC B, NOP at the NMI service routine.
    cpu.memory.write_byte(0x0066, 0x04); // INC B
    cpu.memory.write_byte(0x0067, 0x00); // NOP

    cpu.pins.nmi.set(true);
    cpu.step();

    // The NMI request should be acknowledged, but not yet serviced.
    assert_eq!(1, cpu.registers[RegisterPairType::PC]);
    assert_eq!(0, cpu.registers[SingleRegisterType::B]);
    assert_eq!(true, cpu.nmi_ack);

    cpu.pins.nmi.set(false);
    cpu.step();

    // The CPU should jump to the NMI service routine and execute
    // the first instruction found there.
    assert_eq!(0x0067, cpu.registers[RegisterPairType::PC]);
    assert_eq!(1, cpu.registers[SingleRegisterType::B]);
    assert_eq!(false, cpu.nmi_ack);

    cpu.step();

    // The CPU should continue executing as normal.
    assert_eq!(0x0068, cpu.registers[RegisterPairType::PC]);
    assert_eq!(1, cpu.registers[SingleRegisterType::B]);
    assert_eq!(false, cpu.nmi_ack);
}

#[test]
fn test_nmi_return() {
    let opcodes = [0x00, 0x00]; // NOP, NOP

    let mut cpu: Z80 = Z80::default();
    cpu.registers[RegisterPairType::PC] = 0;

    // Initialize the interrupt flip-flops to test.
    cpu.iff1 = true;
    cpu.iff2 = false;

    for i in 0..opcodes.len() {
        cpu.memory.write_byte(
            cpu.registers[RegisterPairType::PC].wrapping_add(i as u16),
            opcodes[i],
        );
    }

    // Set NOP, RETN at the NMI service routine.
    cpu.memory.write_byte(0x0066, 0x00); // NOP
    cpu.memory.write_byte(0x0067, 0xED);
    cpu.memory.write_byte(0x0068, 0x45); // RETN

    cpu.pins.nmi.set(true);
    cpu.step();
    // The NMI request should be acknowledged, with IFF1 backed up into IFF2, then cleared.
    assert_eq!(false, cpu.iff1);
    assert_eq!(true, cpu.iff2);

    cpu.pins.nmi.set(false);
    cpu.step();
    // The first instruction in the NMI service routine should be executed.
    assert_eq!(false, cpu.iff1);
    assert_eq!(true, cpu.iff2);

    cpu.step();
    // The return instruction should be executed, restoring IFF1 from IFF2.
    assert_eq!(true, cpu.iff1);
    assert_eq!(true, cpu.iff2);
}
