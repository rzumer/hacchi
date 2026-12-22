//! Validates the bus cycles against timing diagrams.
//!
//! The diagrams are based on the Zilog Z80 CPU User Manual (UM008011-0816) and the NEC µPD780 datasheet. They were
//! also validated with a simulation of the transistors of an NMOS Z80, using the netlist of the Visual 6502 project.

mod common;

use common::System;
use hacchi::cpu::{
    io::PinSet,
    register::{RegisterPairType, SingleRegisterType::*},
};
use std::cell::Cell;
use test_case::test_case;

type Signal = fn(&PinSet) -> &Cell<bool>;

const INPUTS: [(&str, Signal); 4] = [
    ("WAIT", |pins| &pins.wait),
    ("BUSRQ", |pins| &pins.busrq),
    ("INT", |pins| &pins.int),
    ("RESET", |pins| &pins.reset),
];

const OUTPUTS: [(&str, Signal); 8] = [
    ("M1", |pins| &pins.m1),
    ("MREQ", |pins| &pins.mreq),
    ("IORQ", |pins| &pins.iorq),
    ("RD", |pins| &pins.rd),
    ("WR", |pins| &pins.wr),
    ("RFSH", |pins| &pins.rfsh),
    ("HALT", |pins| &pins.halt),
    ("BUSACK", |pins| &pins.busack),
];

/// Runs instructions for the duration of a timing diagram, and compares the state of the pins with it.
///
/// Every row consists of the name of a signal, followed by its state after the rising and falling edges
/// of every clock cycle, where `#` is active and `_` is inactive. Input signals are driven according to the diagram, which
/// has to include all output signals that become active. The optional `A` row holds the address in every clock cycle.
/// The first row may be used for comments.
#[track_caller]
fn check(system: &mut System, diagram: &str) {
    let rows: Vec<(&str, Vec<&str>)> = diagram
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .skip(1)
        .map(|line| {
            let mut columns = line.split_whitespace();
            (columns.next().unwrap(), columns.collect())
        })
        .collect();
    let find = |name: &str| rows.iter().find(|(row, _)| *row == name).map(|(_, columns)| columns);
    let cycles = rows[0].1.len();
    let state = |columns: &[&str], edge: usize| {
        columns.get(edge / 2).is_some_and(|column| column.as_bytes()[edge % 2] == b'#')
    };

    let mut edges = vec![];
    while edges.len() < cycles * 2 {
        let System { cpu, bus } = system;
        cpu.step(|pins| {
            bus.update(pins);
            for (name, signal) in INPUTS {
                if let Some(columns) = find(name) {
                    signal(pins).set(state(columns, edges.len()));
                }
            }
            edges.push(pins.clone());
        });
    }

    let inactive = vec!["__"; cycles];
    for (name, signal) in OUTPUTS {
        let actual: Vec<String> = edges[..cycles * 2]
            .chunks(2)
            .map(|c| c.iter().map(|pins| if signal(pins).get() { '#' } else { '_' }).collect())
            .collect();
        assert_eq!(*find(name).unwrap_or(&inactive), actual, "{name}");
    }
    if let Some(addresses) = find("A") {
        let actual: Vec<_> = edges[..cycles * 2]
            .chunks(2)
            .inspect(|c| assert_eq!(c[0].address, c[1].address))
            .map(|c| format!("{:04X}", c[0].address.get()))
            .collect();
        assert_eq!(*addresses, actual, "A");
    }
}

/// Creates a system with a program at address 0.
fn system<'a>(program: &[u8]) -> System<'a> {
    let mut cpu = System::default();
    cpu.bus.memory[..program.len()].copy_from_slice(program);
    cpu.registers[I] = 0x40;
    cpu.registers[H] = 0x12;
    cpu.registers[L] = 0x34;
    cpu
}

#[test]
fn test_opcode_fetch() {
    check(
        &mut system(&[0x00, 0x00]), // NOP; NOP
        "
               T1   T2   T3   T4   T1   T2   T3   T4
        A      0000 0000 4000 4000 0001 0001 4001 4001
        M1     ##   ##   __   __   ##   ##   __   __
        MREQ   _#   ##   _#   #_   _#   ##   _#   #_
        RD     _#   ##   __   __   _#   ##   __   __
        RFSH   __   __   ##   ##   __   __   ##   ##
        ",
    );
}

