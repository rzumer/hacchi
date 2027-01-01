//! Tests of what the PC-8001mkIISR has in addition to the PC-8001mkII.

mod alu;
mod display;
mod n80sr_basic;
pub mod sound;

use super::graphics::{count_loops, display_without_text};
use super::{count_interrupts, read_codes, MK2};
use crate::n_basic::{power_on, read_screen_at, run_frames, type_text};
use crate::ports::run;
use crate::*;
use hacchi::pc8001::{
    Mk2Card, Mk2SrBasic, Mk2SrConfiguration, RamCard, RamCardJumpers, N80SR_ROM_SIZE,
};
use test_case::test_case;

pub const MK2SR: Mk2SrConfiguration = Mk2SrConfiguration {
    basic: Mk2SrBasic::N80Sr,
    has_memory_wait: false,
    has_standard_speed: false,
    card: None,
};

/// The ports of the machine that these tests use.
const MODE: u8 = 0x31;
const SR_MODE: u8 = 0x33;
const BLUE_PLANE: u8 = 0x5C;
const GREEN_PLANE: u8 = 0x5E;
const MAIN_RAM: u8 = 0x5F;
const ROM: u8 = 0x71;

/// The bits of ports 31 and 33.
const DISPLAY: u8 = 1 << 3;
const N80SR: u8 = 1 << 7;

fn mk2sr(program: &[u8]) -> Pc8001 {
    machine_with_configuration(program, &[0; CHARACTER_ROM_SIZE], MK2SR)
}

/// Returns instructions that turn the ALU on, given the value of port 35.
fn turn_alu_on(alu_mode: u8) -> Vec<u8> {
    [out(alu::MODE, alu_mode), out(SR_MODE, alu::ON)].concat()
}

/// Returns a program that copies the given instructions to C000 and runs them there, as they change what is below 8000.
fn run_from_ram(instructions: &[u8]) -> Vec<u8> {
    let mut program = [0xF3, 0x31, 0x00, 0xE0].to_vec(); // DI; LD SP, 0xE000
    program.extend([0x21, 0x20, 0x00, 0x11, 0x00, 0xC0, 0xD5]); // LD HL, 0x20; LD DE, 0xC000; PUSH DE
    program.extend([0x01, 0x00, 0x01, 0xED, 0xB0, 0xC9]); // LD BC, 0x100; LDIR; RET
    program.resize(0x20, 0);
    program.extend(instructions);
    program
}

/// Bit 7 of port 33 selects the ROM of N80SR-BASIC, where bit 0 of port 71 selects one of two parts at 6000-7FFF. Bit 0
/// of port 31 then has no effect, whereas the RAM takes the place of every ROM.
#[test_case([0x01, 0x00, 0xFF], [0x11, 0x80]; "ROM of the PC-8001mkII")]
#[test_case([0x00, 0x00, 0xFF], [0x11, 0x18]; "expansion ROM")]
#[test_case([0x00, 0x00, 0xFE], [0x11, 0x18]; "expansion ROM whatever port 71 is")]
#[test_case([0x01, N80SR, 0xFF], [0x5A, 0x3C]; "ROM of N80SR-BASIC")]
#[test_case([0x00, N80SR, 0xFF], [0x5A, 0x3C]; "ROM of N80SR-BASIC whatever port 31 is")]
#[test_case([0x01, N80SR, 0xFE], [0x5A, 0xC3]; "graphics routines")]
#[test_case([0x02, N80SR, 0xFE], [0x00, 0x00]; "RAM")]
fn roms(ports: [u8; 3], expected: [u8; 2]) {
    let mut instructions = Vec::new();
    for (port, value) in [MODE, SR_MODE, ROM].into_iter().zip(ports) {
        instructions.extend(out(port, value));
    }
    // LD A, (0x2000); LD (0xD000), A; LD A, (0x6000); HALT
    instructions.extend([0x3A, 0x00, 0x20, 0x32, 0x00, 0xD0, 0x3A, 0x00, 0x60, HALT]);
    let program = run_from_ram(&instructions);
    let mut rom = [0; ROM_SIZE];
    rom[..program.len()].copy_from_slice(&program);
    let roms = [Some(&rom), Some(&[0x11; ROM_SIZE]), None, Some(&[0x80; ROM_SIZE])];
    let mut machine = Pc8001::with_configuration(roms, &[0; CHARACTER_ROM_SIZE], MK2SR);
    machine.set_expansion_proms(&[0x18; ROM_SIZE]);
    let mut n80sr_rom = [0x5A; N80SR_ROM_SIZE];
    n80sr_rom[3 * ROM_SIZE..4 * ROM_SIZE].fill(0x3C);
    n80sr_rom[4 * ROM_SIZE..].fill(0xC3);
    machine.set_n80sr_rom(&n80sr_rom);

    let value = run(&mut machine);
    assert_eq!(expected, [machine.peek(0xD000), value]);
}

