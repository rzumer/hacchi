use dez80::register::*;
use hacchi::cpu::{ClockEdges, Z80};
use std::cell::Cell;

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

#[test]
fn test_int_mode_1() {
    let opcodes = [0x00, 0x00]; // NOP, NOP

    let mut cpu: Z80 = Z80::default();
    cpu.registers[RegisterPairType::PC] = 0;

    // Make sure that B is initialized to 0.
    cpu.registers[SingleRegisterType::B] = 0;

    // Enable interrupts and set the mode to 1.
    cpu.iff1 = true;
    cpu.interrupt_mode = 1;

    for i in 0..opcodes.len() {
        cpu.memory.write_byte(
            cpu.registers[RegisterPairType::PC].wrapping_add(i as u16),
            opcodes[i],
        );
    }

    // Set INC B, NOP at the INT service routine.
    cpu.memory.write_byte(0x0038, 0x04); // INC B
    cpu.memory.write_byte(0x0039, 0x00); // NOP

    cpu.pins.int.set(true);
    cpu.step();

    // The INT request should be acknowledged, but not yet serviced.
    assert_eq!(1, cpu.registers[RegisterPairType::PC]);
    assert_eq!(0, cpu.registers[SingleRegisterType::B]);
    assert_eq!(true, cpu.int_ack);

    cpu.pins.int.set(false);
    cpu.step();

    // The CPU should jump to the INT service routine and execute
    // the first instruction found there.
    assert_eq!(0x0039, cpu.registers[RegisterPairType::PC]);
    assert_eq!(1, cpu.registers[SingleRegisterType::B]);
    assert_eq!(false, cpu.int_ack);

    cpu.step();

    // The CPU should continue executing as normal.
    assert_eq!(0x003A, cpu.registers[RegisterPairType::PC]);
    assert_eq!(1, cpu.registers[SingleRegisterType::B]);
    assert_eq!(false, cpu.int_ack);
}

#[test]
fn test_int_return() {
    let opcodes = [0x00, 0x00]; // NOP, NOP

    let mut cpu: Z80 = Z80::default();
    cpu.registers[RegisterPairType::PC] = 0;

    // Enable interrupts and set the mode to 1.
    cpu.iff1 = true;
    cpu.iff2 = true;
    cpu.interrupt_mode = 1;

    for i in 0..opcodes.len() {
        cpu.memory.write_byte(
            cpu.registers[RegisterPairType::PC].wrapping_add(i as u16),
            opcodes[i],
        );
    }

    // Set EI, RETI at the INT service routine.
    cpu.memory.write_byte(0x0038, 0xFB); // EI
    cpu.memory.write_byte(0x0039, 0xED);
    cpu.memory.write_byte(0x003A, 0x4D); // RETI

    cpu.pins.int.set(true);
    cpu.step();
    // The INT request should be acknowledged, with IFF1 and IFF2 both cleared.
    assert_eq!(false, cpu.iff1);
    assert_eq!(false, cpu.iff2);

    cpu.pins.int.set(false);
    cpu.step();
    // The first instruction in the INT service routine should be executed, enabling interrupts.
    assert_eq!(true, cpu.iff1);
    assert_eq!(true, cpu.iff2);

    cpu.step();
    // The return instruction should be executed.
    assert_eq!(true, cpu.iff1);
    assert_eq!(true, cpu.iff2);
}

#[test]
fn test_nmi_priority() {
    let opcodes = [0x00, 0x00, 0x00]; // NOP, NOP, NOP

    let mut cpu: Z80 = Z80::default();
    cpu.registers[RegisterPairType::PC] = 0;

    // Enable interrupts and set the mode to 1.
    cpu.iff1 = true;
    cpu.iff2 = false;
    cpu.interrupt_mode = 1;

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

    // Set EI, RETI at the INT service routine.
    cpu.memory.write_byte(0x0038, 0xFB); // EI
    cpu.memory.write_byte(0x0039, 0xED);
    cpu.memory.write_byte(0x003A, 0x4D); // RETI

    cpu.pins.nmi.set(true);
    cpu.pins.int.set(true);
    cpu.step();
    assert_eq!(1, cpu.registers[RegisterPairType::PC]);
    // The NMI request should be acknowledged, with IFF1 backed up into IFF2, then cleared.
    assert_eq!(false, cpu.iff1);
    assert_eq!(true, cpu.iff2);

    cpu.pins.nmi.set(false);
    cpu.step();
    // The first instruction in the NMI service routine should be executed.
    // Even though the INT line remains active, it is not serviced,
    // because IFF1 was cleared by the NMI acknowledgement step.
    assert_eq!(false, cpu.iff1);
    assert_eq!(true, cpu.iff2);

    cpu.pins.int.set(false);
    cpu.step();
    // The return instruction should be executed, restoring IFF1 from IFF2.
    assert_eq!(true, cpu.iff1);
    assert_eq!(true, cpu.iff2);

    cpu.step();
    // Since the INT line was cleared prior to the completion of the NMI service routine,
    // no interrupt is triggered. The next opcode of the main program should be processed.
    assert_eq!(2, cpu.registers[RegisterPairType::PC]);
    assert_eq!(true, cpu.iff1);
    assert_eq!(true, cpu.iff2);

    cpu.pins.int.set(true);
    cpu.step();
    // The INT request should be acknowledged, with IFF1 and IFF2 both cleared.
    assert_eq!(false, cpu.iff1);
    assert_eq!(false, cpu.iff2);

    cpu.pins.int.set(false);
    cpu.step();
    // The first instruction in the INT service routine should be executed, enabling interrupts.
    assert_eq!(true, cpu.iff1);
    assert_eq!(true, cpu.iff2);

    cpu.step();
    // The return instruction should be executed.
    assert_eq!(true, cpu.iff1);
    assert_eq!(true, cpu.iff2);
}