/// The WAIT line is only sampled on the falling edges of T2 and of every WAIT state.
#[test]
fn test_opcode_fetch_wait() {
    check(
        &mut system(&[0x00]), // NOP
        "
               T1   T2   Tw   Tw   T3   T4
        WAIT   ##   #_   #_   __   ##   ##
        M1     ##   ##   ##   ##   __   __
        MREQ   _#   ##   ##   ##   _#   #_
        RD     _#   ##   ##   ##   __   __
        RFSH   __   __   __   __   ##   ##
        ",
    );
}

/// The RFSH line is released on the rising edge that follows T4, even if the machine cycle is longer.
/// This is not documented, but it is apparent in the simulation of the netlist.
#[test]
fn test_extended_opcode_fetch() {
    check(
        &mut system(&[0xF9]), // LD SP, HL
        "
               T1   T2   T3   T4   T5   T6
        A      0000 0000 4000 4000 4000 4000
        M1     ##   ##   __   __   __   __
        MREQ   _#   ##   _#   #_   __   __
        RD     _#   ##   __   __   __   __
        RFSH   __   __   ##   ##   __   __
        ",
    );
}

#[test]
fn test_memory_read() {
    check(
        &mut system(&[0x7E, 0x7E]), // LD A, (HL); LD A, (HL)
        "
               T1   T2   T3   T4   T1   T2   T3   T1   T2   T3   T4   T1   T2   Tw   T3
        WAIT   __   __   __   __   __   __   __   __   __   __   __   __   #_   __   __
        A      0000 0000 4000 4000 1234 1234 1234 0001 0001 4001 4001 1234 1234 1234 1234
        M1     ##   ##   __   __   __   __   __   ##   ##   __   __   __   __   __   __
        MREQ   _#   ##   _#   #_   _#   ##   #_   _#   ##   _#   #_   _#   ##   ##   #_
        RD     _#   ##   __   __   _#   ##   #_   _#   ##   __   __   _#   ##   ##   #_
        RFSH   __   __   ##   ##   __   __   __   __   __   ##   ##   __   __   __   __
        ",
    );
}

#[test]
fn test_memory_write() {
    check(
        &mut system(&[0x77, 0x77]), // LD (HL), A; LD (HL), A
        "
               T1   T2   T3   T4   T1   T2   T3   T1   T2   T3   T4   T1   T2   Tw   T3
        WAIT   __   __   __   __   __   __   __   __   __   __   __   __   #_   __   __
        A      0000 0000 4000 4000 1234 1234 1234 0001 0001 4001 4001 1234 1234 1234 1234
        M1     ##   ##   __   __   __   __   __   ##   ##   __   __   __   __   __   __
        MREQ   _#   ##   _#   #_   _#   ##   #_   _#   ##   _#   #_   _#   ##   ##   #_
        RD     _#   ##   __   __   __   __   __   _#   ##   __   __   __   __   __   __
        WR     __   __   __   __   __   _#   #_   __   __   __   __   __   _#   ##   #_
        RFSH   __   __   ##   ##   __   __   __   __   __   ##   ##   __   __   __   __
        ",
    );
}

/// A WAIT state is automatically inserted in I/O cycles, at the end of which the WAIT line is first sampled.
#[test]
fn test_io_read() {
    let mut cpu = system(&[0xDB, 0x56]); // IN A, (0x56)
    cpu.registers[A] = 0x78;
    check(
        &mut cpu,
        "
               T1   T2   T3   T4   T1   T2   T3   T1   T2   Tw*  Tw   T3
        WAIT   __   __   __   __   __   __   __   __   #_   #_   __   __
        A      0000 0000 4000 4000 0001 0001 0001 7856 7856 7856 7856 7856
        M1     ##   ##   __   __   __   __   __   __   __   __   __   __
        MREQ   _#   ##   _#   #_   _#   ##   #_   __   __   __   __   __
        IORQ   __   __   __   __   __   __   __   __   ##   ##   ##   #_
        RD     _#   ##   __   __   _#   ##   #_   __   ##   ##   ##   #_
        RFSH   __   __   ##   ##   __   __   __   __   __   __   __   __
        ",
    );
}

