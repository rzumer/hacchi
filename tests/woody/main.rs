//! Runs the Z80 test suite of Mark Woodmass (Woody), whose expected results come from an NEC D780C-1, the CPU of the
//! PC-8001: <https://worldofspectrum.org/forums/discussion/20345/memptr-tests-for-emulator-authors>
//!
//! Many of its tests operate on the contents of the ZX Spectrum ROM. See `readme.txt` for the origin of both files.

#[path = "../common/mod.rs"]
mod common;

use common::zx_spectrum::Program;
use common::System;
use dez80::register::{RegisterPairType, SingleRegisterType};
use hacchi::cpu::Z80Variant;

/// The longest that the suite is given to complete, which is about 3 times what it needs.
const MAX_INSTRUCTIONS: u64 = 1_000_000_000;

const TAPE: &[u8] = include_bytes!("z80tests.tap");
const ROM: &[u8] = include_bytes!("48.rom");

/// The ROM routines that the suite calls: print the character in A, clear the screen, and open a channel.
const ROM_ROUTINES: [u16; 3] = [ROM_PRINT_A, 0x0D6B, 0x1601];
const ROM_PRINT_A: u16 = 0x0010;

/// The system variable that holds the last key pressed, which is updated by an interrupt routine of the ROM.
const LAST_KEY: u16 = 0x5C08;
const LD_A_FROM_ADDRESS: u8 = 0x3A;
const KEYBOARD_PORT: usize = 0xFE;
/// The values of the I and IY registers under BASIC. The latter points to the system variables.
const INTERRUPT_VECTOR: u8 = 0x3F;
const SYSTEM_VARIABLES: u16 = 0x5C3A;

/// Runs the suite, pressing each of the given keys in turn when it waits for one, until it returns to BASIC.
/// Returns the text that it printed after each key.
fn run(keys: &[u8]) -> Vec<String> {
    let Program { code, address, start, ramtop } = Program::new(TAPE);

    let mut system = System::default();
    system.cpu.variant = Z80Variant::NEC;
    system.power_on();
    system.bus.memory[..ROM.len()].copy_from_slice(ROM);
    system.bus.rom_size = ROM.len() as u16;
    system.bus.memory[usize::from(address)..][..code.len()].copy_from_slice(code);
    system.registers[RegisterPairType::PC] = start;
    // The program returns to address 0, since the stack is empty.
    system.registers[RegisterPairType::SP] = ramtop - 1;
    system.registers[SingleRegisterType::I] = INTERRUPT_VECTOR;
    system.registers[RegisterPairType::IY] = SYSTEM_VARIABLES;

    let mut keys = keys.iter();
    let mut screens = vec![String::new()];
    for _ in 0..MAX_INSTRUCTIONS {
        let pc = system.registers[RegisterPairType::PC];
        if pc == 0 {
            return screens;
        }

        if ROM_ROUTINES.contains(&pc) {
            if pc == ROM_PRINT_A {
                let character = system.registers[SingleRegisterType::A];
                let text = screens.last_mut().unwrap();
                match character {
                    b'\r' => text.push('\n'),
                    0x20..=0x7E => text.push(character.into()),
                    _ => {}
                }
            }
            // The routines themselves depend on the state of BASIC, so return from them at once.
            let sp = system.registers[RegisterPairType::SP];
            let memory = &system.bus.memory;
            let return_address =
                u16::from_le_bytes([memory[usize::from(sp)], memory[usize::from(sp) + 1]]);
            system.registers[RegisterPairType::SP] = sp.wrapping_add(2);
            system.registers[RegisterPairType::PC] = return_address;
            continue;
        }

        // The program clears the last key, then reads it in a loop until the interrupt routine has set it.
        let [low, high] = LAST_KEY.to_le_bytes();
        let is_reading_key =
            system.bus.memory[usize::from(pc)..][..3] == [LD_A_FROM_ADDRESS, low, high];
        if is_reading_key && system.bus.memory.read_byte(LAST_KEY) == 0 {
            let key = keys.next().expect("the suite waits for more keys than expected");
            system.bus.memory.write_byte(LAST_KEY, *key);
            screens.push(String::new());
        }
        // The keyboard port, without any key pressed. Writes to it change the color of the border instead.
        system.bus.ports[KEYBOARD_PORT] = 0xFF;
        system.step();
    }

    panic!("the suite did not complete: {screens:#?}");
}

/// Asserts that every test of a screen has passed, and returns their number.
#[track_caller]
fn count_passed(screen: &str) -> usize {
    assert!(!screen.contains("failed"), "{screen}");
    screen.matches("passed").count()
}

/// The suite shows a menu, runs the tests selected by keys 1 and 2, then waits for a key before showing the menu again.
#[test]
#[ignore]
fn woody() {
    let screens = run(b"1 2 3");
    let [_menu, flags, _, memptr, _, _] = &screens[..] else {
        panic!("unexpected screens: {screens:#?}")
    };

    assert!(flags.contains("Testing Z80 flags"), "{flags}");
    assert_eq!(47, count_passed(flags));
    assert!(memptr.contains("Testing Z80 MEMPTR"), "{memptr}");
    assert_eq!(58, count_passed(memptr));
}