/// Ports 33 and 71 give back what was written to them, except for the unused bits of the latter, and port 5C the plane
/// that is selected. A reset clears port 33 and deselects the graphics RAM and the ROM with the graphics routines. The
/// lamp N80SR-BASIC shows bit 7 of port 33.
#[test]
fn registers() {
    // IN A, (port); LD (HL), A; INC HL
    let read = [SR_MODE, ROM, BLUE_PLANE].map(|port| [0xDB, port, 0x77, 0x23]).concat();
    let mut instructions = [0x21, 0x00, 0xD0].to_vec(); // LD HL, 0xD000
    instructions.extend(&read);
    instructions.extend([out(SR_MODE, 0xE5), out(ROM, 0x00), out(GREEN_PLANE, 0x00)].concat());
    instructions.extend(&read);
    instructions.push(HALT);
    let mut machine = mk2sr(&run_from_ram(&instructions));
    for _ in 0..2 {
        assert!(!machine.is_n80sr_lamp_lit());
        run_until_halt(&mut machine);
        let values: [u8; 6] = std::array::from_fn(|i| machine.peek(0xD000 + i as u16));
        assert_eq!([0x00, 0xFF, 0xF8, 0xE5, 0xFE, 0xFC], values);
        assert!(machine.is_n80sr_lamp_lit());
        machine.set_reset_button(true);
        machine.set_reset_button(false);
        machine.step();
    }
}

/// Ports 5C to 5E each select a plane at 8000-BFFF, whatever the value that is written, and port 5F the main RAM.
#[test]
fn graphics_ram() {
    let ports = [MAIN_RAM, BLUE_PLANE, 0x5D, GREEN_PLANE];
    let mut program = [0x21, 0xFF, 0xBF, 0x0E, 0x01].to_vec(); // LD HL, 0xBFFF; LD C, 1
    for port in ports {
        program.extend([0xD3, port, 0x71, 0x0C]); // OUT (port), A; LD (HL), C; INC C
    }
    program.extend([0x11, 0x00, 0xC0]); // LD DE, 0xC000
    for port in ports {
        program.extend([0xD3, port, 0x7E, 0x12, 0x13]); // OUT (port), A; LD A, (HL); LD (DE), A; INC DE
    }
    program.push(HALT);
    let mut machine = mk2sr(&program);
    run_until_halt(&mut machine);
    let values: [u8; 4] = std::array::from_fn(|i| machine.peek(0xC000 + i as u16));
    assert_eq!([1, 2, 3, 4], values);
}

/// DIP switch 1 clears bit 1 of port 30 for N80SR-BASIC, and switch 2 clears bit 0 for N-BASIC.
#[test_case(Mk2SrBasic::N80Sr, 0xFD)]
#[test_case(Mk2SrBasic::N80, 0xFF)]
#[test_case(Mk2SrBasic::N, 0xFE)]
fn switches(basic: Mk2SrBasic, expected: u8) {
    let configuration = Mk2SrConfiguration { basic, ..MK2SR };
    let mut machine =
        machine_with_configuration(&[0xDB, 0x30, HALT], &[0; CHARACTER_ROM_SIZE], configuration);
    assert_eq!(expected, run(&mut machine));
}