#[test]
fn test_io_write() {
    let mut cpu = system(&[0xD3, 0x56]); // OUT (0x56), A
    cpu.registers[A] = 0x78;
    check(
        &mut cpu,
        "
               T1   T2   T3   T4   T1   T2   T3   T1   T2   Tw*  T3
        A      0000 0000 4000 4000 0001 0001 0001 7856 7856 7856 7856
        M1     ##   ##   __   __   __   __   __   __   __   __   __
        MREQ   _#   ##   _#   #_   _#   ##   #_   __   __   __   __
        IORQ   __   __   __   __   __   __   __   __   ##   ##   #_
        RD     _#   ##   __   __   _#   ##   #_   __   __   __   __
        WR     __   __   __   __   __   __   __   __   ##   ##   #_
        RFSH   __   __   ##   ##   __   __   __   __   __   __   __
        ",
    );
    assert_eq!(0x78, cpu.bus.ports[0x56]);
}

/// The INT line is sampled on the rising edge of the last clock cycle of an instruction. Two WAIT states
/// are automatically inserted in the interrupt acknowledge cycle, then the WAIT line is sampled as usual.
#[test]
fn test_interrupt_acknowledge() {
    let mut cpu = system(&[0x00]); // NOP
    cpu.interrupt_mode = 1;
    cpu.iff1 = true;
    check(
        &mut cpu,
        "
               T1   T2   T3   T4   T1   T2   Tw*  Tw*  Tw   T3   T4   T5
        INT    __   __   _#   __   __   __   __   __   __   __   __   __
        WAIT   __   __   __   __   __   ##   ##   #_   __   __   __   __
        A      0000 0000 4000 4000 0001 0001 0001 0001 0001 4001 4001 4001
        M1     ##   ##   __   __   ##   ##   ##   ##   ##   __   __   __
        MREQ   _#   ##   _#   #_   __   __   __   __   __   _#   #_   __
        IORQ   __   __   __   __   __   __   _#   ##   ##   __   __   __
        RD     _#   ##   __   __   __   __   __   __   __   __   __   __
        RFSH   __   __   ##   ##   __   __   __   __   __   ##   ##   __
        ",
    );
}

/// The bus is released between machine cycles rather than between instructions. The BUSRQ line is sampled on the rising
/// edge of the last clock cycle of the machine cycle, then on every rising edge for as long as the bus is released.
#[test]
fn test_bus_request() {
    let mut cpu = system(&[0x7E]); // LD A, (HL)
    cpu.bus.memory.write_byte(0x1234, 0x56);
    check(
        &mut cpu,
        "
               T1   T2   T3   T4   Tx   Tx   Tx   T1   T2   T3
        BUSRQ  __   __   _#   ##   ##   #_   __   __   ##   __
        M1     ##   ##   __   __   __   __   __   __   __   __
        MREQ   _#   ##   _#   #_   __   __   __   _#   ##   #_
        RD     _#   ##   __   __   __   __   __   _#   ##   #_
        RFSH   __   __   ##   ##   __   __   __   __   __   __
        BUSACK __   __   __   __   ##   ##   #_   __   __   __
        ",
    );
    assert_eq!(0x56, cpu.registers[A]);
}

/// An interrupt that is requested at the same time as the bus is serviced when the bus is available again, even if the
/// request is withdrawn in the meantime. The wording of the manual is ambiguous in this regard, but this is how the
/// simulation of the netlist behaves.
#[test_case("__   __   _#   ##   ##   ##   ##   ##   ##   ##   __   __   __"; "held")]
#[test_case("__   __   _#   #_   __   __   __   __   __   __   __   __   __"; "withdrawn")]
fn test_bus_request_during_interrupt_request(int: &str) {
    let mut cpu = system(&[0x00]); // NOP
    cpu.interrupt_mode = 1;
    cpu.iff1 = true;
    check(
        &mut cpu,
        &format!(
            "
               T1   T2   T3   T4   Tx   Tx   T1   T2   Tw*  Tw*  T3   T4   T5
        BUSRQ  __   __   _#   ##   #_   __   __   __   __   __   __   __   __
        INT    {int}
        M1     ##   ##   __   __   __   __   ##   ##   ##   ##   __   __   __
        MREQ   _#   ##   _#   #_   __   __   __   __   __   __   _#   #_   __
        IORQ   __   __   __   __   __   __   __   __   _#   ##   __   __   __
        RD     _#   ##   __   __   __   __   __   __   __   __   __   __   __
        RFSH   __   __   ##   ##   __   __   __   __   __   __   ##   ##   __
        BUSACK __   __   __   __   ##   #_   __   __   __   __   __   __   __
        "
        ),
    );
}

