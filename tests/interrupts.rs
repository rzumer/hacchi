mod common;

use common::System;
use dez80::register::*;
use hacchi::cpu::io::PinSet;
use hacchi::cpu::Z80Variant;
use std::cell::Cell;
use test_case::test_case;

#[test]
fn test_nmi() {
    let mut cpu = System::default();
    cpu.registers[RegisterPairType::PC] = 0;

    // Make sure that B is initialized to 0.
    cpu.registers[SingleRegisterType::B] = 0;

    // Set NOP, DEC B at the start of the program.
    cpu.bus.memory.write_byte(0x0000, 0x00);
    cpu.bus.memory.write_byte(0x0001, 0x05);

    // Set INC B at the NMI service routine.
    cpu.bus.memory.write_byte(0x0066, 0x04);

    // Trigger the NMI pin.
    cpu.pins.nmi.pulse();

    // The CPU executes the first instruction at PC.
    // The NMI request is acknowledged internally, but is not yet serviced.
    cpu.step();
    assert_eq!(0x0001, cpu.registers[RegisterPairType::PC]);
    assert_eq!(0, cpu.registers[SingleRegisterType::B]);
    assert!(cpu.nmi_ack);

    // The CPU processes the NMI and jumps to the service routine,
    // without yet having executed an instruction from it.
    cpu.step();
    assert_eq!(0x0066, cpu.registers[RegisterPairType::PC]);
    assert_eq!(0, cpu.registers[SingleRegisterType::B]);
    assert!(!cpu.nmi_ack);

    // The CPU processes the first instruction in the NMI service routine.
    cpu.step();
    assert_eq!(0x0067, cpu.registers[RegisterPairType::PC]);
    assert_eq!(1, cpu.registers[SingleRegisterType::B]);
    assert!(!cpu.nmi_ack);
}

#[test]
fn test_nmi_return() {
    let mut cpu = System::default();
    cpu.registers[RegisterPairType::PC] = 0;

    // Initialize the interrupt flip-flops to test.
    cpu.iff1 = true;
    cpu.iff2 = true;

    // Set NOP at the start of the program.
    cpu.bus.memory.write_byte(0x0000, 0x00);

    // Set RETN at the NMI service routine.
    cpu.bus.memory.write_byte(0x0066, 0xED);
    cpu.bus.memory.write_byte(0x0067, 0x45);

    // Trigger the NMI pin.
    cpu.pins.nmi.pulse();

    // The CPU executes the first instruction at PC.
    // The NMI request is acknowledged internally, but is not yet serviced.
    // IFF1 is cleared at acknowledgement time, while IFF2 is preserved.
    cpu.step();
    assert_eq!(0x0001, cpu.registers[RegisterPairType::PC]);
    assert!(!cpu.iff1);
    assert!(cpu.iff2);

    // The CPU processes the NMI and jumps to the service routine,
    // without yet having executed an instruction from it.
    cpu.step();
    assert_eq!(0x0066, cpu.registers[RegisterPairType::PC]);
    assert!(!cpu.iff1);
    assert!(cpu.iff2);

    // The CPU processes the return instruction in the NMI service routine,
    // restoring IFF1 from IFF2.
    cpu.pins.int.set(true);
    cpu.step();
    assert_eq!(0x0001, cpu.registers[RegisterPairType::PC]);
    assert!(cpu.iff1);
    assert!(cpu.iff2);
    assert!(!cpu.int_ack);

    // Interrupts were still disabled when the INT line was last sampled,
    // so the request is only accepted after the next instruction.
    cpu.step();
    assert!(cpu.int_ack);
}

#[test]
fn test_int_mode_1() {
    let mut cpu = System::default();
    cpu.registers[RegisterPairType::PC] = 0;

    // Make sure that B is initialized to 0.
    cpu.registers[SingleRegisterType::B] = 0;

    // Enable interrupts and set the mode to 1.
    cpu.iff1 = true;
    cpu.interrupt_mode = 1;

    // Set NOP at the start of the program.
    cpu.bus.memory.write_byte(0x0000, 0x00);

    // Set INC B at the INT service routine.
    cpu.bus.memory.write_byte(0x0038, 0x04);

    // Set the INT pin.
    cpu.pins.int.set(true);

    // The CPU executes the first instruction at PC.
    // The INT request is acknowledged internally, but is not yet serviced.
    cpu.step();
    assert_eq!(0x0001, cpu.registers[RegisterPairType::PC]);
    assert_eq!(0, cpu.registers[SingleRegisterType::B]);
    assert!(cpu.int_ack);

    // Reset the INT pin.
    cpu.pins.int.set(false);

    // The CPU processes the INT and jumps to the service routine,
    // without yet having executed an instruction from it.
    cpu.step();
    assert_eq!(0x0038, cpu.registers[RegisterPairType::PC]);
    assert_eq!(0, cpu.registers[SingleRegisterType::B]);
    assert!(!cpu.int_ack);

    // The CPU processes the first instruction in the INT service routine.
    cpu.step();
    assert_eq!(0x0039, cpu.registers[RegisterPairType::PC]);
    assert_eq!(1, cpu.registers[SingleRegisterType::B]);
    assert!(!cpu.int_ack);
}

