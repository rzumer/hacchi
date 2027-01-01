//! Tests that run N-BASIC. The path to an image of its ROM must be set in the `N_BASIC_ROM` environment variable, and
//! that of the ROM of a PC-8001mkII, which also holds N80-BASIC, in `N80_BASIC_ROM`. A PC-8001mkIISR has another
//! version of the latter, in `SR_N80_BASIC_ROM`, and the ROM of N80SR-BASIC, in `N80SR_BASIC_ROM`.
//!
//! Durations are compared with those of a real PC-8001 according to PC-Techknow 8000 (System Soft, 1982).

use super::expansion::pc8011;
use super::*;
use hacchi::calendar::Time;
use hacchi::cpu::register::RegisterPairType;
use hacchi::disk::{d88, imd};
use hacchi::disk_unit::{Model, Pc8031};
use hacchi::monitor::Monitor;
use hacchi::pc8001;
use hacchi::pc8001::{
    Basic, Mk2Configuration, Pc8011ResetMode, RamCard, RamCardJumpers, SerialRate, CPU_FREQUENCY,
    PC8012_SLOTS, SERIAL_CHANNELS,
};
use hacchi::tape::{InputCircuit, Mode, Recorder, Tape, NORMAL_LOAD_LEVEL};
use std::{env, fs};
use test_case::test_case;

/// The address of the text displayed by N-BASIC, with 80 characters and 40 bytes of attributes per row.
const TEXT_ADDRESS: u16 = 0xF300;
const ROWS: u16 = 25;

/// Returns a machine that displays the prompt of N-BASIC.
pub fn boot() -> Pc8001 {
    boot_with_characters(&[0; CHARACTER_ROM_SIZE])
}

/// Returns a machine that displays the prompt of N-BASIC, with the given contents in its character generator.
fn boot_with_characters(characters: &[u8; CHARACTER_ROM_SIZE]) -> Pc8001 {
    boot_with_configuration(characters, Configuration::default())
}

/// Returns a machine with the given configuration that displays the prompt of BASIC.
pub fn boot_with_configuration(
    characters: &[u8; CHARACTER_ROM_SIZE],
    configuration: impl Into<pc8001::Model>,
) -> Pc8001 {
    let mut machine = power_on(characters, configuration);
    run_frames(&mut machine, 120);

    machine
}

/// Returns a machine with BASIC and the given configuration, which was just powered on.
pub fn power_on(
    characters: &[u8; CHARACTER_ROM_SIZE],
    configuration: impl Into<pc8001::Model>,
) -> Pc8001 {
    let model = configuration.into();
    let read_rom = |variable| {
        let path = env::var(variable)
            .unwrap_or_else(|_| panic!("{variable} must be set to the path of a ROM image"));
        fs::read(path).unwrap()
    };
    let image = read_rom(match model {
        pc8001::Model::Pc8001(_) => "N_BASIC_ROM",
        pc8001::Model::Pc8001Mk2(_) => "N80_BASIC_ROM",
        pc8001::Model::Pc8001Mk2Sr(_) => "SR_N80_BASIC_ROM",
    });
    let mut roms = [None; ROM_SOCKETS];
    for (socket, rom) in roms.iter_mut().zip(image.chunks(ROM_SIZE)) {
        *socket = Some(rom.try_into().unwrap());
    }
    let mut machine = Pc8001::with_configuration(roms, characters, model);
    if let pc8001::Model::Pc8001Mk2Sr(_) = model {
        machine.set_n80sr_rom(&read_rom("N80SR_BASIC_ROM").try_into().unwrap());
        // N80SR-BASIC only starts once the calendar clock gives a month other than 0 (1385).
        machine.calendar().set_time(Time { month: 12, ..Time::default() });
    }
    machine
}

pub fn run_frames(machine: &mut Pc8001, frames: usize) {
    for _ in 0..frames {
        machine.run_frame();
    }
}

/// Returns the contents of the screen, where characters that are not in ASCII are replaced with dots.
/// N-BASIC starts in the mode with 40 columns, which only displays every other character.
pub fn read_screen(machine: &Pc8001) -> String {
    read_screen_at(machine, TEXT_ADDRESS)
}

/// Returns the contents of the screen like [`read_screen`], given the address of the text.
pub fn read_screen_at(machine: &Pc8001, address: u16) -> String {
    let row = |row: u16| -> String {
        (0..80)
            .step_by(2)
            .map(|column| machine.peek(address + row * 120 + column))
            .map(|code| match code {
                0x00 => ' ',
                0x20..=0x7E => code.into(),
                _ => '.',
            })
            .collect()
    };
    (0..ROWS).map(|index| row(index).trim_end().to_string()).collect::<Vec<_>>().join("\n")
}

/// Returns the position of a character in the keyboard matrix, and whether it requires the SHIFT key.
/// Letters are in lower case without it, which N-BASIC does not distinguish.
fn key(character: char) -> ((usize, usize), bool) {
    let offset_from = |first: char| character as usize - first as usize;
    match character {
        '@' => ((2, 0), false),
        'a'..='z' => {
            let position = offset_from('a') + 1;
            ((2 + position / 8, position % 8), false)
        }
        'A'..='Z' => (key(character.to_ascii_lowercase()).0, true),
        '0'..='7' => ((6, offset_from('0')), false),
        '8'..='9' => ((7, offset_from('8')), false),
        '-' => ((5, 7), false),
        '"' => ((6, 2), true),
        '#' => ((6, 3), true),
        '$' => ((6, 4), true),
        '%' => ((6, 5), true),
        '&' => ((6, 6), true),
        '(' => ((7, 0), true),
        ')' => ((7, 1), true),
        ':' => ((7, 2), false),
        '*' => ((7, 2), true),
        '+' => ((7, 3), true),
        ';' => ((7, 3), false),
        ',' => ((7, 4), false),
        '<' => ((7, 4), true),
        '?' => ((7, 6), true),
        '=' => ((5, 7), true),
        ' ' => ((9, 6), false),
        '\n' => (Keyboard::RETURN, false),
        _ => panic!("unsupported character {character:?}"),
    }
}

