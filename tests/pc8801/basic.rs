//! Tests that run BASIC. The paths to images of the ROMs of the first PC-8801 must be set in environment variables:
//! N88-BASIC in `N88_BASIC_ROM`, the 4th ROM in `N88_FOURTH_ROM`, and its version of N-BASIC in `PC8801_N_BASIC_ROM`.

use super::programs::key;
use super::*;
use hacchi::calendar::Time;
use hacchi::pc8801::{Basic, Switches};
use std::{env, fs};
use test_case::test_case;

/// Returns the contents of the file whose path is in an environment variable.
fn read_rom<const SIZE: usize>(variable: &str) -> [u8; SIZE] {
    let path = env::var(variable)
        .unwrap_or_else(|_| panic!("{variable} must be set to the path of a ROM image"));
    fs::read(path).unwrap().try_into().expect("unexpected size")
}

/// Returns a machine with the given configuration that has run BASIC for a while since it was powered on.
fn boot(configuration: Configuration) -> Pc8801 {
    let roms = Roms {
        n88_basic: &read_rom("N88_BASIC_ROM"),
        fourth_rom: &read_rom("N88_FOURTH_ROM"),
        n_basic: &read_rom("PC8801_N_BASIC_ROM"),
        characters: &[0; CHARACTER_ROM_SIZE],
    };
    let mut machine = Pc8801::new(&roms, configuration);
    (0..120).for_each(|_| machine.run_frame());

    machine
}

/// Returns the contents of the screen with 80 columns, given the address of the text.
fn read_screen(machine: &Pc8801, address: u16) -> String {
    let row = |row: u16| -> String {
        (0..80)
            .map(|column| machine.peek(address + row * 120 + column))
            .map(|code| if let 0x20..=0x7E = code { code.into() } else { ' ' })
            .collect()
    };
    (0..25).map(|index| row(index).trim_end().to_string()).collect::<Vec<_>>().join("\n")
}

/// Types text on the keyboard. Keys have to be pressed for longer than BASIC takes to display the labels of the
/// function keys again, which it does when SHIFT is pressed or released.
fn type_text(machine: &mut Pc8801, text: &str) {
    for character in text.chars() {
        let ((row, column), is_shifted) = key(character);
        for (is_pressed, frames) in [(true, 7), (false, 4)] {
            machine.keyboard().set_key(8, 6, is_pressed && is_shifted);
            machine.keyboard().set_key(row, column, is_pressed);
            (0..frames).for_each(|_| machine.run_frame());
        }
    }
}

/// The machine starts with N88-BASIC, which first asks for the number of files, or with N-BASIC. Both of them find out
/// about the scan rate by themselves.
#[test_case(Basic::N88, ScanRate::Khz15)]
#[test_case(Basic::N88, ScanRate::Khz24)]
#[test_case(Basic::N, ScanRate::Khz15)]
#[test_case(Basic::N, ScanRate::Khz24)]
#[ignore]
fn start(basic: Basic, scan_rate: ScanRate) {
    let (title, text_address) = match basic {
        Basic::N88 => ("NEC N-88 BASIC Version 1.0", 0xF3C8),
        Basic::N => ("NEC PC-8001 BASIC Ver 1.2", 0xF300),
    };
    let switches = Switches { basic, ..Switches::default() };
    let mut machine = boot(Configuration { scan_rate, switches });
    type_text(&mut machine, "\n");
    // N-BASIC starts with 40 columns, which are those at even positions.
    let screen = read_screen(&machine, text_address);
    let has_title = screen.replace(' ', "").contains(&title.replace(' ', ""));
    assert!(has_title, "unexpected screen:\n{screen}");

    let time = Time { second: 0, minute: 0x34, hour: 0x12, date: 0x24, day_of_week: 4, month: 12 };
    machine.calendar().set_time(time);
    type_text(&mut machine, "width 80,20\n?6*7\n?time$\n");
    let screen = read_screen(&machine, text_address);
    assert!(screen.lines().any(|line| line.trim() == "42"), "unexpected screen:\n{screen}");
    assert!(screen.contains("12:34:0"), "unexpected screen:\n{screen}");
}

/// Four benchmarks take the given numbers of seconds on a real PC-8801 (笠作貴弥, HERO-09の製作, I/O, October 1982,
/// p. 252, table 1). The article does not say that it was at 24 kHz, but the first and the third one take longer at
/// 15 kHz.
#[test_case("30 for i=1 to 10000\n40 next\n", 18; "loop")]
#[test_case("30 for i%=1 to 10000\n40 next\n", 11; "integer loop")]
#[test_case("30 for i=0 to 500\n40 x=cos(i):y=sin(i)\n50 next\n", 23; "functions")]
#[test_case("30 i=0\n40 x=i*i:i=i+1\n50 if i<1000 then 40\n", 11; "multiplication")]
#[ignore]
fn benchmarks(program: &str, seconds: usize) {
    let mut machine = boot(Configuration { scan_rate: ScanRate::Khz24, ..Default::default() });
    type_text(&mut machine, &format!("\n20 time$=\"00:00:00\"\n{program}60 ?time$\nrun\n"));
    (0..56 * (seconds + 2)).for_each(|_| machine.run_frame());

    let screen = read_screen(&machine, 0xF3C8);
    let expected = format!("00:00:{seconds:02}");
    assert!(screen.lines().any(|line| line == expected), "unexpected screen:\n{screen}");
}