#[test]
fn test_int_return() {
    let mut cpu = System::default();
    cpu.registers[RegisterPairType::PC] = 0;

    // Enable interrupts and set the mode to 1.
    cpu.iff1 = true;
    cpu.iff2 = true;
    cpu.interrupt_mode = 1;

    // Set NOP at the start of the program.
    cpu.bus.memory.write_byte(0x0000, 0x00);

    // Set RETI at the INT service routine.
    cpu.bus.memory.write_byte(0x0038, 0xED);
    cpu.bus.memory.write_byte(0x0039, 0x4D);

    // Set the INT pin.
    cpu.pins.int.set(true);

    // The CPU executes the first instruction at PC.
    // The INT request is acknowledged internally, but is not yet serviced.
    // IFF1 and IFF2 are both cleared at acknowledgement time, disabling subsequent interrupt requests.
    cpu.step();
    assert_eq!(0x0001, cpu.registers[RegisterPairType::PC]);
    assert!(!cpu.iff1);
    assert!(!cpu.iff2);

    // Reset the INT pin.
    cpu.pins.int.set(false);

    // The CPU processes the INT and jumps to the service routine,
    // without yet having executed an instruction from it.
    cpu.step();
    assert_eq!(0x0038, cpu.registers[RegisterPairType::PC]);
    assert!(!cpu.iff1);
    assert!(!cpu.iff2);

    // The CPU processes the return instruction in the INT service routine.
    cpu.step();
    assert_eq!(0x0001, cpu.registers[RegisterPairType::PC]);
    assert!(!cpu.iff1);
    assert!(!cpu.iff2);
}

#[test]
fn test_nmi_priority() {
    let mut cpu = System::default();
    cpu.registers[RegisterPairType::PC] = 0;

    // Enable interrupts and set the mode to 1.
    cpu.iff1 = true;
    cpu.iff2 = true;
    cpu.interrupt_mode = 1;

    // Set NOP, NOP, NOP at the start of the program.
    cpu.bus.memory.write_byte(0x0000, 0x00);
    cpu.bus.memory.write_byte(0x0001, 0x00);
    cpu.bus.memory.write_byte(0x0002, 0x00);

    // Set RETN at the NMI service routine.
    cpu.bus.memory.write_byte(0x0066, 0xED);
    cpu.bus.memory.write_byte(0x0067, 0x45);

    // Set RETI at the INT service routine.
    cpu.bus.memory.write_byte(0x0038, 0xED);
    cpu.bus.memory.write_byte(0x0039, 0x4D);

    // Trigger the NMI pin and set the INT pin.
    cpu.pins.nmi.pulse();
    cpu.pins.int.set(true);

    // The CPU executes the first instruction at PC.
    // The NMI request is acknowledged internally, but is not yet serviced.
    // IFF1 is cleared at acknowledgement time, while IFF2 is preserved.
    cpu.step();
    assert_eq!(0x0001, cpu.registers[RegisterPairType::PC]);
    assert!(!cpu.iff1);
    assert!(cpu.iff2);

    // The CPU processes the NMI and jumps to the service routine,
    // without yet having executed an instruction from it.
    // Even though the INT line remains active, it is not serviced,
    // because IFF1 was cleared by the NMI acknowledgement step.
    cpu.step();
    assert_eq!(0x0066, cpu.registers[RegisterPairType::PC]);
    assert!(!cpu.iff1);
    assert!(cpu.iff2);

    // Reset the INT pin.
    cpu.pins.int.set(false);

    // The CPU processes the return instruction in the NMI service routine,
    // restoring IFF1 from IFF2.
    cpu.step();
    assert_eq!(0x0001, cpu.registers[RegisterPairType::PC]);
    assert!(cpu.iff1);
    assert!(cpu.iff2);

    // The CPU processes the next opcode in the main program.
    // Since the INT line was cleared prior to the completion of the NMI service routine,
    // no interrupt is triggered.
    cpu.step();
    assert_eq!(0x0002, cpu.registers[RegisterPairType::PC]);
    assert!(cpu.iff1);
    assert!(cpu.iff2);

    // Set the INT pin.
    cpu.pins.int.set(true);

    // The CPU processes the next opcode in the main program.
    // The INT request is acknowledged internally, but is not yet serviced.
    // IFF1 and IFF2 are both cleared at acknowledgement time, disabling subsequent interrupt requests.
    cpu.step();
    assert_eq!(0x0003, cpu.registers[RegisterPairType::PC]);
    assert!(!cpu.iff1);
    assert!(!cpu.iff2);

    // Reset the INT pin.
    cpu.pins.int.set(false);

    // The CPU processes the INT and jumps to the service routine,
    // without yet having executed an instruction from it.
    cpu.step();
    assert_eq!(0x0038, cpu.registers[RegisterPairType::PC]);
    assert!(!cpu.iff1);
    assert!(!cpu.iff2);

    // The CPU processes the return instruction in the INT service routine.
    cpu.step();
    assert_eq!(0x0003, cpu.registers[RegisterPairType::PC]);
    assert!(!cpu.iff1);
    assert!(!cpu.iff2);
}