/// Ports 30, 40, 50 and 51 are not repeated at the addresses that follow them, and neither are those of the YM2203.
#[test]
fn unrepeated_ports() {
    for port in [0x31, 0x32, 0x34, 0x3E, 0x41, 0x46, 0x47, 0x4F, 0x52, 0x57] {
        assert_eq!(0xFF, run(&mut mk2sr(&[0xDB, port, HALT])), "port {port:02X}");
    }
    // Bit 3 of port 30 starts the motor of the tape.
    for (port, expected) in [(0x30, true), (0x32, false), (0x34, false), (0x3E, false)] {
        let mut machine = mk2sr(&[&out(port, 0x08)[..], &[HALT]].concat());
        run_until_halt(&mut machine);
        assert_eq!(expected, machine.is_tape_motor_on(), "port {port:02X}");
    }
}

/// The interrupts are those of the PC-8001mkII.
#[test]
fn interrupts() {
    assert_eq!(1, count_interrupts(MK2SR, 0x00, 0b100, 0x00));
    assert_eq!(6, count_interrupts(MK2SR, 0x02, 0b010, 0xFF));
    assert_eq!(60, count_interrupts(MK2SR, 0x04, 0b001, 0xFF));
}

/// There are no WAIT states, unless the memory wait adds one to each access to 0000-7FFF. Each instruction is given
/// with its duration without WAIT states and with its number of WAIT states in this case.
#[test_case(&[0x3E, 0x00], 7, 2; "LD A, n")]
#[test_case(&[0x3A, 0x00, 0x00], 13, 4; "LD A, (nn) from ROM")]
#[test_case(&[0x3A, 0x00, 0xC0], 13, 3; "LD A, (nn) from RAM")]
#[test_case(&[0x32, 0x00, 0x00], 13, 4; "LD (nn), A to 0000")]
#[test_case(&[0x32, 0x00, 0xC0], 13, 3; "LD (nn), A to C000")]
#[test_case(&[0xDB, 0x00], 11, 2; "IN A, (n)")]
fn wait_states(instruction: &[u8], duration: u64, wait_states: u64) {
    for (has_memory_wait, wait_states) in [(false, 0), (true, wait_states)] {
        let configuration = Mk2SrConfiguration { has_memory_wait, ..MK2SR };
        let mut machine =
            machine_with_configuration(instruction, &[0; CHARACTER_ROM_SIZE], configuration);
        let start = machine.elapsed_cycles();
        machine.step();
        assert_eq!(duration + wait_states, machine.elapsed_cycles() - start);
    }
}

/// Every access to the graphics RAM has two WAIT states while graphics are displayed, except during the vertical
/// retrace. The ALU has them with the speed of the PC-8001mkII as well.
#[test_case(false, DISPLAY, &out(GREEN_PLANE, 0), 2; "graphics RAM")]
#[test_case(false, DISPLAY, &out(MAIN_RAM, 0), 0; "main RAM")]
#[test_case(false, 0, &out(GREEN_PLANE, 0), 0; "hidden graphics")]
#[test_case(false, DISPLAY, &turn_alu_on(alu::GRAPHICS_RAM), 2; "ALU")]
#[test_case(true, DISPLAY, &turn_alu_on(alu::GRAPHICS_RAM), 2; "ALU with standard speed")]
#[test_case(false, DISPLAY, &turn_alu_on(0), 0; "main RAM with the ALU on")]
fn graphics_wait_states(has_standard_speed: bool, mode: u8, setup: &[u8], wait_states: u64) {
    let mut program = display_without_text(mode);
    program.extend(setup);
    program.extend([0x21, 0x00, 0x80]); // LD HL, 0x8000
    let start = program.len() as u64;
    program.extend([0x7E, 0x77, 0x34]); // LD A, (HL); LD (HL), A; INC (HL)
    program.extend([0xC3, start as u8, 0x00]); // JP start
    let configuration = Mk2SrConfiguration { has_standard_speed, ..MK2SR };
    let mut machine = machine_with_configuration(&program, &[0; CHARACTER_ROM_SIZE], configuration);
    run_frames(&mut machine, 2);
    for is_vertical_retrace in [false, true] {
        while machine.is_vertical_retrace() != is_vertical_retrace {
            machine.step();
        }
        let wait_states = if is_vertical_retrace { 0 } else { wait_states };
        let mut durations = Vec::new();
        for _ in 0..8 {
            let start = machine.elapsed_cycles();
            machine.step();
            durations.push(machine.elapsed_cycles() - start);
        }
        while durations[0] != 10 {
            durations.rotate_left(1);
        }
        let expected = [10, 7 + wait_states, 7 + wait_states, 11 + 2 * wait_states];
        assert_eq!(expected, durations[..4], "vertical retrace: {is_vertical_retrace}");
    }
}