/// Types text on the keyboard.
///
/// N-BASIC scans the keyboard once per frame, but it first displays the labels of the function keys again when the
/// SHIFT key is pressed or released, which takes about 25 ms with 40 columns. Keys have to be pressed for longer than
/// that.
pub fn type_text(machine: &mut Pc8001, text: &str) {
    let (shift_row, shift_column) = Keyboard::SHIFT;
    for character in text.chars() {
        let (position, is_shifted) = key(character);
        for (is_pressed, frames) in [(true, 6), (false, 4)] {
            machine.keyboard().set_key(shift_row, shift_column, is_pressed && is_shifted);
            machine.keyboard().set_key(position.0, position.1, is_pressed);
            run_frames(machine, frames);
        }
    }
}

/// Types a program, and returns the duration between its first and last lines in CPU clock cycles, once it has ended.
fn measure(program: &str) -> u64 {
    const MARKER_ADDRESS: u16 = 60_000;
    let mut machine = boot();
    type_text(
        &mut machine,
        &format!("1 poke {MARKER_ADDRESS},1\n{program}77 poke {MARKER_ADDRESS},2\nrun\n"),
    );

    let mut wait_for_marker = |marker| {
        while machine.peek(MARKER_ADDRESS) != marker {
            assert!(
                machine.elapsed_cycles() < 1 << 30,
                "unexpected screen:\n{}",
                read_screen(&machine)
            );
            machine.step();
        }
        machine.elapsed_cycles()
    };
    let start = wait_for_marker(1);
    wait_for_marker(2) - start
}

#[ignore]
#[test]
fn n_basic_expression() {
    let mut machine = boot();
    let screen = read_screen(&machine);
    assert!(screen.contains("BASIC Ver"), "unexpected screen:\n{screen}");
    assert!(screen.contains("Ok"), "unexpected screen:\n{screen}");

    type_text(&mut machine, "?6*7\n");
    let screen = read_screen(&machine);
    assert!(screen.lines().any(|line| line.trim() == "42"), "unexpected screen:\n{screen}");
}

/// N-BASIC finds 10402 bytes of free memory after it is powered on with 16 KB of RAM, and 26786 bytes with 32 KB
/// (PC-8001・6001ハンドブック, 朝日ソノラマ, 1982, p. 40).
#[test_case(Ram::Kb16, "10402"; "16 KB")]
#[test_case(Ram::Kb32, "26786"; "32 KB")]
#[ignore]
fn n_basic_free_memory(ram: Ram, expected: &str) {
    let mut machine = boot_with_configuration(
        &[0; CHARACTER_ROM_SIZE],
        Configuration { ram, ..Configuration::default() },
    );
    type_text(&mut machine, "?fre(0)\n");
    let screen = read_screen(&machine);
    assert!(screen.lines().any(|line| line.trim() == expected), "unexpected screen:\n{screen}");
}

/// A listing followed by its output, which is 4 seconds, demonstrates how slow it is to clear an array with a loop
/// (section 8-20, p. 209). This also involves the calendar clock.
#[ignore]
#[test]
fn n_basic_loop_duration() {
    let mut machine = boot();
    type_text(
        &mut machine,
        "10 time$=\"00:00:00\"\n20 dim a(1000)\n30 for i=0 to 1000\n40 a(i)=0\n50 next\n60 ?time$\nrun\n",
    );
    run_frames(&mut machine, 5 * 62);

    let screen = read_screen(&machine);
    assert!(screen.lines().any(|line| line == "00:00:04"), "unexpected screen:\n{screen}");
}

/// Programs run "nearly 30%" faster when the display is stopped by disabling the DMA controller (section 8-8, p. 192).
/// This is assumed to have been measured in the default mode, with 20 rows.
#[ignore]
#[test]
fn n_basic_display_cost() {
    const PROGRAM: &str = "30 for i=1 to 1000\n40 s=s+i\n50 next\n";
    let with_display = measure(PROGRAM);
    let without_display = measure(&format!("10 out 104,0\n{PROGRAM}"));

    let speedup = with_display as f64 / without_display as f64 - 1.0;
    assert!((0.27..0.30).contains(&speedup), "expected almost 30%, got {:.1}%", 100.0 * speedup);
}

/// Four benchmarks take the given numbers of seconds with and without the display, which port 51 stops (神田和也,
/// PC-8001の高速化, I/O, January 1983, p. 347, table 1). The times with the display were also published with the original
/// programs (笠作貴弥, HERO-09の製作, I/O, October 1982, p. 252, table 1).
///
/// The last program is published as 6 seconds without the display. This contradicts its 10 seconds with the display,
/// which slows programs down by 1.4 times, so that it has to take more than 7 seconds without it.
#[test_case("30 for i=1 to 10000\n40 next\n", 13, 9; "loop")]
#[test_case("30 for i%=1 to 10000\n40 next\n", 6, 4; "integer loop")]
#[test_case("30 for i=0 to 500\n40 x=cos(i):y=sin(i)\n50 next\n", 21, 15; "functions")]
#[test_case("30 i=0\n40 x=i*i:i=i+1\n50 if i<1000 then 40\n", 10, 7; "multiplication")]
#[ignore]
fn n_basic_benchmarks(program: &str, with_display: u64, without_display: u64) {
    for (setup, expected) in [("", with_display), ("10 out 81,0\n", without_display)] {
        let mut machine = boot();
        type_text(&mut machine, "width 40,25\n");
        type_text(
            &mut machine,
            &format!("{setup}20 time$=\"00:00:00\"\n{program}60 ?time$\nrun\n"),
        );
        run_frames(&mut machine, 62 * (expected as usize + 2));

        let screen = read_screen(&machine);
        let expected = format!("00:00:{expected:02}");
        assert!(screen.lines().any(|line| line == expected), "unexpected screen:\n{screen}");
    }
}