#[test]
fn test_nested_nmi() {
    let mut cpu = System::default();
    cpu.registers[RegisterPairType::PC] = 0;

    // Initialize the interrupt flip-flops to test.
    cpu.iff1 = true;
    cpu.iff2 = true;

    // Set NOP, NOP at the start of the program.
    cpu.bus.memory.write_byte(0x0000, 0x00);
    cpu.bus.memory.write_byte(0x0001, 0x00);

    // Set NOP, NOP, RETN at the NMI service routine.
    cpu.bus.memory.write_byte(0x0066, 0x00); // NOP
    cpu.bus.memory.write_byte(0x0067, 0x00); // NOP
    cpu.bus.memory.write_byte(0x0068, 0xED);
    cpu.bus.memory.write_byte(0x0069, 0x45); // RETN

    // Trigger the NMI pin.
    cpu.pins.nmi.pulse();

    // The CPU executes the first instruction at PC.
    // The NMI request is acknowledged internally, but is not yet serviced.
    // IFF1 is cleared at acknowledgement time, while IFF2 is preserved.
    cpu.step();
    assert_eq!(0x0001, cpu.registers[RegisterPairType::PC]);
    assert!(!cpu.iff1);
    assert!(cpu.iff2);

    // The CPU processes the NMI and jumps to the service routine,
    // without yet having executed an instruction from it.
    cpu.step();
    assert_eq!(0x0066, cpu.registers[RegisterPairType::PC]);
    assert!(!cpu.iff1);
    assert!(cpu.iff2);

    // Trigger the NMI pin again at the beginning of the next instruction.
    cpu.bus.device = Box::new(|pins| {
        if pins.m1.get() {
            pins.nmi.pulse();
        }
    });

    // The CPU executes the first instruction in the NMI service routine,
    // and acknowledges the second NMI request.
    // IFF1 is cleared at acknowledgement time, while IFF2 is preserved.
    cpu.step();
    cpu.bus.device = Box::new(|_| {});
    assert_eq!(0x0067, cpu.registers[RegisterPairType::PC]);
    assert!(!cpu.iff1);
    assert!(cpu.iff2);

    // The CPU processes the second NMI and jumps to the service routine again.
    cpu.step();
    assert_eq!(0x0066, cpu.registers[RegisterPairType::PC]);
    assert!(!cpu.iff1);
    assert!(cpu.iff2);

    // The CPU steps through the NOP instructions in the NMI service routine.
    cpu.step();
    assert_eq!(0x0067, cpu.registers[RegisterPairType::PC]);
    cpu.step();
    assert_eq!(0x0068, cpu.registers[RegisterPairType::PC]);

    // The CPU processes the return instruction in the NMI service routine.
    // Because of the nested interrupts, the first return call jumps back into
    // the interrupt service routine.
    cpu.step();
    assert_eq!(0x0067, cpu.registers[RegisterPairType::PC]);
    assert!(cpu.iff1);
    assert!(cpu.iff2);

    // The CPU steps through the NOP instructions in the NMI service routine.
    cpu.step();
    assert_eq!(0x0068, cpu.registers[RegisterPairType::PC]);

    // The CPU processes the return instruction a second time.
    // This time, PC is restored to its value prior to the initial NMI request being processed.
    cpu.step();
    assert_eq!(0x0001, cpu.registers[RegisterPairType::PC]);
    assert!(cpu.iff1);
    assert!(cpu.iff2);
}