/// The CPU only stops while graphics are displayed with the speed of the PC-8001mkII, and never in N80SR mode or while
/// the ALU is on.
#[test]
fn cpu_stop() {
    let count_loops = |has_standard_speed, sr_mode| {
        let configuration = Mk2SrConfiguration { has_standard_speed, ..MK2SR };
        let setup = [out(alu::MODE, alu::GRAPHICS_RAM), out(SR_MODE, sr_mode)].concat();
        let graphics = count_loops(configuration, &setup, DISPLAY, GREEN_PLANE);
        graphics as f64 / count_loops(configuration, &setup, 0, GREEN_PLANE) as f64
    };
    assert_eq!(1.0, count_loops(false, 0));
    assert_eq!(1.0, count_loops(true, N80SR));
    assert_eq!(1.0, count_loops(true, alu::ON));
    let ratio = count_loops(true, 0);
    let expected = 1.0 - (200.0 * 89.0) / (256.0 * 112.0);
    assert!((ratio - expected).abs() < 0.02, "{ratio}");
}

/// A RAM card in the slot takes the place of the ROM of N80SR-BASIC.
#[test]
fn ram_card() {
    let mut instructions = [out(SR_MODE, N80SR), out(0xE2, 0x22)].concat();
    instructions.extend([0x3E, 0x5A, 0x32, 0x00, 0x10]); // LD A, 0x5A; LD (0x1000), A
    instructions.extend([0xAF, 0x3A, 0x00, 0x10, HALT]); // XOR A; LD A, (0x1000)
    let card = Some(Mk2Card::Ram(RamCard::Pc8012_02(RamCardJumpers::bank(1))));
    let configuration = Mk2SrConfiguration { card, ..MK2SR };
    let program = run_from_ram(&instructions);
    let mut machine = machine_with_configuration(&program, &[0; CHARACTER_ROM_SIZE], configuration);
    assert_eq!(0x5A, run(&mut machine));
}

/// Returns the rows of the keyboard where keys appear as pressed, with the values of their ports.
fn read_rows(
    model: impl Into<Model>,
    keys: &[(usize, usize)],
    connect: impl FnOnce(&mut Pc8001),
) -> Vec<(u16, u8)> {
    #[rustfmt::skip]
    let program = [
        0x21, 0x00, 0xC0, // LD HL, 0xC000
        0x01, 0x00, 0x10, // LD BC, 0x1000
        0xED, 0x78,       // IN A, (C)
        0x77, 0x23, 0x0C, // LD (HL), A; INC HL; INC C
        0x10, 0xF9,       // DJNZ -7
        HALT,
    ];
    let mut machine = machine_with_configuration(&program, &[0; CHARACTER_ROM_SIZE], model);
    connect(&mut machine);
    machine.keyboard().set_keys(keys);
    run_until_halt(&mut machine);
    let rows = (0..16).map(|row| (row, machine.peek(0xC000 + row)));
    rows.filter(|(_, value)| *value != 0xFF).collect()
}

fn read_keyboards(
    model: impl Into<Model>,
    keys: &[(usize, usize)],
    external: &[(usize, usize)],
) -> Vec<(u16, u8)> {
    read_rows(model, keys, |machine| machine.set_external_keys(external))
}