/// The update flag of the DMA controller is set from the end of a frame until the first transfer of the next one. Akira
/// Kawamata waits for it to rise then fall in order to change the display in between, which was verified on a PC-8001
/// (あなたの知らないN-BASICの真実, VSYNCに同期する).
#[ignore]
#[test]
fn n_basic_update_flag() {
    let mut machine = boot();
    type_text(&mut machine, "wait 104,16,16:wait 104,16,0:?7\n");
    run_frames(&mut machine, 10);

    let screen = read_screen(&machine);
    assert!(screen.lines().any(|line| line.trim() == "7"), "unexpected screen:\n{screen}");
}

/// The `BEEP` statement plays the tone of 2400 Hz for about 0.4 s (PC-8001・6001ハンドブック, 朝日ソノラマ, 1982). This
/// duration comes from a loop of N-BASIC, so it depends on the speed of the CPU and on the display.
#[ignore]
#[test]
fn n_basic_beep() {
    let mut machine = boot();
    machine.speaker().take_samples();
    type_text(&mut machine, "beep\n");
    run_frames(&mut machine, 30);

    let samples = machine.speaker().take_samples();
    let periods = samples.windows(2).filter(|pair| pair[0] < 0.5 && pair[1] >= 0.5).count();
    let first = samples.iter().position(|sample| *sample > 0.0).expect("no sound");
    let last = samples.iter().rposition(|sample| *sample > 0.0).unwrap();
    let duration = (last - first) as f64 / 48_000.0;
    assert!((periods as f64 / duration - 2400.0).abs() < 10.0, "{periods} periods in {duration} s");
    assert!((duration - 0.4).abs() < 0.02, "{duration} s");
}

/// Returns the position of the left edge of the picture on each of its lines that has one, with characters that are
/// entirely lit.
fn left_edges(machine: &Pc8001) -> Vec<(usize, usize)> {
    let rows = machine.monitor().picture().chunks(Monitor::WIDTH);
    let edges = rows.map(|row| row.iter().position(|color| *color != 0));
    edges.enumerate().filter_map(|(line, edge)| Some((line, edge?))).collect()
}

/// "ムカデ・シミュレーション" by Takehiro Ichinose (ASCII, September 1982, p. 190) makes part of the picture sway from side
/// to side by turning the synchronization of the character clock on and off, with spaces to set the pace. Each line is
/// a dot longer while the synchronization is on, which the horizontal oscillator of the monitor follows with a delay.
///
/// In the photograph of the article, the picture bends to the right every 72 lines, and moves by 3 to 4 dots in all.
/// The monitor that is emulated is not as fast to follow the signal as this one, whose model is not known, so its
/// picture moves by 5 dots.
#[ignore]
#[test]
fn n_basic_sway() {
    let mut machine = boot_with_characters(&[0xFF; CHARACTER_ROM_SIZE]);
    type_text(&mut machine, "100 defint a-z:width 80,20:console 1,25,0,1:print chr$(12)\n");
    type_text(
        &mut machine,
        "140 for k=0 to 300:out 65,8:            out 65,0:              next\n",
    );
    type_text(&mut machine, "150 goto 140\n");
    type_text(&mut machine, "run\n");

    run_frames(&mut machine, 60);
    let first = left_edges(&machine);
    run_frames(&mut machine, 1);
    let second = left_edges(&machine);
    // The loop does not keep pace with the frames, so the bends move.
    assert_ne!(first, second);

    // The picture is steady again once the program is interrupted.
    let (row, column) = Keyboard::STOP;
    for is_pressed in [true, false] {
        machine.keyboard().set_key(row, column, is_pressed);
        run_frames(&mut machine, 20);
    }
    // The cursor hides the first character of a row, which moves the edge by a whole character there.
    let steady = left_edges(&machine);
    let steady_edge = steady[0].1;
    assert!(
        steady.iter().all(|(_, edge)| [steady_edge, steady_edge + 8].contains(edge)),
        "{steady:?}"
    );

    for edges in [&first, &second] {
        let min = edges.iter().map(|(_, edge)| *edge).min().unwrap();
        let max = edges.iter().map(|(_, edge)| *edge).max().unwrap();
        assert!((5..=6).contains(&(max - min)), "{edges:?}");
        assert!(min < steady_edge && steady_edge < max, "{edges:?}");
        // The picture bends by a dot per line at most, instead of being torn. Each row ends with 2 blank lines, which
        // do not have an edge.
        assert!(edges.windows(2).all(|pair| pair[0].1.abs_diff(pair[1].1) <= 3), "{edges:?}");

        let bends = edges.windows(2).filter(|pair| pair[0].1 == min && pair[1].1 > min);
        let bends: Vec<_> = bends.map(|pair| pair[1].0).collect();
        assert!(bends.len() > 1, "{edges:?}");
        assert!(bends.windows(2).all(|pair| (pair[1] - pair[0]).abs_diff(72) <= 3), "{bends:?}");
    }
}

/// Presses RETURN to start a cassette command, then runs the machine with a recorder until it switches the motor off,
/// which is how the command ends. The motor is already on before the first command, as N-BASIC turns it on when it
/// starts.
pub fn run_tape(machine: &mut Pc8001, recorder: &mut Recorder) {
    machine.connect_recorder(std::mem::take(recorder));
    let start = machine.elapsed_cycles();
    let mut was_motor_on = false;
    let (row, column) = Keyboard::RETURN;
    while machine.is_tape_motor_on() || !was_motor_on {
        let time = machine.elapsed_cycles() - start;
        was_motor_on |= machine.is_tape_motor_on();
        machine.keyboard().set_key(row, column, time < CPU_FREQUENCY / 10);
        machine.step();
        assert!(time < 120 * CPU_FREQUENCY, "unexpected screen:\n{}", read_screen(machine));
    }
    *recorder = machine.disconnect_recorder().unwrap();
}