/// Returns a function emulating a device that responds to interrupt acknowledge cycles
/// by placing the given bytes on the data bus, one per read cycle. The first byte is always
/// requested by an interrupt acknowledge cycle, and the following ones may be requested
/// by either further acknowledge cycles or memory read cycles.
/// Counts the acknowledge cycles that the device responded to.
fn interrupting_device<'a>(
    response: &'a [u8],
    ack_cycles: &'a Cell<usize>,
) -> Box<dyn FnMut(&PinSet) + 'a> {
    let mut sent = 0;
    let mut reading = false;
    Box::new(move |pins| {
        let ack = pins.m1.get() && pins.iorq.get();
        let operand_read = sent > 0 && !pins.m1.get() && pins.mreq.get() && pins.rd.get();
        let was_reading = std::mem::replace(&mut reading, ack || operand_read);
        if reading && !was_reading {
            sent += 1;
            if ack {
                ack_cycles.set(ack_cycles.get() + 1);
            }
        }

        // Override the value read from memory for as long as the read cycle lasts.
        if reading && sent <= response.len() {
            pins.data.set(response[sent - 1]);
        }
    })
}

/// Services a maskable interrupt and validates the duration of the response in clock cycles,
/// the number of interrupt acknowledge cycles, and the resulting program counter.
/// PC is 0x0101 when the interrupt is serviced, and I is 0x40.
#[test_case(0, &[0x00], 6, 1, 0x0101; "mode 0 NOP")]
#[test_case(0, &[0xFF], 13, 1, 0x0038; "mode 0 RST 38")]
#[test_case(0, &[0xCD, 0x34, 0x12], 19, 1, 0x1234; "mode 0 CALL nn")]
#[test_case(0, &[0xC3, 0x34, 0x12], 12, 1, 0x1234; "mode 0 JP nn")]
#[test_case(0, &[0xCB, 0xC0], 12, 2, 0x0101; "mode 0 SET 0 B")]
#[test_case(0, &[0xDD, 0x21, 0x34, 0x12], 18, 2, 0x0101; "mode 0 LD IX nn")]
#[test_case(0, &[0xDD, 0xCB, 0x01, 0xC6], 27, 2, 0x0101; "mode 0 SET 0 (IX+d)")]
#[test_case(1, &[0x00], 13, 1, 0x0038; "mode 1")]
#[test_case(2, &[0x10], 19, 1, 0x1234; "mode 2 even vector")]
#[test_case(2, &[0x11], 19, 1, 0x5612; "mode 2 odd vector")]
#[test_case(2, &[0xFF], 19, 1, 0xCDAB; "mode 2 page crossing vector")]
fn test_int_response(
    mode: u8,
    response: &[u8],
    expected_cycles: usize,
    expected_ack_cycles: usize,
    expected_pc: u16,
) {
    let ack_cycles = Cell::new(0);
    let mut cpu = System::default();
    cpu.registers[RegisterPairType::PC] = 0x0100;
    cpu.registers[RegisterPairType::SP] = 0x8000;
    cpu.registers[RegisterPairType::IX] = 0x6000;
    cpu.registers[SingleRegisterType::I] = 0x40;
    cpu.iff1 = true;
    cpu.iff2 = true;
    cpu.interrupt_mode = mode;

    // Set the mode 2 vector table.
    cpu.bus.memory.write_byte(0x4010, 0x34);
    cpu.bus.memory.write_byte(0x4011, 0x12);
    cpu.bus.memory.write_byte(0x4012, 0x56);
    cpu.bus.memory.write_byte(0x40FF, 0xAB);
    cpu.bus.memory.write_byte(0x4100, 0xCD);

    // Execute a NOP, after which the INT request is acknowledged.
    cpu.pins.int.set(true);
    cpu.step();
    assert!(cpu.int_ack);
    cpu.pins.int.set(false);
    let refresh = cpu.registers[SingleRegisterType::R];

    cpu.bus.device = interrupting_device(response, &ack_cycles);
    cpu.bus.elapsed_edges = 0;
    cpu.step();

    assert!(!cpu.int_ack);
    assert!(!cpu.iff1);
    assert!(!cpu.iff2);
    assert_eq!(expected_pc, cpu.registers[RegisterPairType::PC]);
    assert_eq!(expected_cycles, cpu.bus.elapsed_cycles());
    assert_eq!(expected_ack_cycles, ack_cycles.get());

    // Memory is refreshed with every opcode fetch.
    assert_eq!(
        refresh as usize + expected_ack_cycles,
        cpu.registers[SingleRegisterType::R] as usize
    );

    // If the service routine was called, the return address must be the PC value preceding
    // the interrupt response, and WZ must hold the address of the routine.
    if cpu.registers[RegisterPairType::SP] != 0x8000 {
        assert_eq!(0x7FFE, cpu.registers[RegisterPairType::SP]);
        assert_eq!(0x01, cpu.bus.memory.read_byte(0x7FFE));
        assert_eq!(0x01, cpu.bus.memory.read_byte(0x7FFF));
        assert_eq!(expected_pc, cpu.registers[RegisterPairType::WZ]);
    }
}