#[test]
fn external_keyboard() {
    // Both keyboards have the same first ten rows. TAB is a separate contact on the external keyboard.
    let external: Vec<_> = (0..11)
        .flat_map(|row| (0..8).map(move |bit| (row, bit)))
        .chain([(11, 0), (11, 1)])
        .collect();
    assert_eq!(vec![(10, 0xFE)], read_keyboards(MK2SR, &[], &[Keyboard::TAB]));
    assert_eq!(vec![(11, 0xFC)], read_keyboards(MK2SR, &[], &external[88..]));
    // Holding TAB joins the ROLL UP column to all the other contacts of row 0A.
    assert_eq!(vec![(10, 0x00), (11, 0x00)], read_keyboards(MK2SR, &[], &external[80..]));
    for model in [Model::from(Configuration::default()), Model::from(MK2)] {
        assert!(read_keyboards(model, &[], &external).is_empty());
    }

    // F and A are on different keyboards, so they cannot connect columns 6 and 1 just by sharing a row number.
    assert_eq!(vec![(0, 0xBF), (2, 0xBD)], read_keyboards(MK2SR, &[(0, 6), (2, 1)], &[(2, 6)]));
    // With both keys on one keyboard, a key on the other can pull down a column through them.
    assert_eq!(
        vec![(0, 0xB5), (2, 0xB5), (3, 0xB5)],
        read_keyboards(MK2SR, &[(0, 6), (3, 1), (3, 3)], &[(2, 6), (2, 1)])
    );
}

#[cfg(feature = "state")]
#[test]
fn external_keyboard_state() {
    // IN A, (0A); LD (C000), A; HALT
    let program = [0xDB, 0x0A, 0x32, 0x00, 0xC0, HALT];
    let mut machine = machine_with_configuration(&program, &[0; CHARACTER_ROM_SIZE], MK2SR);
    machine.set_joystick(&[(10, 3)]);
    machine.set_external_keys(&[(10, 1)]);
    machine.keyboard().set_keys(&[(2, 1), (2, 6)]);
    let state = machine.save_state();
    machine.disconnect_port();
    machine.keyboard().set_keys(&[]);
    machine.load_state(&state).unwrap();
    run_until_halt(&mut machine);
    assert_eq!(0xBD, machine.peek(0xC000));
}

/// A key with a diode conducts from a selected row to a column, but a low column cannot select that row.
#[test]
fn external_diodes() {
    for (row, column) in (0..11).map(|row| (row, 7)).chain([(8, 4), (8, 5), (8, 6), (10, 5)]) {
        let keys = [(row, column), (row, 0)];
        // A built-in key on a different row pulls down one of the two columns.
        let other = (row + 1) % 8;
        let scan = |bit| {
            read_keyboards(MK2SR, &[(other, bit)], &keys)
                .into_iter()
                .find(|&(address, _)| address == other as u16)
                .unwrap()
                .1
        };
        assert_eq!(scan(column), !(1 << column));
        assert_eq!(scan(0), !(1 | (1 << column)));
    }
}

/// N80SR-BASIC scans ports 0A down to 00 (ROM 08A5). The other versions miss the extra row.
#[test_case(Mk2SrBasic::N80Sr, b"a\t-/"; "N80SR-BASIC")]
#[test_case(Mk2SrBasic::N80, b"a"; "N80-BASIC")]
#[test_case(Mk2SrBasic::N, b"a"; "N-BASIC")]
#[ignore]
fn external_in_basic(basic: Mk2SrBasic, expected: &[u8]) {
    let contacts = [(2, 1), Keyboard::TAB, (10, 5), (10, 6)];
    let configuration = Mk2SrConfiguration { basic, ..MK2SR };
    assert_eq!(expected, read_codes(configuration, &contacts, Pc8001::set_external_keys));
}