/// An interrupt that is requested while the bus is released has to wait until the end of the next instruction,
/// in the same simulation.
#[test]
fn test_interrupt_request_during_bus_release() {
    let mut cpu = system(&[0x00, 0x00]); // NOP; NOP
    cpu.interrupt_mode = 1;
    cpu.iff1 = true;
    check(
        &mut cpu,
        "
               T1   T2   T3   T4   Tx   Tx   T1   T2   T3   T4   T1   T2   Tw*  Tw*
        BUSRQ  __   __   _#   ##   #_   __   __   __   __   __   __   __   __   __
        INT    __   __   __   __   ##   ##   ##   ##   ##   ##   ##   ##   ##   ##
        M1     ##   ##   __   __   __   __   ##   ##   __   __   ##   ##   ##   ##
        MREQ   _#   ##   _#   #_   __   __   _#   ##   _#   #_   __   __   __   __
        IORQ   __   __   __   __   __   __   __   __   __   __   __   __   _#   ##
        RD     _#   ##   __   __   __   __   _#   ##   __   __   __   __   __   __
        RFSH   __   __   ##   ##   __   __   __   __   ##   ##   __   __   __   __
        BUSACK __   __   __   __   ##   #_   __   __   __   __   __   __   __   __
        ",
    );
}

/// The HALT line is activated at the end of the instruction, after which the following opcode is repeatedly fetched.
#[test]
fn test_halt() {
    check(
        &mut system(&[0x76]), // HALT
        "
               T1   T2   T3   T4   T1   T2   T3   T4   T1   T2   T3   T4
        A      0000 0000 4000 4000 0001 0001 4001 4001 0001 0001 4002 4002
        M1     ##   ##   __   __   ##   ##   __   __   ##   ##   __   __
        MREQ   _#   ##   _#   #_   _#   ##   _#   #_   _#   ##   _#   #_
        RD     _#   ##   __   __   _#   ##   __   __   _#   ##   __   __
        RFSH   __   __   ##   ##   __   __   ##   ##   __   __   ##   ##
        HALT   __   __   __   _#   ##   ##   ##   ##   ##   ##   ##   ##
        ",
    );
}

/// The RESET line is sampled on every rising edge, and the instruction is aborted on the falling edge of the following
/// clock cycle. The first opcode is fetched two clock cycles after the line is found to be inactive.
#[test]
fn test_reset() {
    check(
        &mut system(&[0x7E]), // LD A, (HL)
        "
               T1   T2   T3   T4   T1   T2   Tx   Tx   Tx   Tx   Tx   T1   T2   T3   T4
        RESET  __   __   __   _#   ##   ##   ##   ##   #_   __   __   __   __   __   __
        M1     ##   ##   __   __   __   __   __   __   __   __   __   ##   ##   __   __
        MREQ   _#   ##   _#   #_   _#   #_   __   __   __   __   __   _#   ##   _#   #_
        RD     _#   ##   __   __   _#   #_   __   __   __   __   __   _#   ##   __   __
        RFSH   __   __   ##   ##   __   __   __   __   __   __   __   __   __   ##   ##
        ",
    );
}

/// An opcode fetch is completed if the RESET line is first found to be active during its second clock cycle.
#[test]
fn test_reset_during_opcode_fetch() {
    check(
        &mut system(&[0x00]), // NOP
        "
               T1   T2   T3   T4   Tx   Tx   T1   T2   T3   T4
        RESET  _#   ##   ##   #_   __   __   __   __   __   __
        A      0000 0000 4000 4000 4000 4000 0000 0000 0000 0000
        M1     ##   ##   __   __   __   __   ##   ##   __   __
        MREQ   _#   ##   _#   #_   __   __   _#   ##   _#   #_
        RD     _#   ##   __   __   __   __   _#   ##   __   __
        RFSH   __   __   ##   ##   __   __   __   __   ##   ##
        ",
    );
}