#[test]
fn test_int_mode_0_operands() {
    let ack_cycles = Cell::new(0);
    let mut cpu = System::default();
    cpu.iff1 = true;
    cpu.interrupt_mode = 0;

    cpu.pins.int.set(true);
    cpu.step();
    cpu.pins.int.set(false);

    // Operands are provided by the device rather than by memory.
    cpu.bus.memory.write_byte(0x0001, 0xAA);
    cpu.bus.memory.write_byte(0x0002, 0xAA);
    cpu.bus.device = interrupting_device(&[0xDD, 0x21, 0x34, 0x12], &ack_cycles); // LD IX, 0x1234
    cpu.step();
    assert_eq!(0x1234, cpu.registers[RegisterPairType::IX]);
    assert_eq!(0x0001, cpu.registers[RegisterPairType::PC]);

    // Regular execution then resumes from memory.
    cpu.bus.memory.write_byte(0x0001, 0x06); // LD B, 0xAA
    cpu.step();
    assert_eq!(0xAA, cpu.registers[SingleRegisterType::B]);
    assert_eq!(0x0003, cpu.registers[RegisterPairType::PC]);
}

/// Validates the clock edges at which the M1 and IORQ lines are active during an interrupt
/// acknowledge cycle, where edge 1 is the rising edge of T1.
#[test]
fn test_int_ack_signals() {
    let mut edge = 0;
    let mut m1_edges = vec![];
    let mut iorq_edges = vec![];
    let mut cpu = System::default();
    cpu.iff1 = true;
    cpu.interrupt_mode = 1;

    cpu.pins.int.set(true);
    cpu.step();
    cpu.pins.int.set(false);

    cpu.bus.device = Box::new(|pins| {
        edge += 1;
        if pins.m1.get() {
            m1_edges.push(edge);
        }
        if pins.iorq.get() {
            iorq_edges.push(edge);
        }
    });
    cpu.step();
    drop(cpu);

    // IORQ is activated with the falling edge of the first automatic WAIT state,
    // and remains active until the data bus is sampled with the rising edge of T3.
    assert_eq!((1..=8).collect::<Vec<_>>(), m1_edges);
    assert_eq!((6..=8).collect::<Vec<_>>(), iorq_edges);
}

#[test]
fn test_int_response_wait() {
    let mut held_edges = 0;
    let mut cpu = System::default();
    cpu.iff1 = true;
    cpu.interrupt_mode = 1;

    cpu.pins.int.set(true);
    cpu.step();
    cpu.pins.int.set(false);

    // Hold the WAIT line for 5 clock edges starting from the interrupt acknowledge signal.
    // The line is first sampled 2 edges after the signal, then once per additional WAIT state,
    // so 2 of them are inserted.
    cpu.bus.device = Box::new(|pins| {
        if pins.m1.get() && pins.iorq.get() {
            held_edges += 1;
            pins.wait.set(held_edges <= 5);
        }
    });
    cpu.bus.elapsed_edges = 0;
    cpu.step();
    assert_eq!(13 + 2, cpu.bus.elapsed_cycles());
}