/// The contacts of a joystick on the PORT connector pull down the columns of the keyboard. While A and F are held, that
/// of 6 also makes 1 appear, since F is in the same column as 6, and A in that of 1. Unlike the keys 2, 6 and SPACE,
/// their contacts do not make F2 appear. The other machines do not have this connector.
#[test_case(&[(1, 0), (0, 6)], &[], &[(0, 0xBF), (1, 0xFE)]; "up and right")]
#[test_case(&[(0, 6)], &[(2, 1), (2, 6)], &[(0, 0xBD), (2, 0xBD)]; "right with A and F")]
#[test_case(&[(0, 2), (0, 6), (9, 6)], &[], &[(0, 0xBB), (9, 0xBF)]; "2, 6 and SPACE")]
#[test_case(&[], &[(0, 2), (0, 6), (9, 6)], &[(0, 0xBB), (9, 0xBB)]; "keys 2, 6 and SPACE")]
#[test_case(&[Keyboard::TAB], &[], &[(10, 0xFE)]; "TAB key of the PC-8801mkII")]
fn joystick(contacts: &[(usize, usize)], keys: &[(usize, usize)], expected: &[(u16, u8)]) {
    let connect = |machine: &mut Pc8001| machine.set_joystick(contacts);
    assert_eq!(expected, read_rows(MK2SR, keys, connect));
    for model in [Configuration::default().into(), Model::from(MK2)] {
        assert_eq!(read_rows(model, keys, |_| {}), read_rows(model, keys, connect));
    }
}

/// A joystick presses keys in all versions of BASIC (I/O, September 1986, p. 165). Only N80SR-BASIC reads the TAB key
/// of the PC-8801mkII.
#[test_case(Mk2SrBasic::N80Sr, b"8246xz \r\t"; "N80SR-BASIC")]
#[test_case(Mk2SrBasic::N80, b"8246xz \r"; "N80-BASIC")]
#[test_case(Mk2SrBasic::N, b"8246xz \r"; "N-BASIC")]
#[ignore]
fn joystick_in_basic(basic: Mk2SrBasic, expected: &[u8]) {
    let directions = [(1, 0), (0, 2), (0, 4), (0, 6)];
    let buttons = [(5, 0), (5, 2), (9, 6), Keyboard::RETURN, Keyboard::TAB];
    let contacts = [&directions[..], &buttons].concat();
    let configuration = Mk2SrConfiguration { basic, ..MK2SR };
    assert_eq!(expected, read_codes(configuration, &contacts, Pc8001::set_joystick));
}

/// The DIP switches select the version of BASIC that the machine starts with. Holding SHIFT gives N80-BASIC or N-BASIC
/// instead of N80SR-BASIC, and holding CTRL inverts the choice between these two. The lamp N80SR-BASIC is only lit with
/// the BASIC of this name.
#[test_case(Mk2SrBasic::N80Sr, None, "NEC N80SR-BASIC Ver 1.0"; "N80SR-BASIC")]
#[test_case(Mk2SrBasic::N80, None, "NEC N-80 BASIC Ver 1.2"; "N80-BASIC")]
#[test_case(Mk2SrBasic::N, None, "NEC PC-8001 BASIC Ver 1.6"; "N-BASIC")]
#[test_case(Mk2SrBasic::N80Sr, Some(Keyboard::SHIFT), "NEC N-80 BASIC Ver 1.2"; "N80-BASIC with SHIFT")]
#[test_case(Mk2SrBasic::N80, Some(Keyboard::CTRL), "NEC PC-8001 BASIC Ver 1.6"; "N-BASIC with CTRL")]
#[test_case(Mk2SrBasic::N, Some(Keyboard::CTRL), "NEC N-80 BASIC Ver 1.2"; "N80-BASIC with CTRL")]
#[ignore]
fn basic(basic: Mk2SrBasic, key: Option<(usize, usize)>, title: &str) {
    let mut machine = power_on(&[0; CHARACTER_ROM_SIZE], Mk2SrConfiguration { basic, ..MK2SR });
    for is_pressed in [true, false] {
        if let Some((row, column)) = key {
            machine.keyboard().set_key(row, column, is_pressed);
        }
        run_frames(&mut machine, 60);
    }
    type_text(&mut machine, "?6*7\n");
    let is_n80sr = title.contains("N80SR");
    assert_eq!(is_n80sr, machine.is_n80sr_lamp_lit());
    // N80SR-BASIC has its text at another address than the others.
    let address = if is_n80sr { 0xF3C8 } else { 0xF300 };
    let screen = read_screen_at(&machine, address);
    assert!(screen.contains(title), "unexpected screen:\n{screen}");
    assert!(screen.lines().any(|line| line.trim() == "42"), "unexpected screen:\n{screen}");
}