/// A program that `CSAVE` records can be loaded back by `CLOAD` on another machine, from the signal alone.
///
/// The signal is made of tones of 2400 Hz and 1200 Hz, which change every 832 and 1664 clock cycles. A CSW image keeps
/// it as it is. N-BASIC begins with 1200 Hz for a count of 60000h, which is about 2.5 s according to Enri, then with
/// 2400 Hz for a count of 10000h.
#[ignore]
#[test]
fn n_basic_cassette() {
    const PROGRAM: &str = "10 print 6*7\n20 print \"tape\"\n";
    /// The duration of half a period of 2400 Hz in CPU clock cycles.
    const HALF_PERIOD: u64 = 832;

    let mut machine = boot();
    type_text(&mut machine, PROGRAM);
    type_text(&mut machine, "csave \"t\"");
    let mut recorder = Recorder::new(Tape::blank(10));
    recorder.set_mode(Mode::Record);
    run_tape(&mut machine, &mut recorder);

    // The recording starts and stops in the middle of an interval. The one in which it starts can be the second one, as
    // the first one is always low. The last one is the rest of the tape.
    let inner = |tape: &Tape| tape.intervals()[2..tape.intervals().len() - 2].to_vec();
    let tape = recorder.tape();
    let intervals = inner(&tape);
    assert!(intervals.iter().all(|interval| [HALF_PERIOD, 2 * HALF_PERIOD].contains(interval)));
    let is_long = |interval: &u64| *interval == 2 * HALF_PERIOD;
    let leader = intervals.iter().position(is_long).unwrap();
    let mark = leader + intervals[leader..].iter().position(|interval| !is_long(interval)).unwrap();
    let data = mark + intervals[mark..].iter().position(is_long).unwrap();
    let seconds = |intervals: &[u64]| intervals.iter().sum::<u64>() as f64 / CPU_FREQUENCY as f64;
    let (leader, mark) = (seconds(&intervals[leader..mark]), seconds(&intervals[mark..data]));
    assert!((leader - 2.5).abs() < 0.15, "{leader} s");
    assert!((leader / mark - 6.0).abs() < 0.1, "{leader} s and {mark} s");

    let image = Tape::from_csw(&tape.to_csw()).unwrap();
    assert!(intervals == inner(&image));
    let mut recorder = Recorder::new(image);
    recorder.set_mode(Mode::Play);
    let mut machine = boot();
    type_text(&mut machine, "cload \"t\"");
    run_tape(&mut machine, &mut recorder);
    run_frames(&mut machine, 30);
    let screen = read_screen(&machine);
    assert!(screen.lines().any(|line| line.trim() == "Found:t"), "unexpected screen:\n{screen}");

    type_text(&mut machine, "run\n");
    run_frames(&mut machine, 30);
    let screen = read_screen(&machine);
    assert!(screen.lines().any(|line| line.trim() == "42"), "unexpected screen:\n{screen}");
    assert!(screen.lines().any(|line| line.trim() == "tape"), "unexpected screen:\n{screen}");
}

/// `LPRINT` sends a line to the printer, followed by a carriage return and a line feed, which make the printer print
/// the line and feed the paper.
#[ignore]
#[test]
fn n_basic_printer() {
    use hacchi::printer::{Pc8023, Shape};

    let mut machine = boot();
    machine.connect_printer(Pc8023::new(Default::default()));
    type_text(&mut machine, "lprint \"hacchi\";6*7\n");
    type_text(&mut machine, "lprint \"a\"\n");
    run_frames(&mut machine, 30);

    let character = Pc8023::UNITS_PER_INCH / 10;
    let line = i32::try_from(Pc8023::LINE_SPACING).unwrap();
    let marks = machine.printer().unwrap().take_output().marks;
    let marks: Vec<_> =
        marks.iter().map(|mark| (mark.shape, mark.x / character, mark.y / line)).collect();
    // The spaces around the number leave no mark.
    let mut expected: Vec<_> =
        (0..).zip(*b"hacchi 42").map(|(x, code)| (Shape::Character(code), x, 0)).collect();
    expected.remove(6);
    expected.push((Shape::Character(b'a'), 0, 1));
    assert_eq!(expected, marks);
}

/// `TERM` makes the machine a terminal, which displays the bytes of a link and sends what is typed. `CLOAD` turns off
/// RTS and DTR, as the USART then receives the data of the tape, so that the bytes of the link wait instead of being
/// lost.
#[ignore]
#[test]
fn n_basic_terminal() {
    let mut machine = boot();
    machine.connect_serial_link();
    type_text(&mut machine, "cload \"t\"\n");
    machine.serial_link().unwrap().send(b"login:");
    run_frames(&mut machine, 60);
    assert_eq!(6, machine.serial_link().unwrap().pending_len());
    let (row, column) = Keyboard::STOP;
    machine.keyboard().set_key(row, column, true);
    run_frames(&mut machine, 6);
    machine.keyboard().set_key(row, column, false);
    run_frames(&mut machine, 30);

    // 8 data bits, no parity, and a clock of 16 times the rate, which is 300 baud.
    type_text(&mut machine, "term a,0,1,0\n");
    run_frames(&mut machine, 60);
    let screen = read_screen(&machine);
    assert!(screen.contains("login:"), "unexpected screen:\n{screen}");
    type_text(&mut machine, "guest\n");
    run_frames(&mut machine, 30);
    assert_eq!(b"guest\r"[..], machine.serial_link().unwrap().take_received());
}