#[test]
fn test_nmi_response_duration() {
    let mut cpu = System::default();
    cpu.pins.nmi.pulse();
    cpu.step();

    cpu.bus.elapsed_edges = 0;
    cpu.step();
    assert_eq!(0x0066, cpu.registers[RegisterPairType::PC]);
    assert_eq!(0x0066, cpu.registers[RegisterPairType::WZ]);
    assert_eq!(11, cpu.bus.elapsed_cycles());
}

#[test]
fn test_nmi_edge_triggered() {
    let mut cpu = System::default();

    // Holding the NMI line only triggers a single request.
    cpu.pins.nmi.set(true);
    cpu.step();
    cpu.step();
    assert_eq!(0x0066, cpu.registers[RegisterPairType::PC]);
    cpu.step();
    assert!(!cpu.nmi_ack);
    cpu.step();
    assert_eq!(0x0068, cpu.registers[RegisterPairType::PC]);

    // Releasing the line does not trigger a request, but activating it again does.
    cpu.pins.nmi.set(false);
    cpu.step();
    assert!(!cpu.nmi_ack);
    cpu.pins.nmi.set(true);
    cpu.step();
    assert!(cpu.nmi_ack);
}

/// Pulses the NMI line right after the given clock edge of a 4-cycle NOP instruction.
/// Requests made before the rising edge of the last clock cycle are acknowledged
/// at the end of the instruction, and later ones are delayed until the next instruction.
#[test_case(1, true; "first rising edge")]
#[test_case(6, true; "before last rising edge")]
#[test_case(7, false; "last rising edge")]
#[test_case(8, false; "last falling edge")]
fn test_nmi_sampling(pulse_edge: usize, expected: bool) {
    let mut edge = 0;
    let mut cpu = System::default();
    cpu.bus.device = Box::new(move |pins| {
        edge += 1;
        if edge == pulse_edge {
            pins.nmi.pulse();
        }
    });

    cpu.step();
    assert_eq!(expected, cpu.nmi_ack);
    cpu.step();
    assert_eq!(!expected, cpu.nmi_ack);
}

/// Activates the NMI line for 3 clock cycles starting right after the given clock edge of an NMI response.
/// The edge detection is held in reset until the rising edge that follows the 11-cycle response, so any
/// request made before then is ignored, even if the line is still active when the detection resumes.
#[test_case(1, false; "first rising edge")]
#[test_case(21, false; "last rising edge")]
#[test_case(22, false; "last falling edge")]
#[test_case(23, true; "first rising edge of the service routine")]
fn test_nmi_during_response(request_edge: usize, expected: bool) {
    let mut edge = 0;
    let mut cpu = System::default();
    cpu.pins.nmi.pulse();
    cpu.step();
    assert!(cpu.nmi_ack);

    cpu.bus.device = Box::new(move |pins| {
        edge += 1;
        pins.nmi.set((request_edge..request_edge + 6).contains(&edge));
    });
    cpu.step();
    assert_eq!(0x0066, cpu.registers[RegisterPairType::PC]);
    assert!(!cpu.nmi_ack);

    // The first instruction of the service routine is always executed.
    cpu.step();
    assert_eq!(0x0067, cpu.registers[RegisterPairType::PC]);
    assert_eq!(expected, cpu.nmi_ack);
}

/// Activates the NMI line right after the given clock edge of a reset that lasts for 10 edges.
/// The edge detection is held in reset until the rising edge of the last clock cycle, so requests made before then
/// are ignored, even if the line is still active. This is the case in simulations of the Visual 6502 project's netlist
/// and of the model of Nuked-MD-FPGA.
#[test_case(8, false; "before last rising edge")]
#[test_case(9, true; "after last rising edge")]
#[test_case(10, true; "after last falling edge")]
fn test_nmi_during_reset(request_edge: usize, expected: bool) {
    let mut edge = 0;
    let mut cpu = System::default();
    cpu.pins.reset.set(true);
    cpu.bus.device = Box::new(move |pins| {
        edge += 1;
        pins.reset.set(edge < 6);
        pins.nmi.set(edge >= request_edge);
    });
    cpu.step();
    assert_eq!(10, cpu.bus.elapsed_edges);

    // The first instruction is always executed.
    cpu.step();
    assert_eq!(0x0001, cpu.registers[RegisterPairType::PC]);
    assert_eq!(expected, cpu.nmi_ack);
}