/// A machine cycle that has yet to begin when the RESET line is sampled does so as a memory read cycle, whatever it was
/// meant to do. Here, it is one that does not use the bus.
#[test]
fn test_reset_before_internal_cycle() {
    check(
        &mut system(&[0x09]), // ADD HL, BC
        "
               T1   T2   T3   T4   T1   Tx   Tx   Tx   T1   T2
        RESET  __   __   _#   ##   ##   #_   __   __   __   __
        M1     ##   ##   __   __   __   __   __   __   ##   ##
        MREQ   _#   ##   _#   #_   _#   #_   __   __   _#   ##
        RD     _#   ##   __   __   _#   #_   __   __   _#   ##
        RFSH   __   __   ##   ##   __   __   __   __   __   __
        ",
    );
}

/// An I/O cycle does not activate IORQ if the RESET line is found to be active during its first clock cycle.
#[test]
fn test_reset_during_io_write() {
    check(
        &mut system(&[0xD3, 0x34]), // OUT (0x34), A
        "
               T1   T2   T3   T4   T1   T2   T3   T1   Tx   Tx   Tx   Tx   T1   T2
        RESET  __   __   __   __   __   __   _#   ##   ##   #_   __   __   __   __
        M1     ##   ##   __   __   __   __   __   __   __   __   __   __   ##   ##
        MREQ   _#   ##   _#   #_   _#   ##   #_   __   __   __   __   __   _#   ##
        IORQ   __   __   __   __   __   __   __   __   __   __   __   __   __   __
        RD     _#   ##   __   __   _#   ##   #_   __   __   __   __   __   _#   ##
        WR     __   __   __   __   __   __   __   __   __   __   __   __   __   __
        RFSH   __   __   ##   ##   __   __   __   __   __   __   __   __   __   __
        ",
    );
}

/// The HALT line is released before the instruction is aborted, but the opcode that follows is still not executed.
#[test]
fn test_reset_while_halted() {
    let mut cpu = system(&[0x76, 0x3C]); // HALT; INC A
    cpu.registers[A] = 0x56;
    check(
        &mut cpu,
        "
               T1   T2   T3   T4   T1   T2   T3   T4   T1   Tx   Tx   Tx   T1
        RESET  __   __   __   __   __   __   _#   ##   ##   #_   __   __   __
        M1     ##   ##   __   __   ##   ##   __   __   ##   __   __   __   ##
        MREQ   _#   ##   _#   #_   _#   ##   _#   #_   _#   #_   __   __   _#
        RD     _#   ##   __   __   _#   ##   __   __   _#   #_   __   __   _#
        RFSH   __   __   ##   ##   __   __   ##   ##   __   __   __   __   __
        HALT   __   __   __   _#   ##   ##   ##   #_   __   __   __   __   __
        ",
    );
    assert_eq!(0x56, cpu.registers[A]);
}

/// Only some of the registers are affected by a reset. A memory write cycle takes place if it has reached T2 when
/// the RESET line is sampled, and is aborted before the WR line is activated otherwise.
#[test_case(8, false; "T1")]
#[test_case(10, true; "T2")]
fn test_reset_state(reset_edge: usize, expected_write: bool) {
    let mut edge = 0;
    let mut cpu = system(&[0x77]); // LD (HL), A
    cpu.registers[A] = 0x56;
    cpu.registers[RegisterPairType::PC] = 0x0000;
    cpu.registers[RegisterPairType::SP] = 0x789A;
    cpu.interrupt_mode = 2;
    cpu.iff1 = true;
    cpu.iff2 = true;
    cpu.bus.device = Box::new(move |pins| {
        edge += 1;
        pins.reset.set((reset_edge..reset_edge + 6).contains(&edge));
    });
    cpu.step();

    assert_eq!(if expected_write { 0x56 } else { 0x00 }, cpu.bus.memory.read_byte(0x1234));
    assert_eq!(0x0000, cpu.registers[RegisterPairType::PC]);
    assert_eq!(0x0000, cpu.registers[RegisterPairType::IR]);
    assert_eq!(0x789A, cpu.registers[RegisterPairType::SP]);
    assert_eq!(0x56, cpu.registers[A]);
    assert_eq!(0, cpu.interrupt_mode);
    assert!(!cpu.iff1 && !cpu.iff2);
}