/// Returns the bytes in the data tags of a T88 image, which begin with a header of 12 bytes.
fn t88_data(image: &[u8]) -> Vec<u8> {
    let mut rest = &image[24..];
    let mut data = vec![];
    while let Some((&[id, id_high, length, length_high], tag)) = rest.split_first_chunk() {
        let (tag, next) = tag.split_at(usize::from(u16::from_le_bytes([length, length_high])));
        if [id, id_high] == [0x01, 0x01] {
            data.extend(&tag[12..]);
        }
        rest = next;
    }
    data
}

/// A cassette recorder records what `CSAVE` sends. The tape holds the bytes that Enri describes for a program: its
/// name after ten D3h, then its lines, which end with zeros. It can be written to a T88 image, and `CLOAD` reads the
/// tape that the image describes.
#[ignore]
#[test]
fn n_basic_tape_image() {
    let mut machine = boot();
    type_text(&mut machine, "10 print 6*7\n");
    type_text(&mut machine, "csave \"abc\"");
    let mut recorder = Recorder::new(Tape::blank(10));
    recorder.set_mode(Mode::Record);
    run_tape(&mut machine, &mut recorder);

    let image = recorder.tape().to_t88(InputCircuit::PC8001);
    let bytes = t88_data(&image);
    assert_eq!([&[0xD3; 10][..], b"abc\0\0\0"].concat(), bytes[..16]);
    assert_eq!([0; 12], bytes[bytes.len() - 12..]);

    let mut recorder = Recorder::new(Tape::from_t88(&image).unwrap());
    recorder.set_mode(Mode::Play);
    let mut machine = boot();
    type_text(&mut machine, "cload \"abc\"");
    run_tape(&mut machine, &mut recorder);

    type_text(&mut machine, "run\n");
    run_frames(&mut machine, 30);
    let screen = read_screen(&machine);
    assert!(screen.lines().any(|line| line.trim() == "42"), "unexpected screen:\n{screen}");
}

/// Returns a recording of the signal of a tape with the given number of samples per second, as a WAV file. Each sample
/// is the average of the signal over its duration, so that a low rate still tells where the edges are.
fn recording(tape: &Tape, rate: u32) -> Vec<u8> {
    const PARTS: usize = 16;

    let mut parts = Vec::<u32>::new();
    let mut time = 0;
    for (index, interval) in tape.intervals().iter().enumerate() {
        time += interval;
        let count = (time * u64::from(rate) * PARTS as u64).div_ceil(Tape::RATE.into());
        parts.resize(count as usize, [0x40, 0xC0][index % 2]);
    }
    let average = |parts: &[u32]| (parts.iter().sum::<u32>() / parts.len() as u32) as u8;
    let samples: Vec<u8> = parts.chunks(PARTS).map(average).collect();
    // One channel of 8 bits without compression.
    let mut file = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0".to_vec();
    file.extend(rate.to_le_bytes());
    file.extend(b"\0\0\0\0\x01\0\x08\0data");
    file.extend((samples.len() as u32).to_le_bytes());
    file.extend(samples);
    file
}

/// `CLOAD` reads an audio recording of what `CSAVE` records, through the input circuit of the cassette interface. A
/// recording at a low sample rate is enough.
#[ignore]
#[test]
fn n_basic_tape_recording() {
    let mut machine = boot();
    type_text(&mut machine, "10 print 6*7\n");
    type_text(&mut machine, "csave \"abc\"");
    let mut recorder = Recorder::new(Tape::blank(10));
    recorder.set_mode(Mode::Record);
    run_tape(&mut machine, &mut recorder);

    for sample_rate in [44100, 11025] {
        let recording = recording(&recorder.tape(), sample_rate);
        let tape =
            Tape::from_wav(&recording, InputCircuit::PC8001, NORMAL_LOAD_LEVEL, None).unwrap();
        let mut recorder = Recorder::new(tape);
        recorder.set_mode(Mode::Play);
        let mut machine = boot();
        type_text(&mut machine, "cload \"abc\"");
        run_tape(&mut machine, &mut recorder);

        type_text(&mut machine, "run\n");
        run_frames(&mut machine, 30);
        let screen = read_screen(&machine);
        assert!(screen.lines().any(|line| line.trim() == "42"), "{sample_rate} Hz:\n{screen}");
    }
}

/// A tape read from a CMT image, which only has the bytes of its files, can be loaded: first a program with `CLOAD`,
/// then memory with the `L` command of the monitor. The image is made of what `CSAVE` and the `W` command record.
#[ignore]
#[test]
fn n_basic_cmt_image() {
    const ADDRESS: u16 = 0xD100;
    const VALUES: [u8; 3] = [17, 52, 65];

    let mut machine = boot();
    type_text(&mut machine, "10 print 6*7\n");
    type_text(&mut machine, "csave \"abc\"");
    let mut recorder = Recorder::new(Tape::blank(10));
    recorder.set_mode(Mode::Record);
    run_tape(&mut machine, &mut recorder);
    for (index, value) in VALUES.into_iter().enumerate() {
        type_text(&mut machine, &format!("poke {},{value}\n", usize::from(ADDRESS) + index));
    }
    type_text(&mut machine, "mon\nwd100,d102");
    run_tape(&mut machine, &mut recorder);
    let image = t88_data(&recorder.tape().to_t88(InputCircuit::PC8001));

    let mut recorder = Recorder::new(Tape::from_cmt(&image).unwrap());
    recorder.set_mode(Mode::Play);
    let mut machine = boot();
    type_text(&mut machine, "cload \"abc\"");
    run_tape(&mut machine, &mut recorder);
    type_text(&mut machine, "run\n");
    run_frames(&mut machine, 30);
    let screen = read_screen(&machine);
    assert!(screen.lines().any(|line| line.trim() == "42"), "unexpected screen:\n{screen}");

    assert_eq!(0, machine.peek(ADDRESS));
    type_text(&mut machine, "mon\nl");
    run_tape(&mut machine, &mut recorder);
    let loaded: Vec<_> = (0..3).map(|index| machine.peek(ADDRESS + index)).collect();
    assert_eq!(VALUES.to_vec(), loaded, "unexpected screen:\n{}", read_screen(&machine));
}