#[test]
fn test_nmi_during_int_response() {
    let mut cpu = System::default();
    cpu.iff1 = true;
    cpu.iff2 = true;
    cpu.interrupt_mode = 1;
    cpu.pins.int.set(true);
    cpu.step();
    cpu.pins.int.set(false);

    // An NMI requested during an INT response is serviced right after it.
    cpu.pins.nmi.pulse();
    cpu.step();
    assert_eq!(0x0038, cpu.registers[RegisterPairType::PC]);
    assert!(cpu.nmi_ack);
    cpu.step();
    assert_eq!(0x0066, cpu.registers[RegisterPairType::PC]);
}

/// An NMI that is accepted at the end of an EI instruction leaves IFF2 set, so that RETN enables interrupts again.
/// Visual Z80 clears it instead, due to a conflict between signals that its simulation resolves incorrectly:
/// <https://github.com/hoglet67/Z80Decoder/wiki/NMI-during-EI-Anomaly>
/// David Banks could not reproduce this on real hardware: <https://stardot.org.uk/forums/viewtopic.php?t=24662>
#[test]
fn test_nmi_after_ei() {
    let mut cpu = System::default();
    cpu.bus.memory.write_byte(0x0000, 0xFB); // EI
    cpu.bus.memory[0x0066..0x0068].copy_from_slice(&[0xED, 0x45]); // RETN

    cpu.pins.nmi.pulse();
    cpu.step();
    assert!(cpu.nmi_ack);
    assert!(!cpu.iff1);
    assert!(cpu.iff2);

    cpu.step();
    cpu.step();
    assert_eq!(0x0001, cpu.registers[RegisterPairType::PC]);
    assert!(cpu.iff1);
}

/// Validates the P/V flag after LD A,I when interrupts are requested during the instruction.
/// Only maskable interrupts clear IFF2, and non-maskable ones have priority over them.
/// Zilog CMOS models keep the flag set by accepting maskable interrupts one instruction later.
#[test_case(Z80Variant::NMOS, false, false, true; "no interrupt")]
#[test_case(Z80Variant::NMOS, true, false, false; "INT")]
#[test_case(Z80Variant::NMOS, false, true, true; "NMI")]
#[test_case(Z80Variant::NMOS, true, true, true; "both")]
#[test_case(Z80Variant::NEC, true, false, false; "NEC INT")]
#[test_case(Z80Variant::NEC, true, true, true; "NEC both")]
#[test_case(Z80Variant::CMOS, false, false, true; "CMOS no interrupt")]
#[test_case(Z80Variant::CMOS, true, false, true; "CMOS INT")]
#[test_case(Z80Variant::CMOS, false, true, true; "CMOS NMI")]
#[test_case(Z80Variant::CMOS, true, true, true; "CMOS both")]
fn test_ld_a_i_parity(variant: Z80Variant, int: bool, nmi: bool, expected: bool) {
    let mut cpu = System::default();
    cpu.variant = variant;
    cpu.iff1 = true;
    cpu.iff2 = true;
    cpu.bus.memory[..2].copy_from_slice(&[0xED, 0x57]); // LD A, I
    cpu.pins.int.set(int);
    cpu.pins.nmi.set(nmi);
    cpu.step();
    let is_delayed = variant == Z80Variant::CMOS;
    assert_eq!(int && !nmi && !is_delayed, cpu.int_ack);
    assert_eq!(nmi, cpu.nmi_ack);
    assert_eq!(expected, cpu.registers.flag(Flag::PV));

    // A delayed interrupt is accepted after the next instruction.
    if int && !nmi && is_delayed {
        cpu.step();
        assert!(cpu.int_ack);
    }
}

#[test]
fn test_reset_clears_interrupt_state() {
    let mut cpu = System::default();
    cpu.bus.memory.write_byte(0x0000, 0x76); // HALT
    cpu.step();
    assert!(cpu.pins.halt.get());
    cpu.pins.nmi.pulse();

    cpu.reset();
    cpu.bus.memory.write_byte(0x0000, 0x00); // NOP
    cpu.step();
    assert!(!cpu.pins.halt.get());
    assert!(!cpu.nmi_ack);
    assert_eq!(0x0001, cpu.registers[RegisterPairType::PC]);

    // An acknowledged request is also discarded.
    cpu.pins.nmi.pulse();
    cpu.step();
    assert!(cpu.nmi_ack);
    cpu.reset();
    cpu.step();
    assert_eq!(0x0001, cpu.registers[RegisterPairType::PC]);
}
