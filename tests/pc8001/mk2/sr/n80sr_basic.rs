//! Tests of the graphics of N80SR-BASIC, which draws through the ALU. The effects of the statements come from its
//! Reference Manual (NEC, 1985), chapter 2.

use super::MK2SR;
use crate::display::{LEFT_80_COLUMNS, TOP};
use crate::n_basic::{boot_with_configuration, disk_unit, power_on, run_frames, type_text};
use crate::*;
use hacchi::disk_unit::Model;
use hacchi::monitor::Monitor;
use test_case::test_case;

/// Clears the screen and runs statements, which are in graphics mode 0 unless they select another one.
fn run_statements(machine: &mut Pc8001, statements: &str) {
    type_text(machine, &format!("width 80,25:screen 0,0,0,1:color,0:cls 3:{statements}\n"));
    run_frames(machine, 300);
}

/// Returns the colors of a line of the graphics, each with its number of dots.
fn line(machine: &Pc8001, line: usize) -> Vec<(u8, usize)> {
    let start = (TOP + line) * Monitor::WIDTH + LEFT_80_COLUMNS;
    let dots = &machine.monitor().picture()[start..start + 640];
    dots.chunk_by(|a, b| a == b).map(|dots| (dots[0], dots.len())).collect()
}

/// Checks line 100 of the graphics after the given statements. The character `*` is solid, like all of those that
/// `CONSOLE` selects with hiragana.
fn check_line_100(statements: &str, expected: &[(u8, usize)]) {
    let mut characters = [0; CHARACTER_ROM_SIZE];
    characters[usize::from(b'*') << 3..][..8].fill(0xFF);
    let mut machine = boot_with_configuration(&characters, MK2SR);
    machine.set_hiragana(&[0xFF; CHARACTER_ROM_SIZE]);
    run_statements(&mut machine, statements);
    assert_eq!(expected, line(&machine, 100));
}

/// `POINT` and `PAINT` look for colors, and `PUT@` inverts them with `PRESET`.
#[test_case(
    "line(100,50)-(200,150),5,bf:circle(400,100),50,3:paint(400,100),6,3",
    &[(0, 100), (5, 101), (0, 149), (3, 1), (6, 99), (3, 1), (0, 189)]; "LINE, CIRCLE and PAINT"
)]
#[test_case(
    "pset(10,100),4:line(20,100)-(29,100),point(10,100)",
    &[(0, 10), (4, 1), (0, 9), (4, 10), (0, 610)]; "PSET and POINT"
)]
#[test_case(
    "dim g(64):line(0,90)-(31,110),3,bf:get@(0,90)-(31,110),g:put@(99,90),g,pset:put@(200,90),g,preset",
    &[(3, 32), (0, 67), (3, 32), (0, 69), (4, 32), (0, 408)]; "GET@ and PUT@"
)]
#[test_case(
    "line(100,50)-(200,150),5,bf:color=(5,2):color=(0,1)",
    &[(1, 100), (2, 101), (1, 439)]; "palette"
)]
#[ignore]
fn drawing(statements: &str, expected: &[(u8, usize)]) {
    check_line_100(statements, expected);
}

/// `SCREEN` selects the order of the text and of the two pages of mode 2, which are red and green here.
#[test_case(0, &[(0, 80), (7, 48), (2, 72), (4, 100), (0, 340)]; "text, first page, second page")]
#[test_case(2, &[(0, 80), (7, 48), (2, 22), (4, 150), (0, 340)]; "text, second page, first page")]
#[test_case(4, &[(0, 80), (7, 20), (2, 100), (4, 100), (0, 340)]; "first page, second page, text")]
#[test_case(6, &[(0, 80), (7, 20), (2, 50), (4, 150), (0, 340)]; "second page, first page, text")]
#[ignore]
fn priorities(order: u8, expected: &[(u8, usize)]) {
    let statements = "line(50,50)-(99,150),2,bf:screen,,1:line(75,50)-(149,150),4,bf";
    let text = "locate 10,12:print \"******\"";
    check_line_100(&format!("screen 2,{order},0,3:{statements}:{text}"), expected);
}

/// Modes 1 and 3 have 3 and 6 pages with the color of the text, and `SCREEN` displays every other one here.
#[test_case(1, 2, 0b101, 200, &[(7, 100), (1, 300), (7, 100), (1, 140)]; "640 dots")]
#[test_case(
    3, 5, 0b1_0101, 50, &[(7, 50), (1, 150), (7, 50), (1, 150), (7, 50), (1, 190)]; "320 dots"
)]
#[ignore]
fn pages(mode: u8, last: u8, displayed_pages: u8, distance: u16, expected: &[(u8, usize)]) {
    let box_end = format!("(p*{distance}+{},150)", distance / 2 - 1);
    let line = format!("screen,,p:line(p*{distance},50)-{box_end},7,bf");
    let statements = format!("color,1:for p=0 to {last}:{line}:next");
    check_line_100(&format!("screen {mode}:{statements}:screen,,,{displayed_pages}"), expected);
}

/// `CONSOLE` replaces the characters that are already on the screen.
#[test]
#[ignore]
fn hiragana() {
    check_line_100("console,,,,1", &[(7, 640)]);
}

/// `ROLL` moves the graphics up or down by lines, and to the left or to the right by bytes. The color of the background
/// fills the rest (p. 2-183). Only Disk BASIC has this statement, so the image of its system disk must be given in the
/// `N80SR_DISK_IMAGE` environment variable, and the firmware of the PC-80S31 in `PC_80S31_ROM`.
#[test_case(0, 1; "640 dots")]
#[test_case(2, 2; "320 dots")]
#[ignore]
fn roll(mode: u8, dot_width: u8) {
    let mut machine = power_on(&[0; CHARACTER_ROM_SIZE], MK2SR);
    assert!(machine.connect_disk_unit(disk_unit(Model::Pc80S31, "N80SR_DISK_IMAGE")).is_ok());
    run_frames(&mut machine, 700);
    type_text(&mut machine, "1\n"); // The number of files
    run_frames(&mut machine, 60);

    // A box 96 dots from the left, 104 dots wide and 61 lines high, on a background that changes before the statement
    let (left, right, bytes) = (96 / dot_width, 200 / dot_width - 1, 8 / dot_width);
    let drawing = format!(
        "console,,0:screen {mode}:color,3:cls 3:line({left},80)-({right},140),5,bf:color,1"
    );
    run_statements(&mut machine, &format!("{drawing}:roll 40:roll {bytes},1"));
    for (y, expected) in [
        (39, &[(3, 576), (1, 64)][..]),
        (40, &[(3, 32), (5, 104), (3, 440), (1, 64)]),
        (100, &[(3, 32), (5, 104), (3, 440), (1, 64)]),
        (101, &[(3, 576), (1, 64)]),
        (159, &[(3, 576), (1, 64)]),
        (160, &[(1, 640)]),
        (199, &[(1, 640)]),
    ] {
        assert_eq!(expected, line(&machine, y), "up and left, line {y}");
    }
    run_statements(&mut machine, &format!("{drawing}:roll 40,2:roll {bytes},3"));
    for (y, expected) in [
        (39, &[(1, 640)][..]),
        (40, &[(1, 64), (3, 576)]),
        (119, &[(1, 64), (3, 576)]),
        (120, &[(1, 64), (3, 96), (5, 104), (3, 376)]),
        (180, &[(1, 64), (3, 96), (5, 104), (3, 376)]),
        (181, &[(1, 64), (3, 576)]),
        (199, &[(1, 64), (3, 576)]),
    ] {
        assert_eq!(expected, line(&machine, y), "down and right, line {y}");
    }
}
