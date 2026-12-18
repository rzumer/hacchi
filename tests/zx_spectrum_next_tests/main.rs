//! Runs tests of the ZXSpectrumNextTests project by Peter Helcmanovsky, which were validated on real ZX Spectrum
//! machines with NMOS CPUs: <https://github.com/MrKWatkins/ZXSpectrumNextTests/tree/develop/Tests/ZX48_ZX128>
//!
//! They rely on interrupts, unlike the other suites. Only the parts of the ZX Spectrum that they use are emulated.

#[path = "../common/mod.rs"]
mod common;

use common::zx_spectrum::{Program, FRAME_CYCLES, INT_CYCLES};
use common::System;
use dez80::register::{RegisterPairType, SingleRegisterType};
use hacchi::cpu::Z80Variant;
use std::cell::Cell;
use std::rc::Rc;
use test_case::test_case;

/// The ROM routines that the tests call: clear the screen, print the BC characters at DE, and print the character in A.
const ROM_CLS: u16 = 0x0DAF;
const ROM_PRINT: u16 = 0x203C;
const ROM_PRINT_A: u16 = 0x0010;

const RET: u8 = 0xC9;

/// The longest that a test is given to complete, in frames.
const MAX_FRAMES: usize = 3000;

/// Runs a program until it returns, or until the given condition on the text that it has printed is met.
/// Returns that text, where control codes and their parameters are written between braces, along with the system.
fn run(
    tape: &[u8],
    variant: Z80Variant,
    is_done: impl Fn(&str) -> bool,
) -> (String, System<'static>) {
    let Program { code, address, start, ramtop } = Program::new(tape);
    let mut system = System::default();
    system.cpu.variant = variant;
    system.power_on();
    system.bus.memory[usize::from(address)..][..code.len()].copy_from_slice(code);
    for routine in [ROM_CLS, ROM_PRINT, ROM_PRINT_A] {
        system.bus.memory.write_byte(routine, RET);
    }
    system.registers[RegisterPairType::PC] = start;
    // The program returns to address 0, since memory is otherwise empty.
    system.registers[RegisterPairType::SP] = ramtop - 1;

    let cycles = Rc::new(Cell::new(0));
    system.bus.device = Box::new({
        let cycles = cycles.clone();
        move |pins| {
            if pins.clk.get() {
                cycles.set(cycles.get() + 1);
                pins.int.set(cycles.get() % FRAME_CYCLES < INT_CYCLES);
            }
        }
    });

    let mut text = String::new();
    // The number of parameters that the last control code still expects.
    let mut parameters = 0;
    let mut print = |text: &mut String, character: u8| match character {
        _ if parameters > 0 => {
            parameters -= 1;
            text.push_str(&format!(" {character}{}", if parameters == 0 { "}" } else { "" }));
        }
        b'\r' => text.push('\n'),
        0x10..=0x17 => {
            // INK to OVER take one parameter, AT and TAB take two.
            parameters = if character >= 0x16 { 2 } else { 1 };
            text.push_str(&format!("{{{character}"));
        }
        0x20..=0x7E => text.push(character.into()),
        _ => text.push_str(&format!("{{{character}}}")),
    };

    while cycles.get() < MAX_FRAMES * FRAME_CYCLES && !is_done(&text) {
        // The keyboard without any key pressed, a Kempston joystick at rest, and the floating bus.
        system.bus.ports[0xFE] = 0xFF;
        system.bus.ports[0x1F] = 0x00;
        system.bus.ports[0xFF] = 0xFF;

        match system.registers[RegisterPairType::PC] {
            0x0000 => break,
            ROM_PRINT => {
                let string = usize::from(system.registers[RegisterPairType::DE]);
                let length = usize::from(system.registers[RegisterPairType::BC]);
                for character in system.bus.memory[string..string + length].iter().copied() {
                    print(&mut text, character);
                }
            }
            ROM_PRINT_A => print(&mut text, system.registers[SingleRegisterType::A]),
            _ => {}
        }
        system.step();
    }

    (text, system)
}

