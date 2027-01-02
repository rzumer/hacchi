//! Tests of the raster timing.

use crate::common::*;
use hacchi::crtc::{Outputs, Upd3301};

/// HRTC begins at the last two characters of a line, and ends two characters before the first one. VRTC begins along
/// with it. This follows from the circuits of the first PC-8801 (川村清, PC-8801 N88-BASIC 解析マニュアル, 1982, pp.
/// 252-255 and 262).
#[test]
fn retrace_lead() {
    let mut format = FORMAT_80X25;
    format[4] = 0x20;
    let mut system = System::new(format, (0..25 * 80).map(|address| address as u8).collect());
    system.run_until_frame();
    for line in 0..200 {
        system.run_until(|outputs| !outputs.hrtc);
        system.run(CHARACTER_DELAY - 1);
        assert!(system.crtc.outputs().vsp);
        let first = line / 8 * 80;
        for column in 0..80 {
            let Outputs { cc, vsp, hrtc, vrtc, .. } = *system.tick();
            let is_ahead = column >= 80 - CHARACTER_DELAY;
            let expected = ((first + column) as u8, false, is_ahead, is_ahead && line == 199);
            assert_eq!((cc, vsp, hrtc, vrtc), expected, "line {line}, column {column}");
        }
        assert!(system.tick().vsp);
    }
}

/// Measures the number of character clocks in a line and in a frame, along with the width of the retrace signals.
fn measure(format: [u8; 5]) -> [usize; 4] {
    let mut system = System::new(format, vec![0]);
    system.run_until_frame();

    let horizontal_retrace = system.run_until(|outputs| !outputs.hrtc);
    let line = horizontal_retrace + system.run_until(|outputs| outputs.hrtc);

    system.run_until(|outputs| outputs.vrtc);
    let vertical_retrace = system.run_until(|outputs| !outputs.vrtc);
    let frame = vertical_retrace + system.run_until(|outputs| outputs.vrtc);

    [line, horizontal_retrace, frame, vertical_retrace]
}

/// The geometry of the N-BASIC screens, as explained by Enri: 32 retrace characters per line, and 6 or 7 retrace rows
/// for 20 or 25 rows respectively. okuyam2y measured 62.4 Hz with 25 rows on a PC-8801FH in 15 kHz mode (PC88_MiSTer
/// #98).
#[test]
fn n_basic_frame_rates() {
    /// The character clock of the PC-8001, which is an eighth of the dot clock
    const CLOCK_HZ: f64 = 14_318_180.0 / 8.0;

    let [line, horizontal_retrace, frame, vertical_retrace] = measure(FORMAT_80X20);
    assert_eq!([line, horizontal_retrace], [80 + 32, 32]);
    assert_eq!([frame, vertical_retrace], [260 * 112, 60 * 112]);
    assert!((CLOCK_HZ / frame as f64 - 61.462).abs() < 0.001);

    let [line, horizontal_retrace, frame, vertical_retrace] = measure(FORMAT_80X25);
    assert_eq!([line, horizontal_retrace], [80 + 32, 32]);
    assert_eq!([frame, vertical_retrace], [256 * 112, 56 * 112]);
    assert!((CLOCK_HZ / frame as f64 - 62.422).abs() < 0.001);
}

/// okuyam2y measured lines of H + Z + 4 characters on a PC-8801FH, where H and Z are the fields of the format.
#[test]
fn line_length() {
    for (h, z) in [(38, 24), (78, 31), (20, 10)] {
        let [line, horizontal_retrace, ..] = measure([0x80 | h, 0x98, 0x67, 0xC0 | z, 0x13]);
        assert_eq!(line, usize::from(h + z) + 4);
        assert_eq!(horizontal_retrace, usize::from(z) + 2);
    }
}

/// HRTC and VRTC keep running while the display is stopped (technical memo, p. 83).
/// The PC-8001 ROM relies on VRTC before starting the display.
#[test]
fn stopped_display() {
    let mut crtc = Upd3301::default();
    let (mut horizontal, mut vertical) = (0, 0);
    let mut previous = crtc.outputs().clone();
    for _ in 0..256 * CLOCKS_PER_LINE {
        crtc.tick(false);
        let outputs = crtc.outputs().clone();
        assert!(outputs.vsp && !crtc.drq() && !crtc.int());
        horizontal += usize::from(outputs.hrtc && !previous.hrtc);
        vertical += usize::from(outputs.vrtc && !previous.vrtc);
        previous = outputs;
    }
    assert_eq!((horizontal, vertical), (256, 1));
}

/// VRTC changes at the beginning of a horizontal retrace. The PC-8001 derives VSYNC by counting the end of each HRTC
/// pulse during VRTC (IC60), so both signals must not change at the same time.
#[test]
fn retrace_alignment() {
    let mut system = System::new(FORMAT_80X25, vec![0]);
    for _ in 0..2 {
        let vrtc = system.crtc.outputs().vrtc;
        let mut previous = system.crtc.outputs().hrtc;
        loop {
            let outputs = system.tick();
            if outputs.vrtc != vrtc {
                assert!(outputs.hrtc && !previous);
                break;
            }
            previous = outputs.hrtc;
        }
    }
}

/// The line counter advances after the last character of a line, and is limited to the 4 bits of LC0-3: okuyam2y found
/// that characters repeat from their top after 16 lines on a PC-8801FH.
#[test]
fn line_counter() {
    let mut format = FORMAT_80X20;
    format[2] = 0x60 | 19;
    let mut system = System::new(format, vec![0]);
    system.run_until_frame();
    system.run(CHARACTER_DELAY);

    for line in 0..40 {
        let expected = line % 20 % 16;
        assert!(system.crtc.outputs().hrtc);
        for _ in 0..CLOCKS_PER_LINE {
            assert_eq!(system.crtc.outputs().lc, expected);
            system.tick();
        }
    }
}

/// RESET COUNTERS clears all the counters (Enri), which places the beam at the top left corner of the screen.
#[test]
fn reset_counters() {
    let mut system = System::new(FORMAT_80X25, vec![0]);
    system.run(5000);
    system.command(RESET_COUNTERS);

    // The counters are held for the duration of the first character.
    assert!(!system.crtc.outputs().hrtc && !system.crtc.outputs().vrtc);
    assert_eq!(system.run_until(|outputs| outputs.hrtc), 80);
    assert_eq!(system.run_until(|outputs| outputs.lc == 1), CHARACTER_DELAY);
    assert_eq!(system.run_until(|outputs| outputs.vrtc), 199 * CLOCKS_PER_LINE - CHARACTER_DELAY);
}