/// A machine that restores the state of another one has its program, and runs it.
#[cfg(feature = "state")]
#[ignore]
#[test]
fn n_basic_state() {
    let mut machine = boot();
    type_text(&mut machine, "10 print 6*7\n");
    let state = machine.save_state();

    let mut other = boot();
    assert_eq!(Ok(()), other.load_state(&state));
    type_text(&mut other, "run\n");
    run_frames(&mut other, 30);
    let screen = read_screen(&other);
    assert!(screen.lines().any(|line| line.trim() == "42"), "unexpected screen:\n{screen}");
}

/// A snapshot restores the program, the settings of the display and the position of the cursor, whether it is taken at
/// the prompt, as in the emulator N80, or by a program that is called from the monitor, as on a real machine.
#[ignore]
#[test]
fn n_basic_snapshot() {
    let characters = &[0xFF; CHARACTER_ROM_SIZE];
    let configuration = Configuration { ram: Ram::Kb32, ..Configuration::default() };
    let mut machine = boot_with_configuration(characters, configuration);
    for line in ["width 80,25\n", "console ,,,1\n", "color 2\n", "10 print 6*7\n"] {
        type_text(&mut machine, line);
        run_frames(&mut machine, 10); // N-BASIC misses the keys that are pressed while it clears the screen.
    }
    // The return address is at the top of the stack while N-BASIC waits for the vertical retrace.
    while machine.cpu().registers[RegisterPairType::PC] != 0x03E4 {
        machine.step();
    }
    let mut snapshot: Vec<_> = (0x8000..0xFF3D).map(|address| machine.peek(address)).collect();
    snapshot.push(0xC9); // RET
    snapshot.extend(machine.cpu().registers[RegisterPairType::SP].to_le_bytes());

    let load = |snapshot: &[u8]| {
        let mut machine = power_on(characters, configuration);
        assert_eq!(Ok(()), machine.load_snapshot(snapshot));
        run_frames(&mut machine, 2);
        machine
    };
    let mut other = load(&snapshot);
    assert_eq!(read_screen(&machine), read_screen(&other));
    let picture = machine.monitor().picture();
    let is_same_picture = (0..64).any(|_| {
        other.run_frame();
        picture == other.monitor().picture()
    });
    assert!(is_same_picture, "the cursor should blink, and the rest should be the same");

    snapshot.extend([0xED, 0x73, 0x3E, 0xFF, HALT]); // LD (0xFF3E), SP; HALT
    let mut machine = load(&snapshot);
    type_text(&mut machine, "width 40\n");
    run_frames(&mut machine, 10);
    type_text(&mut machine, "mon\ngff40\n");
    run_until_halt(&mut machine);
    let snapshot: Vec<_> = (0x8000..0xFF40).map(|address| machine.peek(address)).collect();
    let mut machine = load(&snapshot);
    type_text(&mut machine, "run\n");
    run_frames(&mut machine, 30);
    let screen = read_screen(&machine);
    assert!(screen.lines().any(|line| line.trim() == "42"), "unexpected screen:\n{screen}");
    assert!(!screen.contains("error"), "unexpected screen:\n{screen}");
}

/// With a PC-8033 but no disk unit, N-BASIC tries to reach the disk unit when it starts, and gives up after a timeout
/// of about 3.7 seconds, after which it starts as usual. No measurement of this on a real machine was found.
#[test]
#[ignore]
fn n_basic_pc8033_without_disk_unit() {
    let configuration =
        Configuration { expansion: Some(Expansion::Pc8033), ..Configuration::default() };
    let mut machine = boot_with_configuration(&[0; CHARACTER_ROM_SIZE], configuration);
    assert!(!read_screen(&machine).contains("NEC PC-8001 BASIC"));

    run_frames(&mut machine, 150);
    let screen = read_screen(&machine);
    assert!(screen.contains("NEC PC-8001 BASIC"), "unexpected screen:\n{screen}");
}

/// N-BASIC 1.1 calls the program in the PROMs of a PC-8011 that starts in mode 3, as it does with a ROM in the free
/// socket of the PC-8001. The program is the "8bitdev expansion ROM #1" (<https://github.com/0cjs/8bitdev>), which
/// prints its name and adds commands to N-BASIC through its hooks for DISK BASIC. Its image must be given in the
/// `EXPANSION_ROM` environment variable.
#[test]
#[ignore]
fn n_basic_expansion_proms() {
    let proms = fs::read(env::var("EXPANSION_ROM").expect("EXPANSION_ROM must be set")).unwrap();
    let expansion = Expansion::Pc8011 { reset_mode: Pc8011ResetMode::Mode3, memory_packs: 0 };
    let configuration = Configuration { expansion: Some(expansion), ..Configuration::default() };
    let mut machine = power_on(&[0; CHARACTER_ROM_SIZE], configuration);
    machine.set_expansion_proms(&proms);
    // Without a disk unit, N-BASIC starts after a timeout.
    run_frames(&mut machine, 400);
    let screen = read_screen(&machine);
    assert!(screen.contains("8bitdev expansion ROM #1."), "unexpected screen:\n{screen}");

    type_text(&mut machine, "cmd help\n");
    run_frames(&mut machine, 60);
    let screen = read_screen(&machine);
    assert!(screen.contains("CMD HELP|HELLO|TMON"), "unexpected screen:\n{screen}");
}

