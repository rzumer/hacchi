//! An emulator of the Watanabe WX4671 MIPLOT, a flatbed pen plotter for paper of up to A3.
//!
//! Its maker had the PC-8001 among the computers that it connects to (ASCII, October 1980, p. 110), and a dealer
//! connected it to the printer port, without any other interface (I/O, December 1980, p. 264).
//!
//! No copy of its manuals was found, apart from pages of the one in English that a thesis reproduces (G. Victoria,
//! Saisie interactive de textes par lecture optique de caractères, Université Paul Sabatier, Toulouse, 1983, pp.
//! 147-151, <https://archive.org/details/IA41545106_0007>). They have the drawing of the self-test, the commands and
//! the codes. Comments refer to them as the manual, with the pages of the thesis. The emulator also follows these
//! publications:
//! - プロッタ入門, ラジオ技術社, October 1980, a book on this plotter, with its handshake, its panel, its errors and its
//!   printer mode. It was only read in the excerpts that the full-text search of the National Diet Library shows
//!   (<https://dl.ndl.go.jp/pid/12627359>), so a copy would have to confirm what comes from it. Comments give the
//!   frames of the library's scan, which have two pages each.
//! - Interface Age, May 1981, pp. 58-62, with the circuit and the timing of the interface, the commands and the marks.
//! - 月刊マイコン, August 1981, pp. 227-236, with the parameters that can be omitted.
//! - m&p COMPUTER 6, September 1980, pp. 42-47, which describes each command.
//! - CHIP, January 1981, pp. 30-33, with the speed and the terminators.
//! - Mikro+Kleincomputer 80-4, pp. 11-13, with the drawing of the self-test.
//! - CBM/PET News 82-5, pp. 15-21, with a plot, its program and the subroutines of the maker for the computers of
//!   Commodore.
//!
//! Where they leave something open, it follows the MP1000, a later plotter of the same maker that takes the commands of
//! the WX4671 (Mikro+Kleincomputer 84-3, p. 11; Western Graphtec, MP2300 User's Manual, chapter 10-1).
//!
//! The self-test, which the four keys of the panel start at power-up, and the PEN UP switch are not emulated.

use crate::clock::{Duration, MICROSECOND, MILLISECOND};
use font::Shape;
use std::collections::VecDeque;
use std::ops::{Add, RangeInclusive};

mod font;

/// A position on the paper from the origin, which is the bottom left corner of the plotting area. Its coordinates are
/// in units of 0.1 mm, the smallest step of the commands (CHIP, p. 32).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

impl Add for Point {
    type Output = Self;

    fn add(self, other: Self) -> Self {
        Self { x: self.x + other.x, y: self.y + other.y }
    }
}

impl Point {
    /// Returns the point at the given fraction of the way to another one.
    fn towards(self, end: Self, fraction: f64) -> Self {
        let coordinate =
            |start: i32, end: i32| start + (f64::from(end - start) * fraction).round() as i32;
        Self { x: coordinate(self.x, end.x), y: coordinate(self.y, end.y) }
    }
}

/// A straight line that the pen drew, or a dot if both ends are the same.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Stroke {
    pub start: Point,
    pub end: Point,
}

/// A movement of the pen, along a line or up or down.
#[derive(Debug)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
struct Operation {
    duration: Duration,
    time_left: Duration,
    /// The line that the pen follows, whose ends are the same if it goes up or down.
    line: Stroke,
    is_drawing: bool,
}

impl Operation {
    /// Returns where the pen is on its line.
    fn pen_position(&self) -> Point {
        let elapsed = self.duration - self.time_left;
        self.line.start.towards(self.line.end, elapsed as f64 / self.duration as f64)
    }
}

/// What the plotter does with the codes that it receives, which is selected at power-up.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub enum Mode {
    /// It carries out commands.
    #[default]
    Plotter,
    /// It writes the codes as text. The keys -X and +X select this mode while they are held at power-up (CHIP, p. 32).
    Printer,
}

/// The keys of the panel that move the pen: -X, +X, +Y and -Y.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub enum PositionKey {
    Left,
    Right,
    Up,
    Down,
}

/// The step that the plotter is at, in receiving a code, in carrying out a command or in waiting for the user.
#[derive(Debug, Default)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
enum Phase {
    /// It waits for a code or a key of the panel.
    #[default]
    Ready,
    /// It reads the code, for the given time.
    Reading(Duration),
    /// It acknowledges the code, for the given time.
    Acknowledging(Duration),
    /// It moves the pen for the command that the code ended, or by one step for a key of the panel.
    Moving,
    /// It waits for another sheet, after the last line in printer mode.
    WaitingForSheet,
}

/// What terminates a command and lights the ALARM lamp: a wrong code, a missing parameter, or a pen that would leave
/// the plotting area.
///
/// The plotter still carries out the next commands, and the lamp stays lit until H turns it off (プロッタ入門, frame 49).
/// Mikro+Kleincomputer writes that the plotter only reacts to H in the meantime (p. 12), whereas according to the
/// manual, a wrong code only terminates the current command (p. 151). Whether the pen goes on with the other points of
/// a command after it had to stop at the edge of the area is not known. It is taken not to.
struct Alarm;

/// The plotter, with its pen up at the origin when it is turned on. The origin is wherever the pen is at that time (m&p
/// COMPUTER, p. 43), which is taken to be the bottom left corner, where the user has to place it first.
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Wx4671 {
    mode: Mode,
    /// The levels of the data lines, and whether STROBE was active, when they were last sampled.
    data: u8,
    is_strobe_active: Option<bool>,
    /// The state of the flip-flop that drives BUSY.
    is_busy: bool,
    phase: Phase,
    /// The key of the panel that is held, if any.
    key: Option<PositionKey>,
    /// The command that is being received, or `None` after a wrong code, as the plotter ignores the rest of the command
    /// (プロッタ入門, frame 49). It also carries out a command once its memory is full (CHIP, pp. 31-32), but the size of
    /// this memory is not known, so that a command can have any length here.
    command: Option<Vec<u8>>,
    /// The last code that was read.
    last_code: u8,
    /// The movements of the pen that remain for the last command.
    operations: VecDeque<Operation>,
    /// The strokes drawn since the last call to [`Self::take_output`].
    drawn: Vec<Stroke>,
    /// Whether the ALARM lamp is lit, and whether it will be once the pen has stopped.
    is_alarm_lit: bool,
    is_alarm_pending: bool,

    /// Where the pen is after [`Self::operations`], and whether it is down.
    position: Point,
    is_pen_down: bool,
    is_dashed: bool,
    /// The length of the dashes and of the gaps between them, in units of 0.1 mm.
    dash_length: i32,
    /// The size of the characters and of the marks, from 0 to 15.
    size: i32,
    /// The direction of the characters, in quarters of a turn counterclockwise.
    rotation: i32,
    /// The number of lines written on the sheet in printer mode, and of characters on the current one.
    line_count: i32,
    column: i32,
}

