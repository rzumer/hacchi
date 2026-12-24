//! Tests of snapshots in the N80 format.

use super::mk2::MK2;
use super::*;
use hacchi::cpu::register::RegisterPairType::{HL, PC, SP};
use hacchi::pc8001::SnapshotError;

const RET: u8 = 0xC9;

/// Selects interrupt mode 2 and enables interrupts, like N-BASIC once it has started: IM 2; EI; JR $
const START: [u8; 5] = [0xED, 0x5E, 0xFB, 0x18, 0xFE];

/// Returns a snapshot that resumes at the given address, which is on its stack at address E000. There is a HALT
/// instruction at address 9000.
fn snapshot(return_address: u16) -> Vec<u8> {
    let mut snapshot: Vec<_> = (0..0x7F40).map(|index| (index % 251) as u8).collect();
    let mut set = |address: usize, bytes: &[u8]| {
        snapshot[address - 0x8000..][..bytes.len()].copy_from_slice(bytes);
    };
    set(0x9000, &[HALT]);
    set(0xE000, &return_address.to_le_bytes());
    set(0xEA63, &[0x05, 0x12]); // Position of the cursor
    set(0xFF34, &[0x58, 0xEB]); // Position of the interpreter
    set(0xFF3D, &[RET, 0x00, 0xE0]);
    snapshot
}

fn configuration(ram: Ram) -> Configuration {
    Configuration { ram, ..Configuration::default() }
}

/// The program goes on with the contents of the RAM and the registers of the snapshot, whatever its size.
#[test]
fn program() {
    for size in [0x7F40, 0x7F64, 0x8000] {
        let mut snapshot = snapshot(0x9000);
        snapshot.resize(size, 0xA5);
        let characters = &[0; CHARACTER_ROM_SIZE];
        let mut machine = machine_with_configuration(&START, characters, configuration(Ram::Kb32));
        assert_eq!(Ok(()), machine.load_snapshot(&snapshot));
        for (address, byte) in (0x8000..=0xFFFF).zip(&snapshot) {
            assert_eq!(*byte, machine.peek(address), "{address:04X}");
        }

        run_until_halt(&mut machine);
        let registers = &machine.cpu().registers;
        assert_eq!(0x9001, registers[PC]);
        assert_eq!(0xE002, registers[SP]);
        assert_eq!(0xEB58, registers[HL]);
    }
}

/// HL has the position of the cursor if N-BASIC was at its prompt.
#[test]
fn prompt() {
    let mut rom = START.to_vec();
    rom.resize(0x03B2, 0);
    rom.push(HALT);
    let characters = &[0; CHARACTER_ROM_SIZE];
    let mut machine = machine_with_configuration(&rom, characters, configuration(Ram::Kb32));
    assert_eq!(Ok(()), machine.load_snapshot(&snapshot(0x03B2)));
    run_until_halt(&mut machine);
    assert_eq!(0x03B3, machine.cpu().registers[PC]);
    assert_eq!(0x1205, machine.cpu().registers[HL]);
}

/// A snapshot is refused if it has another size, or if the machine lacks RAM or does not start with N-BASIC.
#[test]
fn errors() {
    let snapshot = snapshot(0x9000);
    let load = |program: &[u8], ram, snapshot: &[u8]| {
        machine_with_configuration(program, &[0; CHARACTER_ROM_SIZE], configuration(ram))
            .load_snapshot(snapshot)
    };
    assert_eq!(Err(SnapshotError::Size), load(&START, Ram::Kb32, &snapshot[1..]));
    assert_eq!(Err(SnapshotError::Size), load(&START, Ram::Kb32, &[0; 0x8001]));
    assert_eq!(Err(SnapshotError::Ram), load(&START, Ram::Kb16, &snapshot));
    assert_eq!(Err(SnapshotError::NBasic), load(&[HALT], Ram::Kb32, &snapshot));
    let mut mk2 = machine_with_configuration(&START, &[0; CHARACTER_ROM_SIZE], MK2);
    assert_eq!(Err(SnapshotError::NBasic), mk2.load_snapshot(&snapshot));
}