/// Returns a disk unit of the given model, with the disk of the image in the given environment variable in its first
/// drive. The firmware is in the `PC_80S31_ROM` environment variable for the PC-80S31, and in `DISK_UNIT_ROM` for the
/// others. The image is in the IMD format if its name ends with `.imd`, and in the D88 format otherwise.
pub fn disk_unit(model: Model, image: &str) -> Pc8031 {
    let path = |name| env::var(name).unwrap_or_else(|_| panic!("{name} must be set"));
    let firmware = if model == Model::Pc80S31 { "PC_80S31_ROM" } else { "DISK_UNIT_ROM" };
    let rom = fs::read(path(firmware)).unwrap();
    let path = path(image);
    let image = fs::read(&path).unwrap();
    let disk = if path.to_lowercase().ends_with(".imd") {
        imd::read(&image).unwrap()
    } else {
        d88::read(&image).unwrap()
    };
    let mut unit = Pc8031::new(&rom.try_into().unwrap(), model, false);
    unit.drive(0).unwrap().insert(disk);
    unit
}

/// With a PC-8033 and a PC-8031-2W, N-BASIC starts DISK BASIC from a system disk. NEC describes the start as about 9
/// seconds until the LED of drive 1 lights, and about 9 more until DISK BASIC asks for the number of files
/// (PC-8031B/32B Mini Disk Unit Reference Manual, software section, chapter 2). The firmware of the disk unit and the
/// image of the disk must be given in the `DISK_UNIT_ROM` and `DISK_IMAGE` environment variables.
#[test]
#[ignore]
fn n_basic_disk_basic() {
    start_disk_basic(WITH_PC8033, disk_unit(Model::Pc8031_2W, "DISK_IMAGE"));
}

/// The same with a PC-80S31, whose firmware must be given in the `PC_80S31_ROM` environment variable. Its drives step
/// faster, and its firmware waits for them to be ready after each seek.
#[test]
#[ignore]
fn n_basic_pc_80s31() {
    start_disk_basic(WITH_PC8033, disk_unit(Model::Pc80S31, "DISK_IMAGE"));
}

/// Each BASIC of the PC-8001mkII does the same without an expansion unit. N-80 DISK BASIC has its own system disk,
/// whose image must be given in the `N80_DISK_IMAGE` environment variable.
#[test_case(Basic::N, "DISK_IMAGE"; "N-BASIC")]
#[test_case(Basic::N80, "N80_DISK_IMAGE"; "N80-BASIC")]
#[ignore]
fn mk2_disk_basic(basic: Basic, image: &str) {
    let configuration = Mk2Configuration { basic, ..Mk2Configuration::default() };
    start_disk_basic(configuration, disk_unit(Model::Pc8031_2W, image));
}

/// The same with a single-sided PC-8031 and a single-sided system disk, whose image must be given in the
/// `SINGLE_SIDED_DISK_IMAGE` environment variable. The firmware of the Japanese single-sided units was not dumped, so
/// the test runs with that of the PC-8031-2W.
#[test]
#[ignore]
fn n_basic_single_sided_disk_basic() {
    start_disk_basic(WITH_PC8033, disk_unit(Model::Pc8031, "SINGLE_SIDED_DISK_IMAGE"));
}

/// A PC-8001 with a PC-8033.
const WITH_PC8033: Configuration =
    Configuration { ram: Ram::Kb16, expansion: Some(Expansion::Pc8033), pcg: None };

/// Starts DISK BASIC with the given disk unit, then again after a reset, and after the machine alone was powered off
/// and on.
fn start_disk_basic(configuration: impl Into<pc8001::Model> + Copy, unit: Pc8031) {
    let mut machine = power_on(&[0; CHARACTER_ROM_SIZE], configuration);
    assert!(machine.connect_disk_unit(unit).is_ok());
    wait_for_disk_basic(&mut machine);

    for is_pressed in [true, false] {
        machine.set_reset_button(is_pressed);
    }
    while read_screen(&machine).contains(DISK_BASIC_QUESTION) {
        machine.run_frame();
    }
    wait_for_disk_basic(&mut machine);

    let unit = machine.disconnect_disk_unit().unwrap();
    machine = power_on(&[0; CHARACTER_ROM_SIZE], configuration);
    assert!(machine.connect_disk_unit(unit).is_ok());
    wait_for_disk_basic(&mut machine);
}

/// The first question of DISK BASIC.
const DISK_BASIC_QUESTION: &str = "How many files";

/// Runs the machine until DISK BASIC asks for the number of files.
fn wait_for_disk_basic(machine: &mut Pc8001) {
    let start = machine.elapsed_cycles();
    while !read_screen(machine).contains(DISK_BASIC_QUESTION) {
        assert!(
            machine.elapsed_cycles() - start < 60 * CPU_FREQUENCY,
            "unexpected screen:\n{}",
            read_screen(machine)
        );
        machine.run_frame();
    }
    let seconds = (machine.elapsed_cycles() - start) as f64 / CPU_FREQUENCY as f64;
    println!("DISK BASIC asks for the number of files after {seconds:.1} s");
}