impl Default for Wx4671 {
    fn default() -> Self {
        Self {
            mode: Mode::Plotter,
            data: 0,
            is_strobe_active: None,
            is_busy: false,
            phase: Phase::Ready,
            key: None,
            command: Some(vec![]),
            last_code: 0,
            operations: VecDeque::new(),
            drawn: vec![],
            is_alarm_lit: false,
            is_alarm_pending: false,
            position: Point::default(),
            is_pen_down: false,
            // Solid lines, and horizontal characters of size 3 (manual, pp. 149-150). 月刊マイコン gives size 4 (p. 229),
            // which is that of printer mode.
            is_dashed: false,
            size: 3,
            rotation: 0,
            // No document gives the initial length of the dashes. This is that of the MP1000 (MP2300 User's Manual,
            // p. 10-1).
            dash_length: 30,
            line_count: 0,
            column: 0,
        }
    }
}

impl Wx4671 {
    /// The number of units of [`Point`] per millimeter, and the size of the plotting area in these units, whose edges
    /// belong to it (月刊マイコン, list 1, p. 230).
    pub const UNITS_PER_MILLIMETER: i32 = 10;
    pub const WIDTH: i32 = 3600;
    pub const HEIGHT: i32 = 2600;

    /// The duration of the ACK pulse (Interface Age, figure 2, p. 59).
    const ACK_DURATION: Duration = 2 * MICROSECOND;
    /// The time that the plotter takes to read a code. No document gives it. This is an estimate from the durations of
    /// two programs, which leave 0.7 to 1.7 ms for each code once the time of the motors is subtracted, if the
    /// computers did not take much of it. The first one moves the pen by 0.1 mm in 10 ms (G. Victoria, pp. 64 and 123),
    /// and the second one, in machine language, plots 1000 points over 33 cm in about 25 s (S. Hellmann, dissertation,
    /// Erlangen, 1981, p. 107).
    const READ_DURATION: Duration = MILLISECOND;
    /// The time that a motor takes for 0.1 mm, at 50 mm/s (CHIP, p. 32). The speed is constant, unlike that of high-end
    /// plotters (プロッタ入門, frame 92), although a paper on the WX4671 mentions a function to accelerate and decelerate
    /// (電気学会電子計測研究会資料 EM, 1979, <https://dl.ndl.go.jp/pid/13077705>, frame 12).
    const STEP_DURATION: Duration = 2 * MILLISECOND;
    /// The time that the pen takes for 0.1 mm while a key of the panel is held, at about 20 mm/s (m&p COMPUTER, p. 43).
    const KEY_STEP_DURATION: Duration = 5 * MILLISECOND;
    /// The time that the pen takes to go up or down. No document gives it, but two durations leave 0.2 s for each
    /// movement, once the lines are drawn at the speed of the motors (プロッタ入門, frame 89):
    /// - About 1 s for an A of 2.8 mm.
    /// - About 3 min 50 s for the self-test, which m&p COMPUTER confirms with about 4 minutes (p. 43), whereas frame 48
    ///   of the book gives 2 min 50 s.
    ///
    /// Drawings that computers sent leave between less than 0.2 s (m&p COMPUTER, pp. 46-47) and 0.4 s (月刊マイコン, pp.
    /// 231 and 235), but how long the computers took is not known.
    const PEN_DURATION: Duration = 200 * MILLISECOND;

    /// The codes that end a command, whichever is used (CHIP, p. 31).
    const TERMINATORS: RangeInclusive<u8> = 0x00..=0x0D;
    /// The distance between the origins of two characters, which are 4 units wide and 7 high (manual, p. 150).
    const CHARACTER_PITCH: i32 = 7;
    /// How far the ticks of an axis go on each side, measured in the plot of CBM/PET News (p. 15) and in the drawing of
    /// the self-test.
    const TICK_LENGTH: i32 = 5;

    /// The number of characters in a line and of lines on a sheet in printer mode (CHIP, p. 32).
    const LINE_LENGTH: i32 = 97;
    const LINES: i32 = 26;

