//! Tests of the disk unit.

use super::ports::store;
use super::*;
use hacchi::disk_unit::{Model, Pc8031, ROM_SIZE as DISK_UNIT_ROM_SIZE};

/// A disk unit clears bit 3 of port 40. Its 8255 exchanges bytes with the one at ports FC to FF: port B of each one goes
/// to port A of the other, and the upper half of port C of each one to the lower half of the other.
#[test]
fn disk_unit() {
    #[rustfmt::skip]
    let firmware = [
        &out(0xFF, 0x91)[..],   // Ports A and C0-C3 as inputs
        &[
            0xDB, 0xFC,         // IN A, (0xFC)
            0x2F,               // CPL
            0xD3, 0xFD,         // OUT (0xFD), A
            0xDB, 0xFE,         // IN A, (0xFE)
            0x07, 0x07, 0x07, 0x07, // RLCA x4
            0xD3, 0xFE,         // OUT (0xFE), A
            0x18, 0xF1,         // JR -15
        ],
    ]
    .concat();
    let mut rom = [0; DISK_UNIT_ROM_SIZE];
    rom[..firmware.len()].copy_from_slice(&firmware);

    #[rustfmt::skip]
    let program = [
        &store(0x40, 0xC000)[..],
        &out(0xFF, 0x91),
        &out(0xFD, 0x5A),
        &out(0xFE, 0x90),
        &[
            0x10, 0xFE,         // DJNZ -2
            0x10, 0xFE,         // DJNZ -2
        ],
        &store(0xFC, 0xC001),
        &store(0xFE, 0xC002),
        &[HALT],
    ]
    .concat();
    let mut machine = machine(&program);
    machine.connect_disk_unit(Pc8031::new(&rom, Model::default(), false));
    run(&mut machine);
    assert_eq!(0, machine.peek(0xC000) & 0x08);
    assert_eq!([0xA5, 0x99], [machine.peek(0xC001), machine.peek(0xC002)]);

    assert!(machine.disconnect_disk_unit().is_some());
    assert!(machine.disk_unit().is_none());
    machine.step();
}