/// 8TX, which `CLOAD` reads from its tape in DISK BASIC, copies a file from the folder of 8Transfer to a disk and back
/// through each of the serial ports that its menu selects: that of the PC-8001 and the two channels of the PC-8011.
/// The images of [`n_basic_disk_basic`] are needed.
#[test]
#[ignore]
fn n_basic_file_transfer() {
    let configuration = Configuration {
        ram: Ram::Kb32,
        expansion: Some(Expansion::Pc8011 { reset_mode: Pc8011ResetMode::Mode0, memory_packs: 0 }),
        ..Configuration::default()
    };
    let mut machine = power_on(&[0; CHARACTER_ROM_SIZE], configuration);
    assert!(machine.connect_disk_unit(disk_unit(Model::Pc8031_2W, "DISK_IMAGE")).is_ok());
    wait_for_disk_basic(&mut machine);
    type_text(&mut machine, "1\n");
    run_frames(&mut machine, 120);
    type_text(&mut machine, "cload \"8TX\"");
    let tape = fs::read("demos/8tx.t88").unwrap();
    let mut recorder = Recorder::new(Tape::from_t88(&tape).unwrap());
    recorder.set_mode(Mode::Play);
    run_tape(&mut machine, &mut recorder);
    run_frames(&mut machine, 60);

    let folder = tempfile::tempdir().unwrap();
    let data: Vec<u8> = (0..1000_u32).map(|value| (value % 251) as u8).collect();
    fs::write(folder.path().join("data"), &data).unwrap();
    let mut server = hacchi_8tx::Server::new(folder.path().to_path_buf());
    machine.set_serial_rate(SerialRate::Baud4800);
    machine.connect_serial_link();
    for channel in 0..SERIAL_CHANNELS {
        pc8011(&mut machine).set_serial_rate(channel, SerialRate::Baud4800);
        pc8011(&mut machine).connect_serial_link(channel);
    }
    // Runs until the screen ends with the given text, above the labels of the function keys.
    let mut run_until = |machine: &mut Pc8001, text: &str| {
        for _ in 0..3600 {
            machine.run_frame();
            for port in 0..=SERIAL_CHANNELS {
                let link = match port.checked_sub(1) {
                    Some(channel) => pc8011(machine).serial_link(channel),
                    None => machine.serial_link(),
                };
                let link = link.unwrap();
                for byte in link.take_received() {
                    link.send(&server.receive(byte));
                }
            }
            let screen = read_screen(machine);
            let (rows, _labels) = screen.trim_end().rsplit_once('\n').unwrap();
            if rows.trim_end().ends_with(text) {
                // 8TX then waits for a key.
                return run_frames(machine, 30);
            }
        }
        panic!("unexpected screen:\n{}", read_screen(machine));
    };
    type_text(&mut machine, "run\n");
    for (index, port) in ["PC-8001", "PC-8011 channel 1", "PC-8011 channel 2"].iter().enumerate() {
        let menu = format!("5 Serial port: {port}\n6 End");
        run_until(&mut machine, &menu);
        type_text(&mut machine, "3data\n");
        run_until(&mut machine, "Disk file (RETURN: data)?");
        type_text(&mut machine, &format!("copy{index}\n"));
        run_until(&mut machine, &menu);
        type_text(&mut machine, &format!("4copy{index}\n"));
        run_until(&mut machine, &format!("PC file (RETURN: copy{index})?"));
        type_text(&mut machine, "\n");
        run_until(&mut machine, &menu);
        assert_eq!(data, fs::read(folder.path().join(format!("copy{index}"))).unwrap());
        type_text(&mut machine, "5");
    }
}

/// Returns the characters of the screen in 80 columns, a line for each row.
fn read_screen_80(machine: &Pc8001) -> String {
    let row = |row: u16| -> String {
        (0..80)
            .map(|column| match machine.peek(TEXT_ADDRESS + row * 120 + column) {
                code @ 0x20..=0x7E => char::from(code),
                _ => ' ',
            })
            .collect()
    };
    (0..ROWS).map(|index| row(index).trim_end().to_string()).collect::<Vec<_>>().join("\n")
}

/// N-BASIC starts NEC's CP/M 2.2 for the PC-8001A from a single-sided disk, with a PC-8012 that has a PC-8012-02 card
/// and 32 KB of RAM in the PC-8001, which make the 64 KB that CP/M fills.
#[test]
#[ignore]
fn cp_m() {
    let mut ram_cards = [None; PC8012_SLOTS];
    ram_cards[0] = Some(RamCard::Pc8012_02(RamCardJumpers::bank(0)));
    start_cp_m(Configuration {
        ram: Ram::Kb32,
        expansion: Some(Expansion::Pc8012 { ram_cards }),
        ..Configuration::default()
    });
}

/// The same with a PC-8001mkII, whose own RAM is used like that of the card.
#[test]
#[ignore]
fn mk2_cp_m() {
    start_cp_m(Mk2Configuration { basic: Basic::N, ..Mk2Configuration::default() });
}

/// Starts CP/M. Its loader keeps N-BASIC's ROM readable and the RAM below it writable while it copies CP/M there (port
/// E2 = 10), then replaces the ROM with this RAM (11). CP/M asks for the date and the time, then lists the files of the
/// disk. The image of the disk must be given in the `CP_M_IMAGE` environment variable, and the firmware of the disk
/// unit in `DISK_UNIT_ROM`.
fn start_cp_m(configuration: impl Into<pc8001::Model>) {
    let mut machine = power_on(&[0; CHARACTER_ROM_SIZE], configuration);
    assert!(machine.connect_disk_unit(disk_unit(Model::Pc8031, "CP_M_IMAGE")).is_ok());
    while !read_screen_80(&machine).contains("Enter DATE") {
        assert!(
            machine.elapsed_cycles() < 60 * CPU_FREQUENCY,
            "unexpected screen:\n{}",
            read_screen_80(&machine)
        );
        machine.run_frame();
    }
    assert!(read_screen_80(&machine).contains("56K CP/M  Version 2.2  (for NEC PC-8001A)"));

    // CP/M reads the keyboard once it has drawn the rest of the screen.
    run_frames(&mut machine, 60);
    for text in ["\n", "\n", "dir\n"] {
        type_text(&mut machine, text);
        run_frames(&mut machine, 300);
    }
    let screen = read_screen_80(&machine);
    assert!(screen.contains("STAT     COM"), "unexpected screen:\n{screen}");
}