/// The registers that an instruction would write on the clock edge that aborts it are left unchanged. The expected values
/// come from the same simulation as the timing diagrams.
#[test_case(5, 0x2240; "before L is written")]
#[test_case(6, 0x2240; "when L is written")]
#[test_case(7, 0x2247; "after L is written")]
#[test_case(10, 0x2247; "when H is written")]
#[test_case(11, 0x2447; "after H is written")]
fn test_reset_register_writes(reset_cycle: usize, expected_value: u16) {
    let mut edge = 0;
    let mut cpu = system(&[0x09]); // ADD HL, BC
    cpu.registers[RegisterPairType::HL] = 0x2240;
    cpu.registers[RegisterPairType::BC] = 0x0207;
    cpu.bus.device = Box::new(move |pins| {
        edge += 1;
        let first_edge = (reset_cycle - 1) * 2;
        pins.reset.set((first_edge..first_edge + 6).contains(&edge));
    });
    cpu.step();

    assert_eq!(expected_value, cpu.registers[RegisterPairType::HL]);
}

/// The CPU can be reset while it is in a WAIT state, unlike what would happen if it had to complete the bus cycle.
#[test]
fn test_reset_during_wait() {
    check(
        &mut system(&[0x00]), // NOP
        "
               T1   T2   Tw   Tw   Tx   Tx   Tx   Tx   T1   T2
        WAIT   ##   ##   ##   ##   ##   ##   ##   ##   ##   ##
        RESET  __   __   _#   ##   ##   #_   __   __   __   __
        A      0000 0000 0000 0000 0000 0000 0000 0000 0000 0000
        M1     ##   ##   ##   ##   ##   __   __   __   ##   ##
        MREQ   _#   ##   ##   ##   #_   __   __   __   _#   ##
        RD     _#   ##   ##   ##   #_   __   __   __   _#   ##
        ",
    );
}

/// Bus requests are ignored during a reset, and the bus is released again at the end of the first opcode fetch.
#[test]
fn test_reset_during_bus_request() {
    check(
        &mut system(&[0x00]), // NOP
        "
               T1   T2   T3   T4   Tx   Tx   Tx   Tx   Tx   Tx   T1   T2   T3   T4   Tx
        BUSRQ  ##   ##   ##   ##   ##   ##   ##   ##   ##   ##   ##   ##   ##   ##   ##
        RESET  __   __   __   __   _#   ##   ##   #_   __   __   __   __   __   __   __
        M1     ##   ##   __   __   __   __   __   __   __   __   ##   ##   __   __   __
        MREQ   _#   ##   _#   #_   __   __   __   __   __   __   _#   ##   _#   #_   __
        RD     _#   ##   __   __   __   __   __   __   __   __   _#   ##   __   __   __
        RFSH   __   __   ##   ##   __   __   __   __   __   __   __   __   ##   ##   __
        BUSACK __   __   __   __   ##   ##   #_   __   __   __   __   __   __   __   ##
        ",
    );
}

/// The data bus is sampled on the rising edge of T3 for opcodes, and on its falling edge for operands.
/// Only drive it with the right value on the preceding edge.
#[test]
fn test_data_sampling() {
    let edge = Cell::new(0);
    let mut cpu = System::default();
    cpu.bus.device = Box::new(|pins| {
        edge.set(edge.get() + 1);
        pins.data.set(match edge.get() {
            4 => 0x3E,  // LD A, n: falling edge of T2 in the opcode fetch cycle
            13 => 0x56, // Rising edge of T3 in the memory read cycle
            _ => 0x00,
        });
    });
    cpu.step();
    assert_eq!(14, edge.get());
    assert_eq!(0x56, cpu.registers[A]);
}
