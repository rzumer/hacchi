//! Tests that run BASIC. The paths to images of the ROMs of the first PC-8801 must be set in environment variables:
//! N88-BASIC in `N88_BASIC_ROM`, the 4th ROM in `N88_FOURTH_ROM`, and its version of N-BASIC in `PC8801_N_BASIC_ROM`.
//! The firmware of the disk units and the system disks are in others (see [`disk_unit`]).

use super::display::{dots, LEFT, TOP_15_KHZ, TOP_24_KHZ};
use super::images::{disk_unit, read_rom};
use super::programs::key;
use super::*;
use hacchi::calendar::Time;
use hacchi::disk_unit::Model;
use hacchi::pc8801::{Basic, Switches};
use hacchi::printer::{Pc8023, Shape};
use hacchi::tape::{Mode, Recorder, Tape};
use test_case::test_case;

/// Returns a machine with the given configuration that has run BASIC for a while since it was powered on.
fn boot(configuration: Configuration) -> Pc8801 {
    let mut machine = power_on(configuration);
    (0..120).for_each(|_| machine.run_frame());

    machine
}

/// Returns a machine with BASIC and the given configuration, which was just powered on.
fn power_on(configuration: Configuration) -> Pc8801 {
    let roms = Roms {
        n88_basic: &read_rom("N88_BASIC_ROM").try_into().unwrap(),
        fourth_rom: &read_rom("N88_FOURTH_ROM").try_into().unwrap(),
        n_basic: &read_rom("PC8801_N_BASIC_ROM").try_into().unwrap(),
        characters: &[0; CHARACTER_ROM_SIZE],
    };
    Pc8801::new(&roms, configuration)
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
    let mut machine = boot(Configuration { scan_rate, switches, ..Default::default() });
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

/// A box that BASIC draws around the screen covers its first and last lines and columns, in the color mode or with 400
/// lines. At 24 kHz, 200 lines only take every other line of the picture.
#[test_case(ScanRate::Khz15, 0, 200)]
#[test_case(ScanRate::Khz24, 0, 200)]
#[test_case(ScanRate::Khz24, 2, 400)]
#[ignore]
fn graphics(scan_rate: ScanRate, mode: u8, height: usize) {
    let mut machine = boot(Configuration { scan_rate, ..Default::default() });
    let last_line = height - 1;
    // Port 53 hides the text, along with the cursor and the labels of the function keys.
    let commands = format!("width 80,25:screen {mode}:line(0,0)-(639,{last_line}),7,b:out 83,1");
    type_text(&mut machine, &format!("\n{commands}\n"));
    (0..120).for_each(|_| machine.run_frame());

    let (top, line_height) = match scan_rate {
        ScanRate::Khz15 => (TOP_15_KHZ, 1),
        ScanRate::Khz24 => (TOP_24_KHZ, 400 / height),
    };
    let left = LEFT + if mode == 0 { 2 } else { 1 };
    let line = |line| dots(&machine, left, top + line * line_height, 640);
    assert_eq!("7".repeat(640), line(0));
    assert_eq!("7".repeat(640), line(last_line));
    for index in 1..last_line {
        assert_eq!(format!("7{}7", ".".repeat(638)), line(index), "line {index}");
    }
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

/// Presses RETURN to start a cassette command, then runs the machine with a recorder until it switches the motor off,
/// which is how the command ends.
fn run_tape(machine: &mut Pc8801, recorder: Recorder) -> Recorder {
    machine.connect_recorder(recorder);
    let start = machine.elapsed_cycles();
    let mut was_motor_on = false;
    while machine.is_tape_motor_on() || !was_motor_on {
        let time = machine.elapsed_cycles() - start;
        was_motor_on |= machine.is_tape_motor_on();
        machine.keyboard().set_key(1, 7, time < CPU_FREQUENCY / 10);
        machine.step();
        let screen = || read_screen(machine, 0xF3C8);
        assert!(time < 60 * CPU_FREQUENCY, "unexpected screen:\n{}", screen());
    }
    machine.disconnect_recorder().unwrap()
}

/// A program that is saved on a tape can be loaded back on another machine, from the signal alone. N88-BASIC has two
/// names for the recorder, one for each rate.
#[test_case("cas1")]
#[test_case("cas2")]
#[ignore]
fn cassette(device: &str) {
    let mut machine = boot(Configuration::default());
    type_text(&mut machine, &format!("\n10 print 6*7\nsave \"{device}:t\""));
    let mut recorder = Recorder::new(Tape::blank(10));
    recorder.set_mode(Mode::Record);
    let tape = run_tape(&mut machine, recorder).tape();

    let mut machine = boot(Configuration::default());
    type_text(&mut machine, &format!("\nload \"{device}:t\""));
    let mut recorder = Recorder::new(tape);
    recorder.set_mode(Mode::Play);
    run_tape(&mut machine, recorder);
    (0..30).for_each(|_| machine.run_frame());
    type_text(&mut machine, "run\n");
    (0..30).for_each(|_| machine.run_frame());
    let screen = read_screen(&machine, 0xF3C8);
    assert!(screen.lines().any(|line| line.trim() == "42"), "unexpected screen:\n{screen}");
}

/// `LPRINT` sends a line to the printer.
#[test]
#[ignore]
fn printer() {
    let mut machine = boot(Configuration::default());
    machine.connect_printer(Pc8023::new(Default::default()));
    type_text(&mut machine, "\nlprint \"ab\"\n");
    (0..60).for_each(|_| machine.run_frame());
    let marks = machine.printer().unwrap().take_output().marks;
    let shapes: Vec<_> = marks.iter().map(|mark| mark.shape).collect();
    assert_eq!([Shape::Character(b'a'), Shape::Character(b'b')][..], shapes);
}

/// Each BASIC starts DISK BASIC from its system disk, whose image must be given in the `N88_DISK_IMAGE` and
/// `DISK_IMAGE` environment variables. It starts again after a reset, and after the machine alone was powered off and
/// on.
#[test_case(Basic::N88, Model::Pc8031_2W, "N88_DISK_IMAGE"; "N88-BASIC")]
#[test_case(Basic::N88, Model::Pc80S31, "N88_DISK_IMAGE"; "N88-BASIC with a PC-80S31")]
#[test_case(Basic::N, Model::Pc8031_2W, "DISK_IMAGE"; "N-BASIC")]
#[ignore]
fn disk_basic(basic: Basic, model: Model, image: &str) {
    let switches = Switches { basic, ..Switches::default() };
    let configuration = Configuration { switches, ..Configuration::default() };
    let text_address = if basic == Basic::N { 0xF300 } else { 0xF3C8 };
    let is_started = |machine: &Pc8801| {
        // N-BASIC starts with 40 columns, which are those at even positions.
        read_screen(machine, text_address).replace(' ', "").contains("Howmanyfiles")
    };
    let wait = |machine: &mut Pc8801| {
        let end = machine.elapsed_cycles() + 30 * CPU_FREQUENCY;
        while !is_started(machine) {
            let screen = read_screen(machine, text_address);
            assert!(machine.elapsed_cycles() < end, "unexpected screen:\n{screen}");
            machine.run_frame();
        }
    };
    let mut machine = power_on(configuration);
    machine.connect_disk_unit(disk_unit(model, image));
    wait(&mut machine);

    for is_pressed in [true, false] {
        machine.set_reset_button(is_pressed);
    }
    while is_started(&machine) {
        machine.run_frame();
    }
    wait(&mut machine);

    let unit = machine.disconnect_disk_unit().unwrap();
    machine = power_on(configuration);
    machine.connect_disk_unit(unit);
    wait(&mut machine);
}