    /// Returns a plotter that is turned on in the given mode. In printer mode, the pen first goes to the place of the
    /// first character, and the characters are 3.5 mm high (プロッタ入門, frames 48 and 49). m&p COMPUTER gives size 3 and
    /// 2.1 mm (p. 46), which do not match.
    pub fn new(mode: Mode) -> Self {
        let mut plotter = Self { mode, ..Self::default() };
        if mode == Mode::Printer {
            plotter.size = 4;
            plotter.is_alarm_pending = plotter.travel_to_next_character().is_err();
            plotter.phase = Phase::Moving;
        }
        plotter
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// Lets time pass, then samples the lines DB0 to DB6 and STROBE, which is low during the strobe of the computer.
    /// The plotter reads the code after the end of the strobe, as its input is active high (Interface Age, figure 2, p.
    /// 59).
    pub fn advance(&mut self, duration: Duration, data: u8, is_strobe_active: bool) {
        self.operate(duration);

        // The rising edge of STROBE sets the flip-flop that drives BUSY, and has no effect while it is already set
        // (Interface Age, figure 3, p. 59).
        self.data = data & 0x7F;
        let was_strobe_active = self.is_strobe_active.replace(is_strobe_active);
        self.is_busy |= was_strobe_active == Some(true) && !is_strobe_active;
    }

    /// Returns whether BUSY is active, which it is from the rising edge of STROBE until the plotter reads the code
    /// (Interface Age, figure 2, p. 59).
    ///
    /// The plotter also acknowledges the code that ends a command before it moves the pen (プロッタ入門, frames 43 and
    /// 49). The computer can thus send the next code during the movement, but the plotter only reads it afterwards.
    /// It does not read codes while a key of the panel is held either. The book calls the plotter busy then (frame 32),
    /// although only STROBE can activate the signal.
    pub fn is_busy(&self) -> bool {
        self.is_busy
    }

    /// Returns whether the sheet is full in printer mode. The plotter goes on after the +Y key is pressed.
    pub fn is_waiting_for_sheet(&self) -> bool {
        matches!(self.phase, Phase::WaitingForSheet)
    }

    /// Returns whether ACK is active.
    pub fn is_acknowledging(&self) -> bool {
        matches!(self.phase, Phase::Acknowledging(_))
    }

    /// Returns whether the ALARM lamp is lit.
    pub fn is_alarm_lit(&self) -> bool {
        self.is_alarm_lit
    }

    /// Holds a key of the panel, or releases the one that is held.
    pub fn set_key(&mut self, key: Option<PositionKey>) {
        self.key = key;
    }

    /// Returns where the pen is.
    pub fn pen_position(&self) -> Point {
        self.operations.front().map_or(self.position, Operation::pen_position)
    }

    /// Returns the plotter without its cable. It stays turned on, but no longer knows the state of STROBE.
    pub(crate) fn unplugged(self) -> Self {
        Self { is_strobe_active: None, ..self }
    }

    /// Removes and returns the strokes drawn since the last call, in order.
    pub fn take_output(&mut self) -> Vec<Stroke> {
        std::mem::take(&mut self.drawn)
    }

    /// Returns what the pen has drawn of a stroke that is not complete.
    pub fn current_stroke(&self) -> Option<Stroke> {
        let operation = self.operations.front().filter(|operation| operation.is_drawing)?;
        Some(Stroke { end: operation.pen_position(), ..operation.line })
    }

    /// Lets the plotter work for the given time.
    fn operate(&mut self, mut duration: Duration) {
        loop {
            match &mut self.phase {
                // The keys are taken to only move the pen between two codes. They have no effect in printer mode, and
                // the plotter does not read codes while one is held (プロッタ入門, frame 32).
                Phase::Ready => match self.key {
                    Some(key) if self.mode == Mode::Plotter => {
                        self.phase = Phase::Moving;
                        self.step(key);
                    }
                    _ if self.is_busy => self.phase = Phase::Reading(Self::READ_DURATION),
                    _ => return,
                },
                Phase::Reading(time_left) | Phase::Acknowledging(time_left)
                    if *time_left > duration =>
                {
                    *time_left -= duration;
                    return;
                }
                Phase::Reading(time_left) => {
                    duration -= *time_left;
                    self.phase = Phase::Acknowledging(Self::ACK_DURATION);
                    self.is_busy = false;
                    self.is_alarm_pending = self.read(self.data).is_err();
                }
                Phase::Acknowledging(time_left) => {
                    duration -= *time_left;
                    self.phase = Phase::Moving;
                }
                Phase::Moving => match self.operations.front_mut() {
                    Some(operation) if operation.time_left > duration => {
                        operation.time_left -= duration;
                        return;
                    }
                    Some(operation) => {
                        duration -= operation.time_left;
                        self.drawn.extend(operation.is_drawing.then_some(operation.line));
                        self.operations.pop_front();
                    }
                    None => {
                        self.is_alarm_lit |= std::mem::take(&mut self.is_alarm_pending);
                        self.phase = match self.line_count {
                            Self::LINES => Phase::WaitingForSheet,
                            _ => Phase::Ready,
                        };
                    }
                },
                Phase::WaitingForSheet => {
                    if self.key != Some(PositionKey::Up) {
                        return;
                    }
                    self.line_count = 0;
                    self.phase = Phase::Ready;
                }
            }
        }
    }

    /// Moves the raised pen by one step in the direction of a key of the panel. The ALARM lamp lights if the pen would
    /// leave the plotting area (m&p COMPUTER, p. 43).
    fn step(&mut self, key: PositionKey) {
        self.set_pen(false);
        let (x, y) = match key {
            PositionKey::Left => (-1, 0),
            PositionKey::Right => (1, 0),
            PositionKey::Up => (0, 1),
            PositionKey::Down => (0, -1),
        };
        let end = Point {
            x: (self.position.x + x).clamp(0, Self::WIDTH),
            y: (self.position.y + y).clamp(0, Self::HEIGHT),
        };
        self.is_alarm_pending = end == self.position;
        self.add_operation(Self::KEY_STEP_DURATION, end, false);
    }

    /// Reads a code, and carries out the command that it ends. In printer mode, the plotter instead writes each
    /// character when it receives it (プロッタ入門, frames 43 and 48).
    fn read(&mut self, code: u8) -> Result<(), Alarm> {
        let last_code = std::mem::replace(&mut self.last_code, code);
        match (self.mode, Self::TERMINATORS.contains(&code)) {
            (Mode::Plotter, false) => {
                if let Some(command) = &mut self.command {
                    if !Self::accepts(command, code) {
                        self.command = None;
                        return Err(Alarm);
                    }
                    command.push(code);
                }
            }
            (Mode::Plotter, true) => {
                let command = self.command.replace(vec![]).unwrap_or_default();
                if let Some((letter, text)) = command.split_first() {
                    self.execute(*letter, text)?;
                }
            }
            (Mode::Printer, false) => self.write(code)?,
            // Each terminator moves the pen to the next line (CHIP, p. 32). A line feed after a carriage return is
            // taken not to, as listings would have a blank line after each line on computers that send both.
            (Mode::Printer, true) if (last_code, code) == (b'\r', b'\n') => {}
            (Mode::Printer, true) => {
                self.is_alarm_lit = false;
                self.line_count += 1;
                self.column = 0;
                self.travel_to_next_character()?;
            }
        }
        Ok(())
    }

    /// Writes a character in printer mode, and moves the pen to the place of the next one.
    ///
    /// A code without a character is replaced by an underline (manual, p. 151). If the line is full, the character is
    /// written over the last one. In both cases, the ALARM lamp lights until the next terminator (プロッタ入門, frame 89).
    fn write(&mut self, code: u8) -> Result<(), Alarm> {
        let is_line_full = self.column == Self::LINE_LENGTH;
        self.column -= i32::from(is_line_full);
        self.travel_to_next_character()?;
        self.column += 1;

        let character = font::character(code);
        self.print([character.unwrap_or(font::UNDERLINE)])?;
        if is_line_full || character.is_none() {
            Err(Alarm)
        } else {
            Ok(())
        }
    }

    /// Moves the pen to the place of the next character in printer mode, on the first line if the sheet is full.
    ///
    /// The first character is 20 mm from the left edge and 250 mm from the bottom one (プロッタ入門, frame 32), so that 97
    /// characters fill the width of the area. The distance between two lines is not given. It is taken to be 10 mm, as
    /// the last of the 26 lines is then on the bottom edge.
    fn travel_to_next_character(&mut self) -> Result<(), Alarm> {
        let x = 200 + self.column * Self::CHARACTER_PITCH * self.scale();
        let y = 2500 - self.line_count % Self::LINES * 100;
        self.travel_to(Point { x, y })
    }

    /// Returns whether a code can follow the given ones in a command. Apart from the text of P, what follows the letter
    /// is a series of numbers with commas in between (Interface Age, figure 6, p. 60).
    ///
    /// The numbers have up to 4 digits after their leading zeros. They can have a sign, but only I and R take negative
    /// ones. The plotter ignores the spaces around them, and also a decimal point, so that 150.0 is 1500 (プロッタ入門,
    /// frame 33).
    fn accepts(command: &[u8], code: u8) -> bool {
        let Some((letter, text)) = command.split_first() else {
            return b"DIMRLBXHSQPN".contains(&code);
        };
        let number = text.rsplit(|code| *code == b',').next().unwrap_or(text).trim_ascii_start();
        let digits = number.iter().filter(|code| code.is_ascii_digit());
        match code {
            _ if *letter == b'P' => true,
            b' ' | b'.' => true,
            _ if *letter == b'H' => false,
            b'0'..=b'9' => {
                let significant_digits = digits.skip_while(|digit| **digit == b'0').count();
                significant_digits < 4 && !number.ends_with(b" ")
            }
            b',' => digits.count() > 0,
            b'+' => number.is_empty(),
            b'-' => number.is_empty() && matches!(letter, b'I' | b'R'),
            _ => false,
        }
    }

    /// Carries out a command, given its letter and what follows it. The commands are in the manual (pp. 149-150), and
    /// what they do without parameters in 月刊マイコン (p. 229).
    fn execute(&mut self, letter: u8, text: &[u8]) -> Result<(), Alarm> {
        // The text of P cannot be empty (月刊マイコン, p. 229). P ignores codes without a character (manual, p. 150). The
        // manual also says that they light the ALARM lamp and terminate the current command (p. 151), which is taken to
        // concern the other commands.
        if letter == b'P' && !text.is_empty() {
            return self.print(text.iter().filter_map(|code| font::character(*code)));
        }

        // The format of the numbers was checked when they were received, but the last one can be missing.
        let text = String::from_utf8_lossy(text).replace('.', "");
        let parameters = if text.trim().is_empty() {
            vec![]
        } else {
            let numbers = text.split(',').map(|number| number.trim().parse::<i32>());
            numbers.collect::<Result<_, _>>().map_err(|_| Alarm)?
        };
        match (letter, &parameters[..]) {
            (b'D' | b'I' | b'M' | b'R', []) => self.follow(letter, &[0, 0])?,
            (b'D' | b'I' | b'M' | b'R', coordinates) => self.follow(letter, coordinates)?,
            (b'L', []) => self.is_dashed = true,
            (b'L', [line @ 0..=1]) => self.is_dashed = *line == 1,
            (b'B', [length @ 1..=127]) => self.dash_length = *length,
            (b'X', [axis @ 0..=1, interval, count]) => {
                self.draw_axis(*axis == 1, *interval, *count)?;
            }
            (b'H', []) => {
                self.is_alarm_lit = false;
                self.travel_to(Point::default())?;
            }
            (b'S', []) => self.size = 0,
            (b'S', [size @ 0..=15]) => self.size = *size,
            (b'Q', []) => self.rotation = 2,
            (b'Q', [rotation @ 0..=3]) => self.rotation = *rotation,
            (b'N', []) => self.draw_mark(2)?,
            (b'N', [mark @ 1..=6]) => self.draw_mark(*mark)?,
            // Other values do not light the ALARM lamp. N draws nothing from 7 on, but what B, S and Q do is not
            // specified (プロッタ入門, frame 49). They have no effect here.
            (b'L' | b'B' | b'S' | b'Q' | b'N', [_]) | (b'X', [_, _, _]) => {}
            _ => return Err(Alarm),
        }
        Ok(())
    }

    /// Goes through the given points: D and I draw lines, M and R move with the pen up, and the coordinates of I and R
    /// are relative to the previous point.
    fn follow(&mut self, letter: u8, coordinates: &[i32]) -> Result<(), Alarm> {
        for point in coordinates.chunks(2) {
            let [x, y] = *point else { return Err(Alarm) };
            let origin =
                if matches!(letter, b'I' | b'R') { self.position } else { Point::default() };
            let point = origin + Point { x, y };
            if matches!(letter, b'D' | b'I') {
                self.draw_line(point)?;
            } else {
                self.travel_to(point)?;
            }
        }
        Ok(())
    }

    /// Draws a line of the selected type from the pen to the given point, where the pen stays down.
    ///
    /// A line begins with a dash (manual, p. 150). Whether the dashes continue from one line of a curve to the next is
    /// not known, and they are taken not to. The end of a line is a dot if a dash would begin there, as in the drawing
    /// of the self-test.
    fn draw_line(&mut self, end: Point) -> Result<(), Alarm> {
        if !self.is_dashed {
            self.set_pen(true);
            return self.move_to(end);
        }

        let start = self.position;
        let length = f64::from(end.x - start.x).hypot(f64::from(end.y - start.y));
        let mut distance = 0.0;
        let mut is_dash = true;
        while distance <= length {
            self.set_pen(is_dash);
            distance += f64::from(self.dash_length);
            self.move_to(start.towards(end, distance.min(length) / length.max(1.0)))?;
            is_dash = !is_dash;
        }
        Ok(())
    }

    /// Draws an axis from the pen, which stays down at its end (manual, p. 149). The axis has the given number of
    /// intervals and a tick at both ends of each. The manual only mentions the tick after each interval, but the axes
    /// in CBM/PET News also begin with one (p. 15).
    fn draw_axis(&mut self, is_horizontal: bool, interval: i32, count: i32) -> Result<(), Alarm> {
        let start = self.position;
        // Returns the point at the given distances from the start, along the axis and across it.
        let locate = |along: i32, across: i32| {
            let (x, y) = if is_horizontal { (along, across) } else { (across, along) };
            start + Point { x, y }
        };
        self.set_pen(true);
        for index in 0..=count {
            let distance = index * interval;
            for offset in [0, Self::TICK_LENGTH, -Self::TICK_LENGTH, 0] {
                self.move_to(locate(distance, offset))?;
            }
        }
        Ok(())
    }

    /// Draws a mark around the pen, which ends at the center, from where the lines go on in the drawing of the
    /// self-test. It stays down there, as on the MP1000 (MP2300 User's Manual, p. 10-9), and a program for the WX4671
    /// raises it with R after each mark (月刊マイコン, p. 235).
    ///
    /// The size of the marks depends on S, but nothing says that their direction depends on Q (m&p COMPUTER, p. 46).
    fn draw_mark(&mut self, mark: i32) -> Result<(), Alarm> {
        let center = self.position;
        let scale = self.scale();
        self.set_pen(true);
        font::MARKS[mark as usize - 1]
            .iter()
            .try_for_each(|(x, y)| self.move_to(center + Point { x: scale * x, y: scale * y }))
    }

    /// Draws characters from the pen, which is at the bottom left corner of the first one, and ends where the next one
    /// would be.
    fn print(&mut self, characters: impl IntoIterator<Item = Shape>) -> Result<(), Alarm> {
        let origin = self.position;
        let scale = self.scale();
        let rotation = self.rotation;
        let locate = |x: i32, y: i32| {
            let (x, y) = (scale * x, scale * y);
            // The direction of writing turns counterclockwise (manual, p. 150). It also does in a plot of the MP1000
            // that was published with its program (Mikro+Kleincomputer 84-3, p. 12).
            let (x, y) = match rotation {
                0 => (x, y),
                1 => (-y, x),
                2 => (-x, -y),
                _ => (y, -x),
            };
            origin + Point { x, y }
        };
        let mut offset = 0;
        for shape in characters {
            self.draw_shape(shape, |x, y| locate(offset + x, y))?;
            offset += Self::CHARACTER_PITCH;
        }
        self.travel_to(locate(offset, 0))
    }

    /// Returns the length of a unit of the characters and of the marks (m&p COMPUTER, p. 45).
    fn scale(&self) -> i32 {
        self.size + 1
    }

    /// Draws a shape, given where its points are on the paper.
    fn draw_shape(
        &mut self,
        shape: Shape,
        locate: impl Fn(i32, i32) -> Point,
    ) -> Result<(), Alarm> {
        for points in shape {
            let mut points = points.iter().map(|(x, y)| locate(*x, *y));
            if let Some(start) = points.next() {
                self.travel_to(start)?;
            }
            self.set_pen(true);
            points.try_for_each(|point| self.move_to(point))?;
        }
        Ok(())
    }

    /// Raises the pen, then moves it to the given point.
    fn travel_to(&mut self, point: Point) -> Result<(), Alarm> {
        self.set_pen(false);
        self.move_to(point)
    }

    /// Lowers or raises the pen.
    fn set_pen(&mut self, is_down: bool) {
        if self.is_pen_down != is_down {
            self.is_pen_down = is_down;
            self.add_operation(Self::PEN_DURATION, self.position, false);
        }
    }

    /// Moves the pen in a straight line to the given point, or up to the edge of the plotting area if the point is
    /// outside, where the pen stops and the ALARM lamp lights (プロッタ入門, frames 30 and 49). Frame 49 only says that
    /// the axis concerned stops, so the other one might go on along the edge, which it does not do here.
    fn move_to(&mut self, point: Point) -> Result<(), Alarm> {
        let start = self.position;
        // Returns how far the pen can go for one axis, as a fraction of the way.
        let limit = |start: i32, end: i32, size: i32| {
            let edge = end.clamp(0, size);
            if edge == end {
                1.0
            } else {
                f64::from(edge - start) / f64::from(end - start)
            }
        };
        let fraction =
            limit(start.x, point.x, Self::WIDTH).min(limit(start.y, point.y, Self::HEIGHT));
        let end = start.towards(point, fraction);
        // Each axis has its own motor, and both turn at the same time.
        let steps = start.x.abs_diff(end.x).max(start.y.abs_diff(end.y));
        self.add_operation(Duration::from(steps) * Self::STEP_DURATION, end, self.is_pen_down);
        if self.position == point {
            Ok(())
        } else {
            Err(Alarm)
        }
    }

    /// Adds a movement of the pen in a straight line to the given point, after those that remain.
    fn add_operation(&mut self, duration: Duration, end: Point, is_drawing: bool) {
        let line = Stroke { start: self.position, end };
        self.operations.push_back(Operation { duration, time_left: duration, line, is_drawing });
        self.position = end;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::SECOND;

    /// The ends of a stroke, as coordinates.
    type Ends = [(i32, i32); 2];

    /// Sends the given codes, and returns how long the plotter worked on the last one.
    fn send(plotter: &mut Wx4671, codes: &[u8]) -> Duration {
        let mut duration = 0;
        for code in codes {
            plotter.advance(0, *code, true);
            plotter.advance(0, *code, false);
            duration = 0;
            while plotter.is_busy || !matches!(plotter.phase, Phase::Ready | Phase::WaitingForSheet)
            {
                // The movements of the pen do not need as much precision as the handshake.
                let is_moving = !plotter.operations.is_empty();
                let step = if is_moving { MILLISECOND } else { MICROSECOND };
                plotter.advance(step, *code, false);
                duration += step;
            }
        }
        duration
    }

    /// Sends a command to a plotter, and returns the strokes that it draws.
    fn draw_with(plotter: &mut Wx4671, command: &str) -> Vec<Ends> {
        send(plotter, command.as_bytes());
        send(plotter, b"\n");
        let ends = |stroke: &Stroke| [stroke.start, stroke.end].map(|point| (point.x, point.y));
        plotter.take_output().iter().map(ends).collect()
    }

    /// Sends commands to a new plotter, and returns the strokes that the last one draws.
    fn draw(commands: &[&str]) -> Vec<Ends> {
        let mut plotter = Wx4671::default();
        commands.iter().map(|command| draw_with(&mut plotter, command)).last().unwrap()
    }

    /// Returns the strokes that go through the given points.
    fn path(points: &[(i32, i32)]) -> Vec<Ends> {
        points.windows(2).map(|ends| [ends[0], ends[1]]).collect()
    }

    /// The rising edge of STROBE makes the plotter busy, until it reads the data lines and acknowledges the code.
    #[test]
    fn handshake() {
        let mut plotter = Wx4671::default();
        // The level that STROBE has when the plotter is connected is not an edge.
        plotter.advance(0, b'H', false);
        assert!(!plotter.is_busy());
        plotter.advance(0, b'H', true);
        assert!(!plotter.is_busy());

        plotter.advance(0, b'H', false);
        assert!(plotter.is_busy() && !plotter.is_acknowledging());
        plotter.advance(Wx4671::READ_DURATION - 1, b'D', true);
        assert!(plotter.is_busy() && plotter.command == Some(vec![]));
        plotter.advance(1, 0, true);
        assert!(!plotter.is_busy() && plotter.is_acknowledging());
        assert_eq!(Some(b"D".to_vec()), plotter.command);

        plotter.advance(Wx4671::ACK_DURATION - 1, 0, true);
        assert!(plotter.is_acknowledging());
        plotter.advance(1, 0, true);
        assert!(!plotter.is_busy() && !plotter.is_acknowledging());
    }

    /// An edge of STROBE is lost while the plotter is busy.
    #[test]
    fn strobe_while_busy() {
        let mut plotter = Wx4671::default();
        for is_strobe_active in [true, false, true, false] {
            plotter.advance(MICROSECOND, b'D', is_strobe_active);
        }
        plotter.advance(MILLISECOND, 0, false);
        assert!(!plotter.is_busy());
        assert_eq!(Some(b"D".to_vec()), plotter.command);
    }

    /// The plotter acknowledges the end of a command before the pen moves. It takes the next code during the movement,
    /// but only reads the data lines once the pen has stopped.
    #[test]
    fn strobe_during_movement() {
        let mut plotter = Wx4671::default();
        send(&mut plotter, b"D500,0");
        plotter.advance(0, b'\n', true);
        plotter.advance(0, b'\n', false);
        plotter.advance(Wx4671::READ_DURATION, b'\n', false);
        assert!(!plotter.is_busy() && plotter.is_acknowledging());
        assert_eq!(Point::default(), plotter.pen_position());

        plotter.advance(Wx4671::ACK_DURATION + Wx4671::PEN_DURATION, b'M', true);
        plotter.advance(0, b'M', false);
        plotter.advance(SECOND, b'H', false);
        assert!(plotter.is_busy() && plotter.command == Some(vec![]));
        assert_eq!(Point { x: 500, y: 0 }, plotter.pen_position());
        plotter.advance(Wx4671::READ_DURATION, b'D', false);
        assert!(!plotter.is_busy());
        assert_eq!(Some(b"H".to_vec()), plotter.command);
    }

    /// The movements of the pen for a command take the time to go down, and 1 s for 50 mm on the longest axis.
    #[test]
    fn durations() {
        let mut plotter = Wx4671::default();
        let expected = Wx4671::READ_DURATION + Wx4671::ACK_DURATION;
        assert!(send(&mut plotter, b"D500,300").abs_diff(expected) <= MICROSECOND);
        let expected = Wx4671::READ_DURATION + Wx4671::PEN_DURATION + SECOND;
        assert!(send(&mut plotter, b"\n").abs_diff(expected) <= MILLISECOND);

        // The pen is already down.
        send(&mut plotter, b"I0,-250");
        let expected = Wx4671::READ_DURATION + SECOND / 2;
        assert!(send(&mut plotter, b"\n").abs_diff(expected) <= MILLISECOND);
    }

    /// A stroke can be seen while the pen draws it, and is complete at its end.
    #[test]
    fn current_stroke() {
        let mut plotter = Wx4671::default();
        send(&mut plotter, b"D500,250");
        plotter.advance(0, b'\r', true);
        plotter.advance(0, b'\r', false);
        plotter.advance(Wx4671::READ_DURATION, b'\r', false);
        assert_eq!(None, plotter.current_stroke());

        plotter.advance(Wx4671::ACK_DURATION + Wx4671::PEN_DURATION, 0, false);
        let start = Point::default();
        assert_eq!(Some(Stroke { start, end: start }), plotter.current_stroke());
        plotter.advance(SECOND / 5, 0, false);
        let end = Point { x: 100, y: 50 };
        assert_eq!(Some(Stroke { start, end }), plotter.current_stroke());
        assert!(plotter.take_output().is_empty());

        plotter.advance(SECOND, 0, false);
        assert_eq!(None, plotter.current_stroke());
        assert_eq!(vec![Stroke { start, end: Point { x: 500, y: 250 } }], plotter.take_output());
    }

    /// Codes 00h to 0Dh end a command, and do nothing after another one.
    #[test]
    fn terminators() {
        for terminator in 0x00..=0x0D {
            let mut plotter = Wx4671::default();
            send(&mut plotter, b"D100,0");
            send(&mut plotter, &[terminator, b'\n']);
            assert_eq!(1, plotter.take_output().len());
            assert!(!plotter.is_alarm_lit());
        }

        let mut plotter = Wx4671::default();
        send(&mut plotter, b"D100,0\x0E\n");
        assert!(plotter.is_alarm_lit());
    }

    /// The eighth data line is not connected.
    #[test]
    fn seven_bits() {
        let mut plotter = Wx4671::default();
        send(&mut plotter, &b"D100,0\n".map(|code| code | 0x80));
        assert_eq!(1, plotter.take_output().len());
    }

    #[test]
    fn vectors() {
        assert_eq!(path(&[(0, 0), (100, 50)]), draw(&["D100,50"]));
        assert_eq!(path(&[(200, 300), (150, 420)]), draw(&["M200,300", "I-50,120"]));
        assert_eq!(path(&[(50, 420), (0, 0)]), draw(&["M200,300", "R-150,120", "D0,0"]));
        assert!(draw(&["M200,300"]).is_empty());

        let frame = path(&[(0, 0), (3600, 0), (3600, 2600), (0, 2600), (0, 0)]);
        assert_eq!(frame, draw(&["I3600,0,0,2600,-3600,0,0,-2600"]));
        assert_eq!(frame, draw(&["D 3600 , 0 , 3600 , 2600 , 0 , 2600 , 0 , 0 "]));
    }

    #[test]
    fn omitted_parameters() {
        assert_eq!(path(&[(100, 50), (0, 0)]), draw(&["M100,50", "D"]));
        assert_eq!(path(&[(0, 0), (100, 50)]), draw(&["M100,50", "M", "D100,50"]));
        // I lowers the pen, which leaves a dot, and R raises it.
        let mut plotter = Wx4671::default();
        assert_eq!(path(&[(0, 0), (0, 0)]), draw_with(&mut plotter, "I"));
        assert!(plotter.is_pen_down);
        assert!(draw_with(&mut plotter, "R").is_empty());
        assert!(!plotter.is_pen_down);

        assert_eq!(draw(&["L1", "D90,0"]), draw(&["L", "D90,0"]));
        assert_eq!(draw(&["S0", "PA"]), draw(&["S", "PA"]));
        assert_eq!(draw(&["M500,500", "Q2", "PA"]), draw(&["M500,500", "Q", "PA"]));
        assert_eq!(draw(&["M500,500", "N2"]), draw(&["M500,500", "N"]));
    }

    /// The dashes are as long as the gaps, along the line. A line that ends where a dash begins ends with a dot.
    #[test]
    fn dashed_lines() {
        let expected = vec![[(0, 0), (50, 0)], [(100, 0), (150, 0)], [(200, 0), (200, 0)]];
        assert_eq!(expected, draw(&["L1", "B50", "D200,0"]));
        let expected = vec![[(0, 0), (30, 40)], [(60, 80), (75, 100)]];
        assert_eq!(expected, draw(&["B50", "L1", "D75,100"]));
        assert_eq!(path(&[(0, 0), (200, 0)]), draw(&["L1", "B50", "L0", "D200,0"]));
    }

    #[test]
    fn axes() {
        let tick = |x| [(x, 200), (x, 205), (x, 195), (x, 200)];
        let horizontal = path(&[&[(100, 200)][..], &tick(100), &tick(250), &tick(400)].concat());
        assert_eq!(horizontal, draw(&["M100,200", "X1,150,2"]));
        let turned: Vec<_> = horizontal.iter().map(|ends| ends.map(|(x, y)| (y, x))).collect();
        assert_eq!(turned, draw(&["M200,100", "X0,150,2"]));
        assert_eq!(path(&[(400, 200), (0, 0)]), draw(&["M100,200", "X1,150,2", "D0,0"]));
    }

    /// The marks are centered on the pen, which returns there and stays down.
    #[test]
    fn marks() {
        assert_eq!(path(&[(500, 400), (500, 400)]), draw(&["M500,400", "N1"]));
        let triangle =
            path(&[(500, 400), (500, 420), (520, 390), (480, 390), (500, 420), (500, 400)]);
        assert_eq!(triangle, draw(&["M500,400", "S9", "N4"]));
        assert_eq!(triangle, draw(&["M500,400", "S9", "Q1", "N4"]));
        for mark in ["N1", "N2", "N3", "N4", "N5", "N6"] {
            let mut plotter = Wx4671::default();
            draw_with(&mut plotter, "M500,400");
            draw_with(&mut plotter, mark);
            assert!(plotter.is_pen_down);
            assert_eq!(path(&[(500, 400), (0, 0)]), draw_with(&mut plotter, "D0,0"));
        }
    }

    /// The characters have a size and a direction, and go on from one command to the next.
    #[test]
    fn characters() {
        // L is 4 units wide and 7 high, and the units are 0.4 mm long at power-up.
        assert_eq!(path(&[(500, 528), (500, 500), (516, 500)]), draw(&["M500,500", "PL"]));
        for (rotation, points) in [
            ("Q0", [(500, 514), (500, 500), (508, 500)]),
            ("Q1", [(486, 500), (500, 500), (500, 508)]),
            ("Q2", [(500, 486), (500, 500), (492, 500)]),
            ("Q3", [(514, 500), (500, 500), (500, 492)]),
        ] {
            assert_eq!(path(&points), draw(&["M500,500", "S1", rotation, "PL"]));
        }

        let whole = draw(&["M500,500", "PA B"]);
        let mut plotter = Wx4671::default();
        draw_with(&mut plotter, "M500,500");
        let parts = [draw_with(&mut plotter, "PA "), draw_with(&mut plotter, "PB")];
        assert_eq!(whole, parts.concat());
        assert_eq!(Point { x: 500 + 3 * 28, y: 500 }, plotter.position);
    }

    /// Every character has a shape, and they are all different.
    #[test]
    fn character_shapes() {
        let shapes: Vec<_> = (0x21..=0x7E).map(|code| font::character(code).unwrap()).collect();
        for (index, shape) in shapes.iter().enumerate() {
            assert!(!shape.is_empty() && shape.iter().all(|points| points.len() > 1));
            assert!(!shapes[..index].contains(shape));
        }
    }

    /// Numbers can have a sign, leading zeros and spaces around them. A decimal point is ignored.
    #[test]
    fn numbers() {
        for command in ["D+150,+20", "D 00150 , 0020 ", "D15.0,2.0", "D150., 20."] {
            assert_eq!(path(&[(0, 0), (150, 20)]), draw(&[command]), "{command}");
        }
        assert_eq!(path(&[(500, 500), (350, 520)]), draw(&["M500,500", "I-0150,+00020"]));
    }

    /// Values out of range have no effect, and do not light the ALARM lamp.
    #[test]
    fn values_out_of_range() {
        let (mut plotter, mut other) = (Wx4671::default(), Wx4671::default());
        for command in ["L2", "B0", "B128", "X2,100,1", "S16", "Q4", "N0", "N7"] {
            assert!(draw_with(&mut plotter, command).is_empty(), "{command}");
        }
        assert!(!plotter.is_alarm_lit());
        for command in ["PA", "D500,0", "L1", "D0,0"] {
            assert_eq!(draw_with(&mut other, command), draw_with(&mut plotter, command));
        }
    }

    /// The ALARM lamp lights as soon as the plotter reads a code that does not fit the format of the command, here the
    /// last one of each. It then ignores the rest of the command, but carries out the next one.
    #[test]
    fn wrong_codes() {
        let commands = [
            "A", " ", "d", "D:", "D,", "D-", "D+,", "I--", "D1 0", "D1-", "D12345", "D+012345",
            "I-12345", "H0", "S-", "X1,-", "D100,0H",
        ];
        for command in commands {
            let mut plotter = Wx4671::default();
            let (last, codes) = command.as_bytes().split_last().unwrap();
            send(&mut plotter, codes);
            assert!(!plotter.is_alarm_lit(), "{command}");
            send(&mut plotter, &[*last]);
            assert!(plotter.is_alarm_lit(), "{command}");
            assert!(draw_with(&mut plotter, "D100,0").is_empty(), "{command}");
            assert_eq!(1, draw_with(&mut plotter, "D100,0").len(), "{command}");
        }
    }

    /// The ALARM lamp lights at the terminator if parameters are missing.
    #[test]
    fn missing_parameters() {
        for command in ["B", "X", "X1,100", "P", "D100", "D100,", "I-", "S3,"] {
            let mut plotter = Wx4671::default();
            send(&mut plotter, command.as_bytes());
            assert!(!plotter.is_alarm_lit(), "{command}");
            assert!(draw_with(&mut plotter, "").is_empty(), "{command}");
            assert!(plotter.is_alarm_lit(), "{command}");
        }
    }

    /// The pen stops at the edge of the plotting area, and the ALARM lamp lights when it arrives there. The plotter
    /// then carries out the next command with the lamp lit, which only H turns off.
    #[test]
    fn off_scale() {
        let mut plotter = Wx4671::default();
        send(&mut plotter, b"M3400,2000\nI400,200,0,-100");
        plotter.advance(0, b'\n', true);
        plotter.advance(0, b'\n', false);
        plotter.advance(Wx4671::PEN_DURATION + SECOND / 5, b'\n', false);
        assert!(!plotter.is_alarm_lit());
        plotter.advance(SECOND, b'\n', false);
        assert!(plotter.is_alarm_lit());

        let strokes = path(&[(3400, 2000), (3600, 2100), (3500, 2000)]);
        assert_eq!(strokes, draw_with(&mut plotter, "D3500,2000"));
        assert!(plotter.is_alarm_lit());
        assert!(draw_with(&mut plotter, "H").is_empty());
        assert!(!plotter.is_alarm_lit());
        assert_eq!(path(&[(0, 0), (100, 0)]), draw_with(&mut plotter, "D100,0"));

        assert_eq!(path(&[(100, 100), (50, 0)]), draw(&["M100,100", "I-100,-200"]));
        assert_eq!(path(&[(0, 0), (0, 2600)]), draw(&["D0,2601"]));
    }

    /// The keys move the raised pen by 20 mm per second. They do not activate BUSY, which only STROBE does (Interface
    /// Age, figure 3, p. 59).
    #[test]
    fn position_keys() {
        let mut plotter = Wx4671::default();
        for (key, point) in [
            (PositionKey::Right, (200, 0)),
            (PositionKey::Up, (200, 200)),
            (PositionKey::Left, (0, 200)),
            (PositionKey::Down, (0, 0)),
        ] {
            plotter.set_key(Some(key));
            plotter.advance(SECOND - 1, 0, false);
            assert!(!plotter.is_busy());
            plotter.set_key(None);
            plotter.advance(SECOND, 0, false);
            assert_eq!(Point { x: point.0, y: point.1 }, plotter.pen_position());
        }

        draw_with(&mut plotter, "D100,0");
        plotter.set_key(Some(PositionKey::Up));
        plotter.advance(Wx4671::PEN_DURATION + SECOND - 1, 0, false);
        plotter.set_key(None);
        assert!(plotter.take_output().is_empty());
        assert_eq!(path(&[(100, 200), (100, 300)]), draw_with(&mut plotter, "I0,100"));
    }

    /// The plotter takes a code while a key is held, but only reads it after the key is released.
    #[test]
    fn strobe_while_positioning() {
        let mut plotter = Wx4671::default();
        send(&mut plotter, b"I100,0");
        plotter.set_key(Some(PositionKey::Right));
        plotter.advance(MILLISECOND, b'\n', true);
        plotter.advance(0, b'\n', false);
        plotter.advance(SECOND, b'\n', false);
        assert!(plotter.is_busy() && plotter.take_output().is_empty());

        plotter.set_key(None);
        plotter.advance(SECOND, b'\n', false);
        assert!(!plotter.is_busy());
        let stroke = Stroke { start: Point { x: 201, y: 0 }, end: Point { x: 301, y: 0 } };
        assert_eq!(vec![stroke], plotter.take_output());
    }

    /// A key does not move the pen past the edge, but lights the ALARM lamp. The keys still work while it is lit.
    #[test]
    fn position_key_at_edge() {
        for (start, inward, outward) in [
            ("M0,100", PositionKey::Right, PositionKey::Left),
            ("M3600,100", PositionKey::Left, PositionKey::Right),
            ("M100,2600", PositionKey::Down, PositionKey::Up),
            ("M100,0", PositionKey::Up, PositionKey::Down),
        ] {
            let mut plotter = Wx4671::default();
            draw_with(&mut plotter, start);
            let position = plotter.pen_position();
            for key in [outward, inward] {
                plotter.set_key(Some(key));
                plotter.advance(SECOND, 0, false);
                assert!(plotter.is_alarm_lit());
                assert_eq!(key == outward, plotter.pen_position() == position);
            }
            plotter.set_key(None);
            draw_with(&mut plotter, "H");
            assert!(!plotter.is_alarm_lit());
        }
    }

    /// The pen goes to the place of the first character when printer mode is selected, and to the next line, 10 mm
    /// lower, after each terminator but a line feed that follows a carriage return.
    #[test]
    fn printer_mode() {
        let mut plotter = Wx4671::new(Mode::Printer);
        assert_eq!(Point::default(), plotter.pen_position());
        plotter.advance(6 * SECOND, 0, false);
        assert_eq!(Point { x: 200, y: 2500 }, plotter.pen_position());

        // L is 2 mm wide and 3.5 mm high.
        let letter = |x, y| path(&[(x, y + 35), (x, y), (x + 20, y)]);
        let letters = [letter(200, 2500), letter(235, 2500)].concat();
        assert_eq!(letters, draw_with(&mut plotter, "LL\r"));
        assert_eq!(Point { x: 200, y: 2400 }, plotter.pen_position());
        assert_eq!(letter(270, 2400), draw_with(&mut plotter, "  L"));
        assert!(draw_with(&mut plotter, "\r\n\n\r").is_empty());
        assert_eq!(Point { x: 200, y: 2000 }, plotter.pen_position());
        assert!(!plotter.is_alarm_lit());
    }

    /// In printer mode, codes 0E to 1F are replaced by underlines with the ALARM lamp lit, until the next terminator. P
    /// ignores them. Code 7F is a space.
    #[test]
    fn codes_without_character() {
        let mut plotter = Wx4671::new(Mode::Printer);
        for (x, code) in [(200, 0x0E), (235, 0x1F)] {
            send(&mut plotter, &[code]);
            let (start, end) = (Point { x, y: 2495 }, Point { x: x + 20, y: 2495 });
            assert_eq!(vec![Stroke { start, end }], plotter.take_output());
            assert!(plotter.is_alarm_lit());
        }
        assert!(draw_with(&mut plotter, "\n\x7F").is_empty());
        assert!(!plotter.is_alarm_lit());

        let mut plotter = Wx4671::default();
        assert_eq!(draw(&["PA B"]), draw_with(&mut plotter, "PA\x0E\x7F\x1FB"));
        assert!(!plotter.is_alarm_lit());
    }

    /// Each character is written when it is received. After 97 characters, the next ones are written over the last one
    /// with the ALARM lamp lit, until the next terminator.
    #[test]
    fn full_line() {
        let mut plotter = Wx4671::new(Mode::Printer);
        send(&mut plotter, &[b' '; 96]);
        for is_alarm_lit in [false, true] {
            send(&mut plotter, b"L");
            let (start, end) = (Point { x: 3560, y: 2535 }, Point { x: 3560, y: 2500 });
            assert_eq!(Stroke { start, end }, plotter.take_output()[0]);
            assert_eq!(is_alarm_lit, plotter.is_alarm_lit());
        }
        send(&mut plotter, b"\n");
        assert!(!plotter.is_alarm_lit());
        assert_eq!(Point { x: 200, y: 2400 }, plotter.pen_position());
    }

    /// The plotter waits after line 26, with the pen at the place of the first character, until the user presses the +Y
    /// key.
    #[test]
    fn full_sheet() {
        let mut plotter = Wx4671::new(Mode::Printer);
        for _ in 0..25 {
            // These characters go the furthest to the left, above and under the others.
            draw_with(&mut plotter, "_{g");
            assert!(!plotter.is_alarm_lit());
        }
        // The last line is on the edge of the area, where the lower end of g does not fit.
        send(&mut plotter, b"gL");
        assert!(plotter.is_alarm_lit());
        let (start, end) = (Point { x: 235, y: 0 }, Point { x: 255, y: 0 });
        assert_eq!(Some(Stroke { start, end }), plotter.take_output().pop());
        send(&mut plotter, b"\n");
        assert!(plotter.is_waiting_for_sheet());
        assert_eq!(Point { x: 200, y: 2500 }, plotter.pen_position());

        plotter.advance(0, b'L', true);
        plotter.advance(0, b'L', false);
        plotter.set_key(Some(PositionKey::Down));
        plotter.advance(SECOND, b'L', false);
        assert!(plotter.is_waiting_for_sheet() && plotter.is_busy());
        plotter.set_key(Some(PositionKey::Up));
        plotter.advance(SECOND, b'L', false);
        assert!(!plotter.is_waiting_for_sheet() && !plotter.is_busy() && !plotter.is_alarm_lit());
        assert_eq!([(200, 2535), (200, 2500)], draw_with(&mut plotter, "")[0]);
    }

    /// A program moved the pen by 0.1 mm in 10 ms (G. Victoria, p. 123), and another one plotted 1000 points over 33 cm
    /// in about 25 s (S. Hellmann, p. 107).
    #[test]
    fn command_durations() {
        let mut plotter = Wx4671::default();
        let mut run = |commands: &str| -> Duration {
            commands.bytes().map(|code| send(&mut plotter, &[code])).sum()
        };
        assert!((5..15).contains(&(run("R1,0\n") / MILLISECOND)));
        let points = (1..=1000).map(|index| format!("D{},1000\n", index * 33 / 10));
        assert!((15..30).contains(&(run(&points.collect::<String>()) / SECOND)));
    }

    /// An A of 2.8 mm takes about 1 s (プロッタ入門, frame 89).
    #[test]
    fn character_duration() {
        let duration = send(&mut Wx4671::default(), b"PA\n");
        assert!(duration.abs_diff(SECOND) < SECOND / 20);
    }

    /// A drawing of m&p COMPUTER that took about 20 minutes (pp. 46-47): 35 groups of 16 squares inside each other,
    /// each one turned by 6 degrees from the previous one, and as large as it can be inside it.
    #[test]
    fn published_duration() {
        use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI, SQRT_2};
        const TURN: f64 = PI / 30.0;

        let mut plotter = Wx4671::default();
        let mut duration = 0;
        for group in 0..35 {
            let (x, y) = (300 + group / 5 * 500, 255 + group % 5 * 500);
            let turn = if group % 2 == 0 { TURN } else { -TURN };
            let mut radius = 250.0 * SQRT_2;
            for square in 0..16 {
                let direction = FRAC_PI_4 + f64::from(square) * turn;
                for corner in 0..5 {
                    let angle = direction + f64::from(corner) * FRAC_PI_2;
                    let letter = if corner == 0 { 'M' } else { 'D' };
                    let x = x + (radius * angle.cos()) as i32;
                    let y = y + (radius * angle.sin()) as i32;
                    for code in format!("{letter}{x},{y}\n").bytes() {
                        duration += send(&mut plotter, &[code]);
                    }
                }
                radius /= TURN.sin() + TURN.cos();
            }
        }
        assert_eq!(35 * 16 * 4, plotter.take_output().len());
        assert!((16..25).contains(&(duration / (60 * SECOND))));
    }
}