#[test]
fn test_nested_nmi() {
    let opcodes = [0x00, 0x00]; // NOP, NOP

    let mut cpu: Z80 = Z80::default();
    cpu.registers[RegisterPairType::PC] = 0;

    // Enable the interrupts flip-flops to test.
    cpu.iff1 = true;
    cpu.iff2 = false;

    for i in 0..opcodes.len() {
        cpu.memory.write_byte(
            cpu.registers[RegisterPairType::PC].wrapping_add(i as u16),
            opcodes[i],
        );
    }

    // Set NOP, NOP, NOP, RETN at the NMI service routine.
    cpu.memory.write_byte(0x0066, 0x00); // NOP
    cpu.memory.write_byte(0x0067, 0x00); // NOP
    cpu.memory.write_byte(0x0068, 0x00); // NOP
    cpu.memory.write_byte(0x0069, 0xED); // NOP
    cpu.memory.write_byte(0x006A, 0x45); // RETN

    cpu.pins.nmi.set(true);
    cpu.step();
    assert_eq!(0x0001, cpu.registers[RegisterPairType::PC]);
    // The NMI request should be acknowledged, with IFF1 backed up into IFF2, then cleared.
    assert_eq!(false, cpu.iff1);
    assert_eq!(true, cpu.iff2);

    cpu.pins.nmi.set(false);
    cpu.step();
    assert_eq!(0x0067, cpu.registers[RegisterPairType::PC]);
    // The first instruction in the NMI service routine should be executed.
    assert_eq!(false, cpu.iff1);
    assert_eq!(true, cpu.iff2);

    cpu.pins.nmi.set(true);
    cpu.step();
    assert_eq!(0x0068, cpu.registers[RegisterPairType::PC]);
    // The second NMI request should be acknowledged.
    // This time, IFF1 is false, so backing it up clears IFF2 as well.
    assert_eq!(false, cpu.iff1);
    assert_eq!(false, cpu.iff2);

    cpu.pins.nmi.set(false);
    cpu.step();
    // The second NMI request is executed.
    assert_eq!(0x0067, cpu.registers[RegisterPairType::PC]);

    cpu.step();
    assert_eq!(0x0068, cpu.registers[RegisterPairType::PC]);

    cpu.step();
    assert_eq!(0x0069, cpu.registers[RegisterPairType::PC]);

    cpu.step();
    // The second NMI routine's return instruction should be executed,
    // reverting the program counter to its value prior to acknowledgement.
    assert_eq!(0x0068, cpu.registers[RegisterPairType::PC]);

    cpu.step();
    assert_eq!(0x0069, cpu.registers[RegisterPairType::PC]);

    cpu.step();
    // The first NMI routine's return instruction should be executed.
    assert_eq!(0x0001, cpu.registers[RegisterPairType::PC]);
}

#[test]
fn test_bus_request_release() {
    // Request the bus for 3 cycles from the time it is acknowledged.
    let edges = Cell::new(0);
    let mut held_edges = 0;
    let mut cpu: Z80 = Z80::default();
    cpu.pins.busrq.set(true);
    cpu.sync = Box::new(|elapsed, pins| {
        edges.set(edges.get() + elapsed.0);
        if pins.busack.get() {
            held_edges += elapsed.0;
            pins.busrq.set(held_edges < 6);
        }
    });
    cpu.step();
    assert_eq!(false, cpu.pins.busack.get());
    assert!(edges.get() >= ClockEdges::from_cycles(4 + 3).0);
    assert_eq!(0x0001, cpu.registers[RegisterPairType::PC]);
}