/// Z80IntSkip: interrupts are not accepted after EI, DI, and DD and FD prefixes. The INT line is active for long enough
/// to interrupt its own service routine.
///
/// On NMOS models, LD A,I and LD A,R read IFF2 as 0 when an interrupt follows. Zilog CMOS models do not accept
/// an interrupt after these instructions, so the test of the flag cannot conclude on them, as its author expects:
/// <https://github.com/dr-Titus/z80-silicon-rtl/issues/3#issuecomment-6004428787>
#[test_case(Z80Variant::NMOS, "CPU bug", "  57 |   |allows ISR")]
#[test_case(Z80Variant::CMOS, "tst fail", "   0 |   |inhibits ISR")]
#[ignore]
fn zx_spectrum_next_int_skip(variant: Z80Variant, iff2_reading: &str, load_verdict: &str) {
    let is_done = |text: &str| {
        text.contains("LD A,R  |") && text.ends_with('\n') && text.trim_end().ends_with("ISR")
    };
    let (text, _) = run(include_bytes!("int_skip.tap"), variant, is_done);
    let has_line = |line: &str| text.lines().any(|printed| printed.trim_end() == line);

    assert!(is_done(&text), "the test did not complete:\n{text}");
    assert!(!text.contains("ERR"), "{text}");
    assert!(text.contains("ISR entries per /INT signal:  2\n"), "{text}");
    for instruction in ["LD A,I", "LD A,R"] {
        assert!(has_line(&format!("{instruction} IFF2 reading: {iff2_reading}")), "{text}");
        assert!(has_line(&format!("{instruction}  |{load_verdict}")), "{text}");
    }
    for block in ["DD", "FD", "DDFD", "EI", "DI"] {
        assert!(has_line(&format!("{block:<8}|   0 |OK |inhibits ISR")), "{text}");
    }
    let allowed = text.lines().find(|line| line.starts_with("SCF+CCF |")).unwrap();
    assert!(allowed.ends_with("|OK |allows ISR  "), "{text}");
}

/// Z80BlockInstructionFlags: the flags of repeated block instructions when they are interrupted, as found by David Banks:
/// <https://github.com/hoglet67/Z80Decoder/wiki/Undocumented-Flags#interrupted-block-instructions>
#[test]
#[ignore]
fn zx_spectrum_next_block_flags() {
    let (text, system) = run(include_bytes!("z80bltst.tap"), Z80Variant::NMOS, |_| false);
    assert_eq!(0, system.registers[RegisterPairType::PC], "the test did not complete:\n{text}");

    // Each of the 15 cases runs at 4 addresses. The value of F is printed on a green background when it is as expected.
    assert_eq!(15 * 4, text.matches("={19 0}{17 4}").count(), "{text}");
    assert!(!text.contains("!="), "{text}");

    // The second part switches to red ink on the first error.
    let (_, half_carry_log) = text.split_once("HF vs B").unwrap();
    for instruction in ["OTIR", "OTDR", "INIR", "INDR"] {
        assert!(half_carry_log.contains(instruction), "{text}");
    }
    assert!(!half_carry_log.contains("{16 2}"), "{text}");
}

/// Z80CcfScfOutcomeStability: the flags that result from SCF and CCF do not vary over time, unlike on some clones.
/// The test never ends. Each row of attributes takes 50 frames, and holds the value below where results differed.
#[test]
#[ignore]
fn zx_spectrum_next_ccf_scf_stability() {
    const RESULTS: std::ops::Range<usize> = 0x5880..0x5B00;
    const UNSTABLE: u8 = 0x5F;

    let (_, system) = run(include_bytes!("ccffrm.tap"), Z80Variant::NMOS, |_| false);
    let results = &system.bus.memory[RESULTS];
    assert!(results.iter().any(|attribute| *attribute != 0), "the test did not run");
    assert!(!results.contains(&UNSTABLE));
}
