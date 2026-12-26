//! An emulator of the NEC PC-8023, the dot matrix printer of the PC-8001 that prints its graphic characters and
//! images made of dots, and of the PC-8023A-C, its export model.
//!
//! It follows the manual of the latter (PC-8023A-C Dot Matrix Printer User's Manual, NEC, Computer History Museum
//! 102803203), whose pages are the ones given without a title. The Japanese model has the same codes and switches
//! (PC-Techknow 8000, System Soft, 1982, pp. 113-115). Other sources complete this manual or correct it:
//! - "Apple Users" is the PC-8023A-C User's Manual for Apple Users (1982), whose author tried the commands and shows
//!   what the printer made of them.
//! - "8510A" is the User's Manual of the C.Itoh 8510A (November 1982), a printer with the same mechanism and commands.
//! - The 8510S, 8510SR and 8510B are later models of the 8510A. Where the manuals are silent, the printer is taken to
//!   work as their firmware does (dumps on bitsavers, `pdf/citoh/printer/C.Itoh_TEC_8510`), since no dump of the
//!   PC-8023 or of the 8510A is known.
//!
//! The paper never runs out and the cover is never open (pp. 8-9). The self-test (pp. 15-16) and the signals that the
//! PC-8001 and its disk units do not use (pp. 53-58) are not emulated.

use crate::clock::{Duration, MICROSECOND, MILLISECOND, SECOND};
use std::collections::VecDeque;
use std::fmt;

mod font;

/// The models of the printer, which have the same mechanism and commands, and differ by their characters.
#[allow(non_camel_case_types, reason = "these are NEC's part numbers")]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub enum Model {
    /// The Japanese model. It prints the character set of the PC-8001, with katakana, and hiragana after ESC &.
    #[default]
    Pc8023,
    /// The model sold abroad. It has Greek letters and signs in place of the hiragana, and dashed lines in place of the
    /// kanji (p. 63).
    Pc8023A_C,
}

impl Model {
    pub const ALL: [Self; 2] = [Self::Pc8023, Self::Pc8023A_C];
}

impl fmt::Display for Model {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(match self {
            Self::Pc8023 => "PC-8023",
            Self::Pc8023A_C => "PC-8023A-C",
        })
    }
}

/// The countries that a printer can be set for, with switches SW1-1 to SW1-3 (p. 33; PC-Techknow 8000, p. 115).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub enum Country {
    #[default]
    Japan,
    UnitedStates,
    UnitedKingdom,
    Germany,
    Sweden,
}

impl Country {
    pub const ALL: [Self; 5] =
        [Self::Japan, Self::UnitedStates, Self::UnitedKingdom, Self::Germany, Self::Sweden];

    /// Returns the character that a code prints in place of that of ASCII, if it is another one (p. 64).
    ///
    /// The table does not have Japan, whose yen sign is in that of the 8510A (p. 55). The latter has the pound sign at
    /// 24h, but is the same for the other countries.
    pub fn character(self, code: u8) -> Option<char> {
        Some(match (self, code) {
            (Self::Japan, b'\\') => '¥',
            (Self::UnitedKingdom, b'#') => '£',
            (Self::Sweden, b'$') => '¤',
            (Self::Germany, b'@') => '§',
            (Self::Sweden, b'@') => 'É',
            (Self::Germany | Self::Sweden, b'[') => 'Ä',
            (Self::Germany | Self::Sweden, b'\\') => 'Ö',
            (Self::Germany, b']') => 'Ü',
            (Self::Sweden, b']') => 'Å',
            (Self::Sweden, b'^') => 'Ü',
            (Self::Sweden, b'`') => 'é',
            (Self::Germany | Self::Sweden, b'{') => 'ä',
            (Self::Germany | Self::Sweden, b'|') => 'ö',
            (Self::Germany, b'}') => 'ü',
            (Self::Sweden, b'}') => 'å',
            (Self::Germany, b'~') => 'ß',
            (Self::Sweden, b'~') => 'ü',
            _ => return None,
        })
    }
}

impl fmt::Display for Country {
    /// Writes the code of the country in the manual.
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(match self {
            Self::Japan => "JA",
            Self::UnitedStates => "US",
            Self::UnitedKingdom => "UK",
            Self::Germany => "GE",
            Self::Sweden => "SW",
        })
    }
}

/// The number of lines between the tops of two forms. At 6 lines per inch, a form is 11 or 12 inches long.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub enum FormLength {
    #[default]
    Lines66 = 66,
    Lines72 = 72,
}

/// What a printer is and how its switches are set. They are taken to have an effect only when the printer is turned on,
/// since the 8510S only reads them then and when it is reset. INPUT PRIME resets a printer (p. 55), but the PC-8001
/// only pulls up this line of its printer connector, which its schematic calls PRESET (p. 4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Configuration {
    pub model: Model,
    /// SW1-1 to SW1-3 (p. 33).
    pub country: Country,
    /// The length of the form until a format is loaded, and the greatest one that a format can have (p. 42): SW1-4
    /// (p. 34).
    pub form_length: FormLength,
    /// Whether DC1 selects the printer and DC3 deselects it: SW1-5 (p. 34).
    pub has_selection_codes: bool,
    /// Whether a full line that is printed without a print command is followed by a line feed: SW1-6 (p. 34).
    pub has_full_line_feed: bool,
    /// Whether LF (line feed), VT (vertical tab), FF (form feed) and US (unit separator) print the line that waits, as
    /// CR (carriage return) does: SW1-7 (p. 35).
    pub are_feeds_print_commands: bool,
    /// Whether CR is followed by a line feed: SW1-8 (p. 35).
    pub has_return_feed: bool,
    /// Whether the zero has a slash: SW2-1 (p. 35).
    pub has_slashed_zero: bool,
    /// The number of the printer, from 0 to 3, for programs that select one printer out of several: SW2-2 to SW2-4
    /// (p. 36). A printer without a number prints everything that it receives.
    pub device_number: Option<u8>,
    /// Whether the printer is in the proportional mode when it is turned on, instead of the pica pitch: SW2-5 (p. 37).
    pub is_initially_proportional: bool,
    /// Whether codes have 7 bits instead of 8: SW2-6 (p. 37).
    pub has_7_bit_codes: bool,
    /// Whether the printer is selected when it is turned on: SW2-7 (p. 37).
    pub is_initially_selected: bool,
}

impl Default for Configuration {
    fn default() -> Self {
        Model::default().into()
    }
}

impl From<Model> for Configuration {
    /// Returns the configuration of a new printer (pp. 33-37; PC-Techknow 8000, p. 115), but for SW2-7. NEC sets it so
    /// that SEL has to be pressed each time the printer is turned on. Here, the printer is ready once connected.
    fn from(model: Model) -> Self {
        let country = match model {
            Model::Pc8023 => Country::Japan,
            Model::Pc8023A_C => Country::UnitedStates,
        };
        Self {
            model,
            country,
            form_length: FormLength::Lines66,
            has_selection_codes: true,
            has_full_line_feed: true,
            are_feeds_print_commands: false,
            has_return_feed: false,
            has_slashed_zero: true,
            device_number: None,
            is_initially_proportional: false,
            has_7_bit_codes: false,
            is_initially_selected: true,
        }
    }
}

/// The scripts of the characters that codes A1h to DFh print.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub enum Script {
    Katakana,
    /// The hiragana of the PC-8023, which the codes of [`Pc8023::HIRAGANA`] print in place of the katakana.
    Hiragana,
    /// The Greek letters of the PC-8023A-C, with raised digits and other signs.
    Greek,
}

/// The characters that the codes print, which depend on the printer and on what ESC & selected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct CharacterSet {
    pub model: Model,
    pub country: Country,
    pub has_slashed_zero: bool,
    pub script: Script,
}

impl From<Configuration> for CharacterSet {
    /// Returns the character set that a printer has when it is turned on.
    ///
    /// The PC-8023A-C has katakana when it is set for Japan, like the 8510A (p. 54) and the 8510S. NEC's table for
    /// Japan has the Greek letters instead (p. 63), but also a backslash, where a PC-8023A-C that was set for Japan
    /// printed a yen sign (Apple Users, sample pages).
    ///
    /// What the PC-8023 prints for another country is not documented. It is given the katakana.
    fn from(configuration: Configuration) -> Self {
        let Configuration { model, country, has_slashed_zero, .. } = configuration;
        let script = match (model, country) {
            (Model::Pc8023, _) | (_, Country::Japan) => Script::Katakana,
            (Model::Pc8023A_C, _) => Script::Greek,
        };
        Self { model, country, has_slashed_zero, script }
    }
}

/// What a mark on the paper is made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub enum Shape {
    /// A character, by its 8-bit code (p. 63).
    Character(u8),
    /// A column of an image. Bit 0 is the top pin of the head, and bit 7 is the eighth one (p. 20).
    Dots(u8),
}

/// A character or a column of dots that the printer has put on the paper.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Mark {
    pub shape: Shape,
    /// The character set of the printer when it made the mark.
    pub character_set: CharacterSet,
    /// The distance from the left end of the line to the left of the mark, in [`Pc8023::UNITS_PER_INCH`].
    pub x: u32,
    /// The distance that the paper had advanced when the mark was made, in [`Pc8023::FEED_UNITS_PER_INCH`], which
    /// gives the position of the top pin. It is negative above the line where the paper was when the printer was
    /// turned on, which a reverse line feed can reach.
    pub y: i32,
    /// The distance between two columns of dots in the pitch of the mark, in [`Pc8023::UNITS_PER_INCH`].
    pub dot_width: u32,
    pub is_enlarged: bool,
    pub is_enhanced: bool,
    pub is_underlined: bool,
    /// Whether the character has the shape and the width of the proportional mode.
    pub is_proportional: bool,
}

impl Mark {
    /// The number of columns of dots in a character. The printer has 10, 12 and 17 characters per inch (p. 2) for
    /// 80, 96 and 136 dots (Apple Users, p. 11), which is 8 dots per character.
    const CHARACTER_COLUMNS: u32 = 8;
    /// The pin that underlines, which is the ninth one (p. 50).
    const UNDERLINE: u16 = 1 << 8;

    /// Returns the highest speed at which the head can make the mark, in [`Pc8023::UNITS_PER_INCH`] per second.
    ///
    /// NEC only gives that of the pica pitch. The others are taken to be in the same ratio to it as in the firmware of
    /// the 8510B (1D6Ah, 2259h).
    fn head_speed(&self) -> u64 {
        // The speeds of the 8510B for ordinary and for enhanced marks, in hundredths of an inch per second.
        let [ordinary, enhanced] = match self.dot_width {
            width if width == Pitch::Pica.dot_width() => [1200, 600],
            width if width == Pitch::Elite.dot_width() => [675, 300],
            _ => [600, 300],
        };
        Pc8023::HEAD_SPEED * if self.is_enhanced { enhanced } else { ordinary } / 1200
    }

    /// Returns the columns of dots of the mark, from left to right.
    fn columns(&self) -> std::borrow::Cow<'static, [u16]> {
        match self.shape {
            Shape::Character(code) if self.is_proportional => {
                font::proportional(self.character_set, code).into()
            }
            Shape::Character(code) => font::fixed(self.character_set, code).as_slice().into(),
            Shape::Dots(pins) => vec![u16::from(pins)].into(),
        }
    }

    /// Returns the width of the mark, in [`Pc8023::UNITS_PER_INCH`]. Enlarged characters are twice as wide (p. 2).
    pub fn width(&self) -> u32 {
        self.columns().len() as u32 * self.dot_width * (1 + u32::from(self.is_enlarged))
    }

    /// Returns the strikes of the head that make the mark, from left to right.
    ///
    /// The manuals do not tell where the dots of enlarged and enhanced characters go, so this follows prints in which
    /// single dots can be measured. Each column of an enlarged character is struck at two positions in a row, so its
    /// single dots are wider than they are high (Apple Users, p. 16, and PC-8201 活用の基礎, Gakken, 1983, p. 111,
    /// which a PC-8023-C printed). The enhanced mode prints each dot twice with a slight horizontal offset
    /// (Apple Users, p. 18), which makes vertical strokes wider by 0.47 of the distance between two columns there, and
    /// by 0.43 of it in the print sample of the 8510A (p. 62). The offset is taken to be half of that distance, and to
    /// the right, which the samples do not tell.
    pub fn strikes(&self) -> Vec<Strike> {
        let columns = self.columns();
        let repeats = 1 + usize::from(self.is_enlarged);
        let offsets = [0, self.dot_width / 2];
        let offsets = &offsets[..1 + usize::from(self.is_enhanced)];
        let underline = if self.is_underlined { Self::UNDERLINE } else { 0 };

        let mut strikes = vec![];
        let columns = columns.iter().flat_map(|column| std::iter::repeat_n(column, repeats));
        for (index, column) in (0..).zip(columns) {
            let (x, pins) = (self.x + index * self.dot_width, column | underline);
            let column = offsets.iter().map(|offset| Strike { x: x + offset, y: self.y, pins });
            strikes.extend(column.filter(|strike| strike.pins != 0));
        }
        strikes
    }
}

/// The pins that strike the paper at a position of the head.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Strike {
    /// The position of the head, in [`Pc8023::UNITS_PER_INCH`] from the left end of the line.
    pub x: u32,
    /// The position of the top pin, in [`Pc8023::FEED_UNITS_PER_INCH`].
    pub y: i32,
    /// The pins, from the top one in bit 0 to the ninth one in bit 8.
    pub pins: u16,
}

impl Strike {
    /// The distance between two pins, in [`Pc8023::FEED_UNITS_PER_INCH`]. A line spacing of 2/144 inch is that of
    /// one dot (p. 22).
    pub const PIN_SPACING: i32 = 2;
}

/// What moves in a printer, which only moves one thing at a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub enum Movement {
    /// The head, with its speed in [`Pc8023::UNITS_PER_INCH`] per second, which is negative to the left.
    Head(i64),
    Paper,
}

/// What a printer has made since its output was last taken.
#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Output {
    /// The time since the output was last taken.
    pub duration: Duration,
    /// The strikes, from the first to the last, with the time of each one since the output was last taken.
    pub strikes: Vec<(Duration, Strike)>,
    /// What moves from each given time on, or `None` where everything stops. A movement that had already begun when the
    /// output was last taken is at time 0.
    pub movements: Vec<(Duration, Option<Movement>)>,
    /// The marks that the head is done with, in the order in which it made them.
    pub marks: Vec<Mark>,
}

/// The sizes of characters, which are also those of the dots of an image (pp. 45-46).
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
enum Pitch {
    Pica,
    Elite,
    Condensed,
    Proportional,
}

impl Pitch {
    /// Returns the distance between two columns of dots, in [`Pc8023::UNITS_PER_INCH`]. A line has 640, 768, 1088
    /// and 1280 dots (Apple Users, p. 11; p. 45 for the last).
    fn dot_width(self) -> u32 {
        let dots_per_inch = match self {
            Self::Pica => 80,
            Self::Elite => 96,
            Self::Condensed => 136,
            Self::Proportional => 160,
        };
        Pc8023::UNITS_PER_INCH / dots_per_inch
    }
}

/// The characters that 7-bit codes print (pp. 64-65). 8-bit codes have them all, so this does not change what they
/// print (8510A, p. 54).
#[derive(Clone, Copy)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
enum CodeSet {
    Ascii,
    Graphics,
    /// Those of the [`Script`].
    Script,
}

/// What the printer expects after the bytes that begin a command of several bytes.
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
enum Command {
    None,
    Escape,
    /// The digits that are left of a decimal number, with the value of the previous ones.
    Number {
        parameter: Parameter,
        digits_left: u8,
        value: u32,
    },
    /// The given number of bytes of an image.
    Image(u32),
    /// The list of tab stops to set or to clear, with the number of digits of the current one received so far, and
    /// their value.
    Tabs {
        is_setting: bool,
        digits: u8,
        column: u32,
    },
    /// The lines of a format, with the bytes received so far.
    Format(Vec<u8>),
    /// The byte that tells how far US feeds the paper.
    Feed,
}

/// What the decimal number after ESC and a letter sets.
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
enum Parameter {
    /// The number of bytes of the image that follows ESC S and this number (p. 47).
    ImageLength,
    /// The line spacing in 1/144 inch, with ESC T (p. 48).
    LineSpacing,
    /// The left margin in characters, with ESC L (p. 51).
    Margin,
}

/// A movement of the head or of the paper, or a stop of the head, and what the head makes at the end of it.
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
struct Operation {
    duration: Duration,
    time_left: Duration,
    /// The positions of the head over the paper before and after the movement (see [`Pc8023::position`]).
    start: (u32, i32),
    end: (u32, i32),
    /// What moves, which is nothing if the head stands still or is already where it has to strike.
    movement: Option<Movement>,
    strike: Option<Strike>,
    /// The mark that is complete then.
    mark: Option<Mark>,
}

/// A PC-8023 or a PC-8023A-C. The former prints the character set of the PC-8001 from 8-bit codes.
///
/// It reads the data lines when DATA STROBE becomes active, then acknowledges the byte with a pulse on ACK. Its
/// INPUT BUSY signal, which is the one on the pin that the PC-8001 reads (p. 54), is active in between, from the
/// beginning of the strobe to that of ACK (p. 59). It is also active while the printer is not selected, and while it
/// has no room for more bytes.
///
/// The head strikes each column of dots of a [`Mark`] when it reaches it, in the direction of its movement.
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Pc8023 {
    configuration: Configuration,
    /// The last state of DATA STROBE, which is unknown until the printer is told about it once connected.
    is_strobe_active: Option<bool>,
    /// The time until the end of the ACK pulse, which only begins once [`Self::ACK_DURATION`] remains.
    ack_time_left: Duration,
    /// The time until the printer shows that its buffer is full.
    full_time_left: Duration,
    /// Whether the printer is selected, and whether it has stopped since it was deselected, because it is done or
    /// paused (see [`Self::press_select`]).
    is_selected: bool,
    is_stopped: bool,
    /// Whether the printer prints what it receives. If it has a number, it only does once a program selects it.
    is_addressed: bool,
    /// Whether the LF switch was pressed while the printer was selected, which pauses it as soon as it is deselected.
    is_line_feed_requested: bool,
    /// The bytes that were received and that the printer has yet to read.
    buffer: VecDeque<u8>,
    command: Command,

    pitch: Pitch,
    is_enlarged: bool,
    is_enhanced: bool,
    is_underlined: bool,
    character_set: CharacterSet,
    code_set: CodeSet,
    is_incremental: bool,
    /// The distance that a line feed moves the paper by, in [`Self::FEED_UNITS_PER_INCH`], and whether it does so
    /// backwards.
    line_spacing: u32,
    is_reverse: bool,
    /// The left margin and the tab stops, in [`Self::UNITS_PER_INCH`] from the left end of the line.
    margin: u32,
    tabs: Vec<u32>,
    /// The channels of each line of the form, from channel 1 in bit 0 to channel 6 in bit 5.
    format: Vec<u8>,
    /// The line spacing when the format was loaded, and the position of the paper then, which is the top of a form, in
    /// [`Self::FEED_UNITS_PER_INCH`].
    format_spacing: u32,
    form_top: i32,

    /// The marks of the line that has yet to be printed, and where the next one goes.
    line: Vec<Mark>,
    x: u32,
    /// The positions of the paper and of the head once all of [`Self::operations`] are done.
    y: i32,
    head: u32,
    operations: VecDeque<Operation>,
    output: Output,
}

impl Pc8023 {
    /// The unit of horizontal positions, in which the dots of every pitch are a whole number apart: 80, 96, 136 and
    /// 160 per inch.
    pub const UNITS_PER_INCH: u32 = 8160;
    /// The unit of vertical positions, which is that of the line spacing (p. 48).
    pub const FEED_UNITS_PER_INCH: u32 = 144;
    /// The length of a line, in [`Self::UNITS_PER_INCH`]: 80 characters at 10 per inch (p. 2).
    pub const LINE_WIDTH: u32 = 8 * Self::UNITS_PER_INCH;
    /// The default line spacing, 1/6 inch (p. 48).
    pub const LINE_SPACING: u32 = Self::FEED_UNITS_PER_INCH / 6;

    /// The delay between the beginning of the strobe and the ACK pulse. The manual gives it as 0.1 to 0.5 ms (p. 59),
    /// of which this is the middle.
    const ACK_DELAY: Duration = 300 * MICROSECOND;
    /// The duration of the ACK pulse (p. 56).
    const ACK_DURATION: Duration = 7 * MICROSECOND;
    /// The delay between the beginning of the strobe of a byte and the time when the printer shows that its buffer is
    /// full. The manual gives it as 0.2 to 1 ms (p. 59), of which this is the middle.
    const FULL_DELAY: Duration = 600 * MICROSECOND;
    /// The size of the buffer in bytes, from an advertisement of NEC for the PC-8023A (Popular Computing, July 1983,
    /// p. 162), since the manual does not give it. The 8510A only has 1 KB, or 3 KB as an option (pp. 19, 21).
    const BUFFER_SIZE: usize = 2048;
    /// The room that is left in the buffer when the printer shows that it is full, for the bytes that a computer still
    /// sends before it notices this. The manual does not give it, so this is that of the 8510S and the 8510SR (1E10h
    /// and 1DEBh).
    const BUFFER_RESERVE: usize = 29;

    /// The speed of the head in the pica pitch, in [`Self::UNITS_PER_INCH`] per second. The printer prints 100 ordinary
    /// characters per second (p. 1), which are 10 inches at 10 characters per inch.
    pub const HEAD_SPEED: u64 = 10 * Self::UNITS_PER_INCH as u64;
    /// How long the head stands still once it has printed a line, before the line feed.
    ///
    /// In a recording of a PC-8023-C that prints a listing (川俣晶, <https://www.youtube.com/watch?v=hvvIL08EoEs>), each
    /// line begins 0.35 s after the end of the previous one, plus the time that the head needs to go back over blank
    /// paper at [`Self::HEAD_SPEED`]. The line feed is taken to last 0.1 s of it. For lines of 80 characters, NEC gives
    /// 44 lines per minute (PC-6001A User's Guide, p. 87), which leaves 0.56 s per line. C.Itoh gives 63 at 120
    /// characters per second for the 8510A (p. 60), which leaves 0.29 s.
    ///
    /// The time that the head needs to stop and to turn in the incremental mode is not known, and is neglected.
    const HEAD_STOP_DURATION: Duration = 250 * MILLISECOND;
    /// The duration of a line feed of 1/6 inch, which the manual gives as 100 ms at most (p. 2).
    pub const LINE_FEED_DURATION: Duration = 100 * MILLISECOND;

    /// The number of tab stops that can be set (p. 49).
    const MAX_TABS: usize = 16;
    /// The channels of a line of the format, one per bit from channel 1: those of the top of the form and of its bottom
    /// (pp. 42-43), the one that VT feeds the paper to (p. 38), and all of them.
    const TOP: u8 = 0b01;
    const BOTTOM: u8 = 0b11;
    const VERTICAL_TAB_CHANNEL: u8 = 0b10;
    const CHANNELS: u8 = 0b11_1111;

    /// The codes that print hiragana once ESC & is received, which are those of the katakana of the same sounds.
    ///
    /// A program for the PC-6001 sends them to a PC-8023 after ESC &, and what it prints is shown (PC-Techknow 6000
    /// Vol. 1, pp. 123-124). The table of NEC's later printers with the same commands has hiragana for these codes,
    /// and the same signs as the katakana around them (201PL Reference Manual, p. 125).
    pub const HIRAGANA: std::ops::RangeInclusive<u8> = 0xA6..=0xDD;

    const BACKSPACE: u8 = 0x08;
    const TAB: u8 = 0x09;
    const LINE_FEED: u8 = 0x0A;
    const VERTICAL_TAB: u8 = 0x0B;
    const FORM_FEED: u8 = 0x0C;
    const CARRIAGE_RETURN: u8 = 0x0D;
    const SHIFT_OUT: u8 = 0x0E;
    const SHIFT_IN: u8 = 0x0F;
    const SELECT: u8 = 0x11;
    const ENLARGE: u8 = 0x12;
    const DESELECT: u8 = 0x13;
    const SHRINK: u8 = 0x14;
    const CANCEL: u8 = 0x18;
    const ESCAPE: u8 = 0x1B;
    const FORMAT_START: u8 = 0x1D;
    const FORMAT_END: u8 = 0x1E;
    const FEED: u8 = 0x1F;

    /// Returns a printer that was just turned on.
    pub fn new(configuration: Configuration) -> Self {
        let mut printer = Self {
            configuration,
            is_strobe_active: None,
            ack_time_left: 0,
            full_time_left: 0,
            is_selected: false,
            is_stopped: true,
            is_addressed: configuration.device_number.is_none(),
            is_line_feed_requested: false,
            buffer: VecDeque::new(),
            command: Command::None,
            pitch: if configuration.is_initially_proportional {
                Pitch::Proportional
            } else {
                Pitch::Pica
            },
            is_enlarged: false,
            is_enhanced: false,
            is_underlined: false,
            character_set: configuration.into(),
            code_set: CodeSet::Ascii,
            is_incremental: false,
            line_spacing: Self::LINE_SPACING,
            is_reverse: false,
            margin: 0,
            tabs: vec![],
            format: Self::default_format(configuration.form_length),
            format_spacing: Self::LINE_SPACING,
            form_top: 0,
            line: vec![],
            x: 0,
            y: 0,
            head: 0,
            operations: VecDeque::new(),
            output: Output::default(),
        };
        if configuration.is_initially_selected {
            printer.press_select();
        }
        printer
    }

    /// Returns the format that the printer has until one is loaded: channel 2 every 6 lines from the top of the
    /// form (p. 42).
    fn default_format(length: FormLength) -> Vec<u8> {
        let line = |index| match index {
            0 => Self::TOP,
            _ if index % 6 == 0 => Self::VERTICAL_TAB_CHANNEL,
            _ => 0,
        };
        (0..length as usize).map(line).collect()
    }

    /// Returns the printer without its cable. It stays turned on, but no longer knows the state of DATA STROBE.
    ///
    /// The latch that drives this signal on the PC-8001 has an unknown state from the time when the machine is turned
    /// off until a program writes to it (schematic, p. 4). The level that the printer finds once it is connected again
    /// is not taken for the beginning of a strobe.
    pub(crate) fn unplugged(self) -> Self {
        Self { is_strobe_active: None, ..self }
    }

    /// Presses the SEL switch, which selects the printer or deselects it (p. 57). The printer sends an ACK pulse
    /// when it becomes selected (p. 55).
    ///
    /// The switches are taken to work as on the 8510S and the 8510SR. SEL toggles a flip-flop (schematic of the
    /// M-8510CP, Howard W. Sams Photofact, p. 9), and the firmware reads it and the LF and TOF switches at any time:
    /// - A deselected printer stops receiving data at once, but goes on printing what it has received, until it is
    ///   done or until an LF request pauses it (routine 1D7Ch of the 8510S). It also prints the line that waits for a
    ///   print command, and its head stops at the end of it (p. 52). The press that pauses it does not feed the paper.
    ///   This is how both manuals stop the printing "temporarily": NEC's has LF pressed after SEL (p. 8), and C.Itoh's
    ///   has SEL pressed while LF is held (8510A, p. 14). The printer first finishes the line that it is printing
    ///   (C.Itoh 1550S/SC EP Users Manual, p. 18).
    /// - Once the printer is done or paused, LF feeds a line and TOF feeds the paper to the top of the next form, as
    ///   the codes LF and FF do (p. 8). Requests that come earlier are dropped then, but for the one that pauses.
    /// - SEL makes the printer go on printing and receiving.
    pub fn press_select(&mut self) {
        self.is_selected = !self.is_selected;
        if self.is_selected {
            self.ack_time_left = Self::ACK_DURATION;
            self.is_stopped = false;
        } else {
            self.is_stopped = std::mem::take(&mut self.is_line_feed_requested);
        }
    }

    /// Presses the LF switch (see [`Self::press_select`]).
    pub fn press_line_feed(&mut self) {
        if self.is_stopped {
            self.feed_lines(1);
        } else if self.is_selected {
            self.is_line_feed_requested = true;
        } else {
            self.is_stopped = true;
        }
    }

    /// Presses the TOF switch (see [`Self::press_select`]).
    pub fn press_top_of_form(&mut self) {
        if self.is_stopped {
            self.feed_to_top();
        }
    }

    pub fn configuration(&self) -> Configuration {
        self.configuration
    }

    /// Returns whether the printer is selected, which its SEL lamp shows.
    pub fn is_selected(&self) -> bool {
        self.is_selected
    }

    /// Lets time pass, then samples the data lines and DATA STROBE.
    pub fn advance(&mut self, duration: Duration, data: u8, is_strobe_active: bool) {
        self.ack_time_left = self.ack_time_left.saturating_sub(duration);
        self.full_time_left = self.full_time_left.saturating_sub(duration);
        // The mechanism is only run when it has something to do, since this is called on every clock edge. A deselected
        // printer may still have a line to print until it stops.
        let is_idle = self.operations.is_empty()
            && self.buffer.is_empty()
            && (self.is_selected || self.is_stopped);
        if is_idle {
            self.output.duration += duration;
        } else {
            self.operate(duration);
        }

        let was_strobe_active = self.is_strobe_active.replace(is_strobe_active);
        if was_strobe_active == Some(false) && is_strobe_active {
            // A printer that is not selected only accepts the code that selects it (p. 56). A byte that is sent before
            // the ACK pulse of the previous one is lost, as is one that has no room in the buffer.
            let is_select =
                self.code(data) == Self::SELECT && self.configuration.has_selection_codes;
            let is_ready = self.is_selected && self.ack_time_left <= Self::ACK_DURATION;
            if !self.is_selected && is_select {
                self.press_select();
            } else if is_ready && self.buffer.len() < Self::BUFFER_SIZE {
                self.buffer.push_back(data);
                self.ack_time_left = Self::ACK_DELAY + Self::ACK_DURATION;
                if self.buffer.len() == Self::BUFFER_SIZE - Self::BUFFER_RESERVE {
                    self.full_time_left = Self::FULL_DELAY;
                }
            }
            // The printer can read a new byte right away.
            self.operate(0);
        }
    }

    /// Returns whether INPUT BUSY is active, which means that the printer cannot receive a byte.
    ///
    /// The printer is busy from the strobe to the beginning of ACK. Once its buffer is full, it stops being busy
    /// then as for any byte, and becomes busy again a little later, until there is room (p. 59). It takes up to 100 ns
    /// to raise the signal once the strobe is active, which is neglected.
    pub fn is_busy(&self) -> bool {
        let is_full = self.buffer.len() >= Self::BUFFER_SIZE - Self::BUFFER_RESERVE
            && self.full_time_left == 0;
        self.is_strobe_active == Some(true)
            || self.ack_time_left > Self::ACK_DURATION
            || !self.is_selected
            || is_full
    }

    /// Returns whether ACK is active.
    pub fn is_acknowledging(&self) -> bool {
        (1..=Self::ACK_DURATION).contains(&self.ack_time_left)
    }

    /// Returns the position of the head from the left end of the line, in [`Self::UNITS_PER_INCH`], and that of the
    /// paper, in [`Self::FEED_UNITS_PER_INCH`]. They are those that a [`Strike`] would have.
    pub fn position(&self) -> (u32, i32) {
        let Some(operation) = self.operations.front() else { return (self.head, self.y) };
        let (start, end) = (operation.start, operation.end);
        let left = operation.time_left as f64 / operation.duration.max(1) as f64;
        let between = |start: f64, end: f64| end + (start - end) * left;
        let x = between(start.0.into(), end.0.into());
        let y = between(start.1.into(), end.1.into());
        (x.round() as u32, y.round() as i32)
    }

    /// Returns what the printer has made since its output was last taken.
    pub fn output(&self) -> &Output {
        &self.output
    }

    /// Removes and returns what the printer has made since the last call.
    pub fn take_output(&mut self) -> Output {
        let output = std::mem::take(&mut self.output);
        if let Some((_, movement @ Some(_))) = output.movements.last() {
            self.output.movements.push((0, *movement));
        }
        output
    }

    /// Notes what moves from the given time before the end of the output.
    fn set_movement(&mut self, movement: Option<Movement>, time_left: Duration) {
        let last_movement = self.output.movements.last().and_then(|(_, movement)| *movement);
        if movement != last_movement {
            self.output.movements.push((self.output.duration - time_left, movement));
        }
    }

    /// Runs the mechanism for the given time. The printer is taken to read its buffer once the mechanism is done. The
    /// 8510S already prepares the next lines while it prints, so its buffer has room again earlier.
    fn operate(&mut self, mut duration: Duration) {
        self.output.duration += duration;
        loop {
            while let Some(operation) = self.operations.front() {
                if operation.duration > 0 {
                    self.set_movement(operation.movement, duration);
                }
                let operation = &mut self.operations[0];
                if operation.time_left > duration {
                    operation.time_left -= duration;
                    return;
                }
                duration -= operation.time_left;
                let time = self.output.duration - duration;
                self.output.strikes.extend(operation.strike.map(|strike| (time, strike)));
                self.output.marks.extend(operation.mark);
                self.operations.pop_front();
            }

            if self.is_stopped {
                break;
            } else if let Some(byte) = self.buffer.pop_front() {
                self.read(byte);
            } else if !self.is_selected && !self.line.is_empty() {
                self.print_line();
            } else {
                self.is_stopped = !self.is_selected;
                break;
            }
        }
        self.set_movement(None, duration);
    }

    /// Returns the code that a byte holds, without its eighth bit if codes have 7.
    fn code(&self, byte: u8) -> u8 {
        if self.configuration.has_7_bit_codes {
            byte & 0x7F
        } else {
            byte
        }
    }

    /// Reads a byte from the buffer. The eighth bit of the columns of an image counts even if codes have 7 (Apple
    /// Users, p. 12).
    fn read(&mut self, byte: u8) {
        let byte = match (&self.command, self.code(byte)) {
            (Command::Image(_), _) => byte,
            // The manuals do not say what bytes other than digits do in the numbers of commands. On the 8510S, 8510SR
            // and 8510B, a space counts as a zero, and the others end the command.
            (Command::Number { .. } | Command::Tabs { .. }, b' ') => b'0',
            (_, code) => code,
        };
        match std::mem::replace(&mut self.command, Command::None) {
            Command::None => self.read_code(byte),
            Command::Escape => self.read_escape(byte),
            Command::Number { parameter, digits_left, value } => {
                let value = byte.is_ascii_digit().then(|| value * 10 + u32::from(byte - b'0'));
                match value {
                    Some(value) if digits_left > 1 => {
                        let digits_left = digits_left - 1;
                        self.command = Command::Number { parameter, digits_left, value };
                    }
                    _ => self.set_parameter(parameter, value),
                }
            }
            Command::Image(count) => {
                self.print(Shape::Dots(byte));
                if count > 1 {
                    self.command = Command::Image(count - 1);
                }
            }
            Command::Tabs { is_setting, digits, column } => {
                self.read_tabs(byte, is_setting, digits, column);
            }
            Command::Format(bytes) => self.read_format(byte, bytes),
            Command::Feed => self.read_feed(|printer| printer.feed_by_command(byte)),
        }
    }

    /// Reads a byte that is not part of a command: a character or a function code (pp. 38-42).
    fn read_code(&mut self, byte: u8) {
        let is_japanese_7_bit =
            self.configuration.has_7_bit_codes && self.configuration.country == Country::Japan;
        match byte {
            _ if !self.is_addressed && !matches!(byte, Self::ESCAPE | Self::DESELECT) => {}
            // The carriage return is the print command.
            Self::CARRIAGE_RETURN => {
                self.print_line();
                self.x = self.margin;
                // In the incremental mode, the head itself returns.
                if self.is_incremental {
                    self.move_head(self.margin, Self::HEAD_SPEED);
                }
                // This code also works without print data (p. 38), so it is taken to feed the paper then too, as on the
                // 8510S.
                if self.configuration.has_return_feed {
                    self.feed_lines(1);
                }
            }
            Self::LINE_FEED => self.read_feed(|printer| printer.feed_lines(1)),
            Self::VERTICAL_TAB => {
                self.read_feed(|printer| printer.feed_to_channel(Self::VERTICAL_TAB_CHANNEL))
            }
            Self::FORM_FEED => self.read_feed(Self::feed_to_top),
            // The cancel code only exists where a line waits to be printed. It returns to the margin here, while the
            // 8510S goes back to where the line began, which differs after DC3, after the incremental mode, or if the
            // margin has changed since.
            Self::CANCEL if !self.is_incremental => {
                self.line.clear();
                self.x = self.margin;
            }
            // In the 7-bit codes of Japan, SO and SI select the katakana and ASCII, and DC2 and DC4 take their place
            // for enlarged characters. The manual has SO and SI change the width as well (pp. 39-40), but they don't in
            // a page that a PC-8023A-C printed (Apple Users, p. 10), nor on the 8510S.
            Self::SHIFT_OUT if is_japanese_7_bit => self.select_characters(CodeSet::Script),
            Self::SHIFT_IN if is_japanese_7_bit => self.select_characters(CodeSet::Ascii),
            Self::ENLARGE if is_japanese_7_bit => self.is_enlarged = true,
            Self::SHRINK if is_japanese_7_bit => self.is_enlarged = false,
            Self::SHIFT_OUT => self.is_enlarged = true,
            Self::SHIFT_IN => self.is_enlarged = false,
            // Once deselected, the printer only accepts the code that selects it (p. 56). As on the 8510S, 8510SR and
            // 8510B, this also applies to the bytes that it already has.
            Self::DESELECT if self.configuration.has_selection_codes => {
                if self.is_selected {
                    self.press_select();
                }
                while let Some(byte) = self.buffer.pop_front() {
                    if self.code(byte) == Self::SELECT {
                        return self.press_select();
                    }
                }
            }
            // The backspace only exists in the incremental mode, and does nothing at the home position.
            Self::BACKSPACE if self.is_incremental => {
                let width = self.mark(Shape::Character(b' ')).width();
                if self.x >= self.margin + width {
                    self.x -= width;
                }
            }
            Self::TAB => {
                if let Some(stop) = self.tabs.iter().copied().filter(|stop| *stop > self.x).min() {
                    self.x = stop;
                }
            }
            Self::ESCAPE => self.command = Command::Escape,
            Self::FORMAT_START => self.command = Command::Format(vec![]),
            Self::FEED => self.command = Command::Feed,
            0x20.. => self.print(Shape::Character(self.character_code(byte))),
            // The other codes do nothing.
            _ => {}
        }
    }

    /// Selects the set that 7-bit codes print. This also ends the effect of ESC & on 8-bit codes, which then print the
    /// script of the configuration again.
    fn select_characters(&mut self, code_set: CodeSet) {
        self.character_set = self.configuration.into();
        self.code_set = code_set;
    }

    /// Returns the 8-bit code of the character that a code prints.
    ///
    /// For the graphic characters and the Greek letters, the manual only has the 7-bit codes from 20h to 5Fh (p. 65).
    /// On a page that a PC-8023A-C printed, those from 60h to 7Eh still print ASCII when the graphic characters are
    /// selected, but the last graphic characters when the Greek letters or the katakana are (Apple Users, p. 10).
    fn character_code(&self, code: u8) -> u8 {
        match (self.code_set, code) {
            _ if !self.configuration.has_7_bit_codes => code,
            (CodeSet::Graphics, 0x20..=0x3F) => code - 0x20 + 0x80,
            (CodeSet::Graphics, 0x40..=0x5F) => code - 0x40 + 0xE0,
            (CodeSet::Script, _) => code + 0x80,
            _ => code,
        }
    }

    /// Reads a code that feeds the paper: LF (line feed), VT (vertical tab), FF (form feed) or US (unit separator).
    ///
    /// In the logical-seeking mode, a switch makes these codes print the line first (pp. 38-39). NEC's manual does not
    /// name US among them, but that of the 8510A does (p. 43).
    ///
    /// Otherwise, they are ignored while a line waits for its print command, according to Apple Users for FF (p. 34),
    /// to the manual of the 8510A for VT, FF and US (pp. 41-43), and to the firmware of the 8510S for LF.
    fn read_feed(&mut self, feed: impl FnOnce(&mut Self)) {
        if self.configuration.are_feeds_print_commands && !self.is_incremental {
            self.print_line();
            self.x = self.margin;
        }
        if self.line.is_empty() {
            feed(self);
        }
    }

    /// Reads the byte that follows ESC (pp. 45-51).
    ///
    /// ESC a to ESC d select the printer with the number 0 to 3, and ESC ` ends the selection of every printer (pp.
    /// 50-51). Until its number is selected, a printer that has one receives data without printing them (Apple Users,
    /// p. 32), so it stays ready, although NEC's manual calls this the deselected state (p. 51). As on the 8510S, it
    /// then only reads these codes and DC3, and keeps the line that waits.
    fn read_escape(&mut self, byte: u8) {
        let number = |parameter, digits_left| Command::Number { parameter, digits_left, value: 0 };
        match byte {
            b'`' if self.configuration.device_number.is_some() => self.is_addressed = false,
            b'a'..=b'd' if self.configuration.device_number == Some(byte - b'a') => {
                self.is_addressed = true;
            }
            _ if !self.is_addressed => {}
            b'N' => self.pitch = Pitch::Pica,
            b'E' => self.pitch = Pitch::Elite,
            b'Q' => self.pitch = Pitch::Condensed,
            b'P' => self.pitch = Pitch::Proportional,
            // Spaces of 1 to 6 dots, which only exist in the proportional mode.
            1..=6 if self.pitch == Pitch::Proportional => {
                let width = u32::from(byte) * self.pitch.dot_width();
                self.x = (self.x + width).min(Self::LINE_WIDTH);
            }
            // The character sets, each of which ends the others (p. 46). The hiragana are those of the Japanese model
            // (PC-Techknow 8000, p. 113).
            b'$' => self.select_characters(CodeSet::Ascii),
            b'#' => self.select_characters(CodeSet::Graphics),
            b'&' => {
                self.select_characters(CodeSet::Script);
                self.character_set.script = match self.configuration.model {
                    Model::Pc8023 => Script::Hiragana,
                    Model::Pc8023A_C => Script::Greek,
                }
            }
            b'!' => self.is_enhanced = true,
            b'"' => self.is_enhanced = false,
            b'X' => self.is_underlined = true,
            b'Y' => self.is_underlined = false,
            b'[' => {
                self.print_line();
                self.is_incremental = true;
            }
            b']' => self.is_incremental = false,
            b'A' => self.line_spacing = Self::LINE_SPACING,
            b'B' => self.line_spacing = Self::FEED_UNITS_PER_INCH / 8,
            b'f' => self.is_reverse = false,
            b'r' => self.is_reverse = true,
            b'2' => self.tabs.clear(),
            b'S' => self.command = number(Parameter::ImageLength, 4),
            b'T' => self.command = number(Parameter::LineSpacing, 2),
            b'L' => self.command = number(Parameter::Margin, 3),
            b'(' => {
                self.tabs.clear();
                self.command = Command::Tabs { is_setting: true, digits: 0, column: 0 };
            }
            b')' => self.command = Command::Tabs { is_setting: false, digits: 0, column: 0 },
            // The other codes do nothing.
            _ => {}
        }
    }

    /// Sets a parameter to the number that a command has for it, which is `None` if it is invalid.
    fn set_parameter(&mut self, parameter: Parameter, value: Option<u32>) {
        match (parameter, value) {
            (Parameter::ImageLength, Some(value @ 1..)) => self.command = Command::Image(value),
            (Parameter::LineSpacing, Some(value)) => self.line_spacing = value,
            (Parameter::ImageLength | Parameter::LineSpacing, _) => {}
            // The 8510S, 8510SR and 8510B take an invalid margin, or one that leaves no room on the line, as 0.
            (Parameter::Margin, value) => {
                let margin = value.unwrap_or(0) * self.character_width();
                let is_line_start = self.line.is_empty() && self.x == self.margin;
                self.margin = if margin < Self::LINE_WIDTH { margin } else { 0 };
                // On these models, the position stays the same within a line, even if nothing waits to be printed.
                if is_line_start {
                    self.x = self.margin;
                }
            }
        }
    }

    /// Reads a byte of a list of tab stops: numbers of 3 digits with commas in between and a period at the end
    /// (pp. 49-50). A stop is the number of a column, the first of which is 1 (Apple Users, p. 23). Any error clears
    /// every stop.
    ///
    /// The rest follows the firmware of the 8510S, 8510SR and 8510B: the columns are counted from the left margin,
    /// ESC ( clears the previous stops, the new ones have to be in order and before the end of the line, and an error
    /// after ESC ) clears every stop too.
    fn read_tabs(&mut self, byte: u8, is_setting: bool, digits: u8, column: u32) {
        let (digits, column) = match (digits, byte) {
            (0..=2, b'0'..=b'9') => (digits + 1, column * 10 + u32::from(byte - b'0')),
            (3, b',') => (0, 0),
            (3, b'.') => return,
            _ => return self.tabs.clear(),
        };
        if digits == 3 {
            let stop = self.margin + column.saturating_sub(1) * self.character_width();
            let is_on_line = (1..135).contains(&column) && stop < Self::LINE_WIDTH;
            let can_be_added = self.tabs.len() < Self::MAX_TABS && self.tabs.last() <= Some(&stop);
            if !is_on_line || (is_setting && !can_be_added) {
                return self.tabs.clear();
            }
            if is_setting {
                self.tabs.push(stop);
            } else {
                self.tabs.retain(|tab| *tab != stop);
            }
        }
        self.command = Command::Tabs { is_setting, digits, column };
    }

    /// Reads a byte of a format, which has 2 bytes per line: the channels of the line with bit 6 set, then a byte
    /// that only has to have bit 6 set. The first and the last lines have to be the top of the form, and the latter
    /// is that of the next form (pp. 41-44).
    fn read_format(&mut self, byte: u8, mut bytes: Vec<u8>) {
        const MARKER: u8 = 1 << 6;
        if byte & MARKER != 0 {
            bytes.push(byte);
            if bytes[0] & Self::CHANNELS == Self::TOP {
                self.command = Command::Format(bytes);
                return;
            }
        }

        // Any byte but the end code cancels the command, and the printer goes back to its default format.
        let form_length = self.configuration.form_length;
        let mut lines: Vec<_> = bytes.iter().step_by(2).map(|line| line & Self::CHANNELS).collect();
        let is_valid = byte == Self::FORMAT_END
            && bytes.len() % 2 == 0
            && (2..=form_length as usize + 1).contains(&lines.len())
            && lines.pop() == Some(Self::TOP);
        (self.format, self.format_spacing) = if is_valid {
            (lines, self.line_spacing)
        } else {
            (Self::default_format(form_length), Self::LINE_SPACING)
        };
        self.form_top = self.y;
    }

    /// Feeds the paper for the byte that follows US, by a number of lines if bit 4 is set, or else to the next line of
    /// a channel from 1 to 6. The other channels are ignored (pp. 41-42).
    fn feed_by_command(&mut self, byte: u8) {
        match (byte & 0b1_0000 != 0, byte & 0b1111) {
            (true, count) => self.feed_lines(count),
            (false, channel @ 1..=6) => self.feed_to_channel(1 << (channel - 1)),
            _ => {}
        }
    }

    /// Returns the width of a character of the current pitch that is not enlarged, in [`Self::UNITS_PER_INCH`],
    /// which is the unit of the left margin and of the tab stops. NEC's manual says that neither can be set in the
    /// proportional mode (pp. 50-51), but a printer that was tried accepts them, and counts the width of the pica pitch
    /// for them (Apple Users, pp. 21, 23).
    fn character_width(&self) -> u32 {
        Mark::CHARACTER_COLUMNS * self.fixed_pitch().dot_width()
    }

    /// Returns the pitch of the katakana and of the graphic characters, which the proportional mode prints as in the
    /// pica pitch.
    fn fixed_pitch(&self) -> Pitch {
        match self.pitch {
            Pitch::Proportional => Pitch::Pica,
            pitch => pitch,
        }
    }

    /// Returns a mark of the given shape at the current position, in the current modes.
    fn mark(&self, shape: Shape) -> Mark {
        let is_proportional = self.pitch == Pitch::Proportional
            && matches!(shape, Shape::Character(code) if font::PROPORTIONAL_CODES.contains(&code));
        let dot_width = match shape {
            Shape::Character(_) if !is_proportional => self.fixed_pitch().dot_width(),
            _ => self.pitch.dot_width(),
        };
        Mark {
            shape,
            character_set: self.character_set,
            x: self.x,
            y: self.y,
            dot_width,
            is_enlarged: self.is_enlarged,
            is_enhanced: self.is_enhanced,
            is_underlined: self.is_underlined,
            is_proportional,
        }
    }

    /// Prints a character or a column of an image.
    ///
    /// In the logical-seeking mode, which the printer starts in, marks wait until a print command comes or until one
    /// does not fit on the line (p. 52). A line that is exactly full still waits, since the pages that a PC-8023A-C
    /// printed have no additional line feed after such lines (Apple Users, sample pages).
    ///
    /// The manual says that images cannot be printed in the incremental mode, nor in the elite and condensed pitches
    /// (pp. 18, 47), and that condensed characters cannot be enhanced (pp. 18, 22), but a printer that was tried does
    /// all of this (Apple Users, pp. 15-16, 18, 30).
    fn print(&mut self, shape: Shape) {
        let mut mark = self.mark(shape);
        let width = mark.width();
        if self.is_incremental {
            // Characters that do not fit are printed at the end of the line, over one another (p. 47).
            mark.x = mark.x.min(Self::LINE_WIDTH - width);
            self.x = mark.x + width;
            self.strike(mark, false, mark.head_speed());
            return;
        }

        if self.x + width > Self::LINE_WIDTH {
            self.print_line();
            self.x = self.margin;
            if self.configuration.has_full_line_feed {
                self.feed_lines(1);
            }
            mark.x = self.x;
        }
        // A space leaves no mark, but the head still has to pass over it.
        self.line.push(mark);
        self.x += width;
    }

    /// Prints the line that was waiting. The head begins at the end of the line that is nearest to it, and prints
    /// in either direction (p. 2; Apple Users, p. 30). Every other line is one dot off to the side for this reason
    /// (same page), which is neglected.
    fn print_line(&mut self) {
        let mut line = std::mem::take(&mut self.line);
        let (Some(first), Some(last)) = (line.first(), line.last()) else { return };
        let (left, right) = (first.x, last.x + last.width());
        let is_leftward = self.head.abs_diff(right) < self.head.abs_diff(left);
        if is_leftward {
            line.reverse();
        }
        // The 8510B prints the whole line at the speed of its slowest part (2009h).
        let slowest = |speed: u64, mark: &Mark| speed.min(mark.head_speed());
        let speed = line.iter().fold(Self::HEAD_SPEED, slowest);
        for mut mark in line {
            mark.y = self.y;
            self.strike(mark, is_leftward, speed);
        }
        self.add_operation(Self::HEAD_STOP_DURATION, (self.head, self.y), None);
    }

    /// Moves the head over the given mark, to the left or to the right, at the given speed, which makes it.
    fn strike(&mut self, mark: Mark, is_leftward: bool, speed: u64) {
        let (left, right) = (mark.x, mark.x + mark.width());
        let (start, end) = if is_leftward { (right, left) } else { (left, right) };
        let mut strikes = mark.strikes();
        if is_leftward {
            strikes.reverse();
        }
        self.move_head(start, speed);
        for strike in strikes {
            self.move_head(strike.x, speed).strike = Some(strike);
        }
        let is_blank = mark.shape == Shape::Character(b' ') && !mark.is_underlined;
        self.move_head(end, speed).mark = (!is_blank).then_some(mark);
    }

    /// Moves the head to the given position at the given speed. Returns this operation, for what the head makes at the
    /// end of it.
    fn move_head(&mut self, x: u32, speed: u64) -> &mut Operation {
        // The difference between two rounded times makes a movement last as long in several parts as in one.
        let time = |x: u32| u64::from(x) * SECOND / speed;
        let duration = time(self.head).abs_diff(time(x));
        let speed = if x < self.head { -(speed as i64) } else { speed as i64 };
        let movement = (x != self.head).then_some(Movement::Head(speed));
        self.add_operation(duration, (x, self.y), movement)
    }

    /// Adds an operation that ends with the head at the given position over the paper.
    fn add_operation(
        &mut self,
        duration: Duration,
        end: (u32, i32),
        movement: Option<Movement>,
    ) -> &mut Operation {
        let start = (self.head, self.y);
        (self.head, self.y) = end;
        self.operations.push_back(Operation {
            duration,
            time_left: duration,
            start,
            end,
            movement,
            strike: None,
            mark: None,
        });
        self.operations.back_mut().unwrap()
    }

    /// Returns the position of the paper in the form and the length of the form, in [`Self::FEED_UNITS_PER_INCH`]. In
    /// reverse, the top of a form is the end of the previous one.
    ///
    /// The length of the form depends on the line spacing (8510A, p. 41), but the printer does not lose the top of the
    /// form when the spacing changes (Apple Users, p. 34). The spacing that counts is thus taken to be that at the time
    /// when the format was loaded, as on the 8510S.
    fn form_position(&self) -> (u32, u32) {
        let length = self.format.len() as i32 * self.format_spacing as i32;
        // The line spacing can be 0 (p. 48).
        let position = (self.y - self.form_top).checked_rem_euclid(length).unwrap_or(0);
        let position = if self.is_reverse && position == 0 { length } else { position };
        (position as u32, length as u32)
    }

    /// Feeds the paper by the given number of lines, in the current direction.
    ///
    /// The bottom of the form is the last line that is printed on (p. 26). A line feed from there goes on to the top of
    /// the next form. In reverse, one that reaches the area below the bottom goes on to it (p. 38; 8510A, p. 41). If
    /// the line spacing is no longer that of the format, the end of the bottom line is the limit, as on the 8510S.
    fn feed_lines(&mut self, count: u8) {
        let bottom = self.format.iter().position(|line| *line == Self::BOTTOM);
        for _ in 0..count {
            self.feed(self.line_spacing);
            let (position, length) = self.form_position();
            let end = bottom.map_or(length, |line| (line as u32 + 1) * self.format_spacing);
            if (end..length).contains(&position) {
                if self.is_reverse {
                    self.feed(position - end + self.line_spacing);
                } else {
                    self.feed_to_top();
                }
            }
        }
    }

    /// Feeds the paper to the next line of the given channel, or to the top of the next form if there is none
    /// before it (pp. 38-39, 41-42). The bottom of the form is a line of channels 1 and 2.
    fn feed_to_channel(&mut self, channel: u8) {
        let (position, _) = self.form_position();
        let lines = self.format.iter().enumerate().filter(|(_, line)| *line & channel != 0);
        let mut lines = lines.map(|(index, _)| index as u32 * self.format_spacing);
        let line = if self.is_reverse {
            lines.rfind(|line| *line < position)
        } else {
            lines.find(|line| *line > position)
        };
        match line {
            Some(line) => self.feed(line.abs_diff(position)),
            None => self.feed_to_top(),
        }
    }

    /// Feeds the paper to the top of the next form, without stopping at the bottom of this one (p. 39).
    fn feed_to_top(&mut self) {
        let (position, length) = self.form_position();
        self.feed(if self.is_reverse { position } else { length - position });
    }

    /// Feeds the paper by the given distance, in the current direction.
    fn feed(&mut self, distance: u32) {
        let duration =
            u64::from(distance) * Self::LINE_FEED_DURATION / u64::from(Self::LINE_SPACING);
        let distance = distance as i32;
        let y = self.y + if self.is_reverse { -distance } else { distance };
        let movement = (y != self.y).then_some(Movement::Paper);
        self.add_operation(duration, (self.head, y), movement);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock;

    /// The sample rate of the inputs in Hz.
    const RATE: u64 = 1_000_000;
    const PERIOD: Duration = clock::period(RATE, 1);
    const PICA: u32 = Pc8023::UNITS_PER_INCH / 10;

    /// Returns a PC-8023 that is selected.
    fn printer() -> Pc8023 {
        printer_of(Configuration::default())
    }

    /// Returns a printer of the given configuration, once it is ready.
    fn printer_of(configuration: Configuration) -> Pc8023 {
        let mut printer = Pc8023::new(configuration);
        printer.advance(10 * PERIOD, 0, false);
        printer
    }

    /// Returns a PC-8023 that has yet to be selected.
    fn deselected_printer() -> Pc8023 {
        Pc8023::new(Configuration { is_initially_selected: false, ..Default::default() })
    }

    /// Returns the rows of dots of the given columns, from the top pin.
    fn rows(columns: &[u16]) -> Vec<String> {
        let row = |pin: usize| {
            columns.iter().map(move |column| if column >> pin & 1 != 0 { '#' } else { '.' })
        };
        (0..9).map(|pin| row(pin).collect()).collect()
    }

    /// Sends a byte with a strobe of 2 periods, then waits for the printer to be ready. Returns the time that this
    /// took, in periods.
    fn send(printer: &mut Pc8023, byte: u8) -> u64 {
        printer.advance(PERIOD, byte, false);
        printer.advance(PERIOD, byte, true);
        printer.advance(PERIOD, byte, true);
        let mut periods = 3;
        while printer.is_busy() {
            printer.advance(PERIOD, 0, false);
            periods += 1;
        }
        periods
    }

    /// Sends the given bytes, waits for the printer to finish, and returns the marks that it made.
    fn print(printer: &mut Pc8023, bytes: &[u8]) -> Vec<Mark> {
        for byte in bytes {
            send(printer, *byte);
        }
        printer.advance(100 * SECOND, 0, false);
        printer.take_output().marks
    }

    /// Sends the given bytes, and returns the line of 1/6 inch where the paper is once the printer is done.
    fn feed(printer: &mut Pc8023, bytes: &[u8]) -> i32 {
        print(printer, bytes);
        let (_, y) = printer.position();
        assert_eq!(0, y % 24);
        y / 24
    }

    /// Returns the codes and the positions of the given marks, the latter in characters of the pica pitch and in
    /// lines of 1/6 inch.
    fn characters(marks: &[Mark]) -> Vec<(u8, u32, i32)> {
        let character = |mark: &Mark| match mark.shape {
            Shape::Character(code) => Some((code, mark.x / PICA, mark.y / 24)),
            Shape::Dots(_) => None,
        };
        marks.iter().filter_map(character).collect()
    }

    /// A byte is read at the beginning of the strobe, and acknowledged for 7 µs, 0.3 ms later. The printer is busy
    /// in between.
    #[test]
    fn byte() {
        let mut printer = printer();
        printer.advance(PERIOD, 0x41, false);
        assert!(!printer.is_busy());
        printer.advance(PERIOD, 0x42, true);
        assert!(printer.is_busy());

        let states: Vec<_> = (0..400)
            .map(|_| {
                printer.advance(PERIOD, 0, false);
                (printer.is_busy(), printer.is_acknowledging())
            })
            .collect();
        let busy: Vec<_> = (0..400).filter(|index| states[*index].0).collect();
        let acknowledged: Vec<_> = (0..400).filter(|index| states[*index].1).collect();
        assert_eq!((0..299).collect::<Vec<_>>(), busy);
        assert_eq!((299..306).collect::<Vec<_>>(), acknowledged);
        let shapes: Vec<_> = printer.line.iter().map(|mark| mark.shape).collect();
        assert_eq!(vec![Shape::Character(0x42)], shapes);
    }

    /// A printer that is not selected is busy until its SEL switch is pressed, or until it receives the code that
    /// selects it. It prints what it has before the code that deselects it takes effect.
    #[test]
    fn selection() {
        let mut printer = deselected_printer();
        printer.advance(PERIOD, b'A', false);
        assert!(printer.is_busy());
        printer.advance(PERIOD, b'A', true);
        printer.advance(PERIOD, Pc8023::SELECT, false);
        printer.advance(PERIOD, Pc8023::SELECT, true);
        printer.advance(PERIOD, 0, false);
        assert!(printer.is_acknowledging() && !printer.is_busy());

        send(&mut printer, b'B');
        printer.advance(PERIOD, Pc8023::DESELECT, true);
        printer.advance(20 * MILLISECOND, 0, false);
        let marks = printer.take_output().marks;
        assert_eq!(vec![(b'B', 0, 0)], characters(&marks));
        assert!(printer.is_busy());
        printer.press_select();
        assert!(!printer.is_busy());
    }

    /// A printer that is deselected prints the line that waits, and its head stays at the end of it (p. 52). LF does
    /// not feed the paper until then. If it was pressed before, the line goes on waiting.
    #[test]
    fn deselected_line() {
        let deselections: [fn(&mut Pc8023); 2] = [
            |printer| printer.press_select(),
            |printer| printer.advance(PERIOD, Pc8023::DESELECT, true),
        ];
        for deselect in deselections {
            let mut printer = printer();
            b"AB".iter().for_each(|byte| _ = send(&mut printer, *byte));
            deselect(&mut printer);
            printer.advance(15 * MILLISECOND, 0, false);
            printer.press_line_feed();
            let marks = print(&mut printer, b"");
            assert_eq!(vec![(b'A', 0, 0), (b'B', 1, 0)], characters(&marks));
            assert_eq!((2 * PICA, 0), printer.position());
            printer.press_line_feed();
            assert_eq!(1, feed(&mut printer, b""));
        }

        let mut printer = printer();
        b"AB".iter().for_each(|byte| _ = send(&mut printer, *byte));
        printer.press_line_feed();
        printer.press_select();
        assert!(print(&mut printer, b"").is_empty());
        printer.press_select();
        let marks = print(&mut printer, b"C\r");
        assert_eq!(vec![(b'A', 0, 0), (b'B', 1, 0), (b'C', 2, 0)], characters(&marks));
    }

    /// The printer drops what follows the code that deselects it, up to the code that selects it, even if it received
    /// all of this while it was printing.
    #[test]
    fn bytes_after_deselection() {
        let mut printer = printer();
        let marks = print(&mut printer, b"A\rB\x13C\x11D\r\x13E\x11");
        assert_eq!(vec![(b'A', 0, 0), (b'B', 0, 0), (b'D', 1, 0)], characters(&marks));
        assert!(printer.is_selected());
        let marks = print(&mut printer, b"F\rG\x13H\r");
        assert_eq!(vec![(b'F', 0, 0), (b'G', 0, 0)], characters(&marks));
        assert!(!printer.is_selected() && printer.is_busy());
    }

    /// The codes that select and deselect the printer do nothing if a switch says so.
    #[test]
    fn selection_codes() {
        let configuration = Configuration { has_selection_codes: false, ..Default::default() };
        let mut printer = printer_of(configuration);
        let marks = print(&mut printer, b"A\x13B\r");
        assert_eq!(vec![(b'A', 0, 0), (b'B', 1, 0)], characters(&marks));

        printer.press_select();
        printer.advance(PERIOD, Pc8023::SELECT, false);
        printer.advance(PERIOD, Pc8023::SELECT, true);
        printer.advance(PERIOD, 0, false);
        assert!(!printer.is_selected() && printer.is_busy());
        printer.press_select();
        assert!(print(&mut printer, b"\r").is_empty());
    }

    /// A printer with a number discards what it receives until a program selects this number, but stays ready. The
    /// codes that select one do nothing on a printer without a number.
    #[test]
    fn device_number() {
        // ESC b does not end the selection of another printer, but ESC ` does.
        const DATA: &[u8] = b"\n\x0EA\r\x1BcB\r\x1BbC\x1B`D\r\x1BcE\r\x1BbF\r\x1B`";
        let everything =
            [(b'A', 0, 1), (b'B', 0, 1), (b'C', 0, 1), (b'D', 2, 1), (b'E', 0, 1), (b'F', 0, 1)];
        let expected = [
            (None, everything.as_slice()),
            (Some(0), &[]),
            (Some(1), &[(b'C', 0, 0), (b'F', 1, 0)]),
            (Some(2), &[(b'B', 0, 0), (b'C', 0, 0), (b'E', 1, 0), (b'F', 0, 0)]),
        ];
        for (device_number, expected) in expected {
            let configuration = Configuration { device_number, ..Default::default() };
            let mut printer = printer_of(configuration);
            let marks = print(&mut printer, DATA);
            let mut marks = characters(&marks);
            marks.sort();
            assert_eq!(expected, marks);
            // DC3 still deselects the printer.
            assert!(printer.is_selected() && !printer.is_busy());
            printer.advance(PERIOD, Pc8023::DESELECT, false);
            printer.advance(PERIOD, Pc8023::DESELECT, true);
            assert!(!printer.is_selected());
        }
    }

    /// Characters are only printed once a print command follows them, at 100 per second. The carriage return does
    /// not feed the paper, which the line feed does in 100 ms.
    #[test]
    fn line() {
        let mut printer = printer();
        for byte in *b"AB CD" {
            send(&mut printer, byte);
        }
        printer.advance(SECOND, 0, false);
        assert!(printer.take_output().marks.is_empty());

        send(&mut printer, b'\r');
        let mut times = vec![];
        for time in 0..100_000u64 {
            printer.advance(PERIOD, 0, false);
            times.extend(std::iter::repeat_n(time, printer.take_output().marks.len()));
        }
        // The space leaves no mark, but takes as long as a character.
        assert_eq!(4, times.len());
        assert!(times[0].abs_diff(RATE / 100) <= 310, "{times:?}");
        assert!((times[2] - times[1]).abs_diff(RATE / 50) <= 1, "{times:?}");
        assert!((times[3] - times[2]).abs_diff(RATE / 100) <= 1, "{times:?}");

        let marks = print(&mut printer, b"D\r");
        assert_eq!(vec![(b'D', 0, 0)], characters(&marks));
        send(&mut printer, b'\n');
        let periods = (0..RATE).find(|_| {
            printer.advance(PERIOD, 0, false);
            printer.operations.is_empty()
        });
        assert!(periods.unwrap().abs_diff(RATE / 10) <= 310, "{periods:?}");
        let marks = print(&mut printer, b"E\r");
        assert_eq!(vec![(b'E', 0, 1)], characters(&marks));
    }

    /// The head is slower in the other pitches and for enhanced characters. The slowest part of a line sets the speed
    /// of the whole line.
    #[test]
    fn head_speeds() {
        // The speed in hundredths of an inch per second.
        let speed = |line: &[u8]| {
            let mut printer = printer();
            line.iter().for_each(|byte| _ = send(&mut printer, *byte));
            printer.advance(SECOND, 0, false);
            let movements = printer.take_output().movements;
            let [(_, Some(Movement::Head(speed))), (_, None)] = movements[..] else {
                panic!("{movements:?}")
            };
            speed * 100 / i64::from(Pc8023::UNITS_PER_INCH)
        };
        let pitches = [b"\x1BNA\r", b"\x1BEA\r", b"\x1BQA\r", b"\x1BPA\r"];
        assert_eq!([1000, 562, 500, 500], pitches.map(|line| speed(line)));
        let enhanced = pitches.map(|line| speed(&[b"\x1B!", line.as_slice()].concat()));
        assert_eq!([500, 250, 250, 250], enhanced);
        assert_eq!(562, speed(b"AB\x1BEC\x1BND\r"));
    }

    /// The pauses between the strikes of two lines are those of a recorded PC-8023-C, which printed 6 lines from the
    /// same column, to the right and to the left in turn (see [`Pc8023::HEAD_STOP_DURATION`]).
    #[test]
    fn time_between_lines() {
        // The numbers of characters come from the durations of the lines, at 100 characters per second.
        let mut printer = printer();
        for length in [43, 16, 38, 11, 37, 16] {
            let line = [vec![0x87; length], b"\r\n".to_vec()].concat();
            line.iter().for_each(|byte| _ = send(&mut printer, *byte));
        }
        printer.advance(100 * SECOND, 0, false);
        let strikes = printer.take_output().strikes;
        let pauses: Vec<_> = strikes
            .windows(2)
            .map(|strikes| (strikes[1].0 - strikes[0].0) / MILLISECOND)
            .filter(|pause| *pause > 100)
            .collect();
        let expected = [627, 353, 617, 356, 547];
        assert_eq!(expected.len(), pauses.len());
        let is_close = |(pause, expected): (&u64, u64)| pause.abs_diff(expected) <= 20;
        assert!(pauses.iter().zip(expected).all(is_close), "{pauses:?}");
    }

    /// The output gives the times when the head and the paper start and stop, and begins with what was already moving
    /// when it was last taken.
    #[test]
    fn movements() {
        let mut printer = printer();
        b"AB\r\nC\r".iter().for_each(|byte| _ = send(&mut printer, *byte));
        let mut movements = vec![];
        let mut start = 0;
        for _ in 0..50 {
            printer.advance(10 * MILLISECOND, 0, false);
            let output = printer.take_output();
            for (time, movement) in output.movements {
                movements.push((start + time, movement));
            }
            start += output.duration;
        }
        movements.dedup_by_key(|(_, movement)| *movement);

        // A character takes 10 ms. The second line is printed from its right end, which is nearer.
        let start = movements[0].0;
        let paper_start = start + 20 * MILLISECOND + Pc8023::HEAD_STOP_DURATION;
        let speed = Pc8023::HEAD_SPEED as i64;
        let expected = [
            (start, Some(Movement::Head(speed))),
            (start + 20 * MILLISECOND, None),
            (paper_start, Some(Movement::Paper)),
            (paper_start + 100 * MILLISECOND, Some(Movement::Head(-speed))),
            (paper_start + 120 * MILLISECOND, None),
        ];
        assert_eq!(expected.as_slice(), movements);
    }

    /// The head strikes each column when it reaches it, in both directions, and is done with the mark once it has gone
    /// over its whole width. The paper moves at a constant speed too.
    #[test]
    fn columns() {
        const BLOCK: u8 = 0x87;
        // A character is 8 columns wide and takes 10 ms.
        const COLUMN: Duration = 10 * MILLISECOND / 8;
        let mut printer = printer();
        for is_leftward in [false, true] {
            let y = printer.y;
            send(&mut printer, BLOCK);
            printer.take_output();
            // The codes are read at the end of the first period with a strobe.
            printer.advance(PERIOD, b'\r', false);
            printer.advance(PERIOD, b'\r', true);
            let mut positions = vec![];
            for _ in 0..8 {
                printer.advance(COLUMN / 2, 0, false);
                positions.push(printer.position());
                assert!(printer.output.marks.is_empty());
                printer.advance(COLUMN / 2, 0, false);
            }
            let output = printer.take_output();
            assert_eq!(2 * PERIOD + 8 * COLUMN, output.duration);
            assert_eq!(1, output.marks.len());

            let column = PICA / 8;
            let columns: Vec<u32> =
                if is_leftward { (0..8).rev().collect() } else { (0..8).collect() };
            let expected: Vec<_> = columns.iter().map(|x| (x * column + column / 2, y)).collect();
            assert_eq!(expected, positions);
            let strikes = output.strikes.iter().map(|(_, strike)| *strike);
            let expected = columns.iter().map(|x| Strike { x: x * column, y, pins: 0xFF });
            assert_eq!(expected.collect::<Vec<_>>(), strikes.collect::<Vec<_>>());
            for (index, (time, _)) in (u64::from(is_leftward)..).zip(output.strikes) {
                assert!(time.abs_diff(2 * PERIOD + index * COLUMN) <= 1);
            }

            printer.advance(Pc8023::HEAD_STOP_DURATION, b'\n', false);
            send(&mut printer, b'\n');
            printer.advance(50 * MILLISECOND, 0, false);
            assert_eq!(y + 12, printer.position().1);
            printer.advance(50 * MILLISECOND, 0, false);
            assert_eq!(y + 24, printer.position().1);
        }
    }

    /// The LF and TOF switches only feed the paper while the printer is deselected.
    #[test]
    fn panel_switches() {
        const LINE: i32 = Pc8023::LINE_SPACING as i32;
        let mut printer = deselected_printer();
        let y = printer.y;
        printer.press_line_feed();
        assert_eq!(y + LINE, printer.y);
        printer.press_top_of_form();
        assert_eq!(y + 66 * LINE, printer.y);
        printer.press_select();
        printer.press_line_feed();
        printer.press_top_of_form();
        assert_eq!(y + 66 * LINE, printer.y);
    }

    /// A deselected printer goes on printing what it has received, until LF pauses it after the line that it is
    /// printing, without a line feed. LF and TOF then feed the paper, and SEL makes it go on. An LF that was
    /// pressed while the printer was selected pauses it too, as soon as it is deselected.
    #[test]
    fn pause() {
        const LINE: i32 = Pc8023::LINE_SPACING as i32;
        for is_pressed_first in [false, true] {
            let mut printer = printer();
            for byte in b"AB\r\nCD\r\n" {
                send(&mut printer, *byte);
            }
            if is_pressed_first {
                printer.press_line_feed();
            }
            printer.press_select();
            assert!(printer.is_busy());
            let mut marks = vec![];
            while marks.is_empty() {
                printer.advance(PERIOD, 0, false);
                marks.extend(printer.take_output().marks);
            }
            if !is_pressed_first {
                printer.press_line_feed();
            }
            printer.advance(2 * SECOND, 0, false);
            marks.extend(printer.take_output().marks);
            let shapes: Vec<Shape> = marks.iter().map(|mark| mark.shape).collect();
            assert_eq!(shapes, [Shape::Character(b'A'), Shape::Character(b'B')]);

            // While paused, LF feeds a line.
            let y = printer.y;
            printer.press_line_feed();
            assert_eq!(y + LINE, printer.y);

            printer.press_select();
            printer.advance(2 * SECOND, 0, false);
            marks.extend(printer.take_output().marks);
            assert_eq!(4, marks.len());
            assert_eq!(marks[2].y, marks[0].y + 2 * LINE);
        }
    }

    /// An LF that was pressed while the printer was selected is forgotten when it is deselected with nothing left to
    /// print, and TOF is ignored while it prints what it has left.
    #[test]
    fn dropped_requests() {
        let mut idle = printer();
        let y = idle.y;
        idle.press_line_feed();
        idle.press_top_of_form();
        idle.press_select();
        idle.advance(PERIOD, 0, false);
        assert_eq!(y, idle.y);
        idle.press_line_feed();
        assert_eq!(y + Pc8023::LINE_SPACING as i32, idle.y);

        let mut printer = printer();
        for byte in b"AB\r\n" {
            send(&mut printer, *byte);
        }
        printer.press_select();
        printer.press_top_of_form();
        printer.advance(2 * SECOND, 0, false);
        let marks = printer.take_output().marks;
        assert_eq!(2, marks.len());
        assert_eq!(marks[0].y + Pc8023::LINE_SPACING as i32, printer.y);
    }

    /// A line is printed from the end that the head is nearest to.
    #[test]
    fn logical_seeking() {
        let mut printer = printer();
        let marks = print(&mut printer, b"ABCDEFGH\r\nIJ\r\nKL\r");
        let codes: Vec<_> = characters(&marks).iter().map(|(code, ..)| *code).collect();
        assert_eq!(b"ABCDEFGHJIKL".to_vec(), codes);
        assert_eq!((b'J', 1, 1), characters(&marks)[8]);
    }

    /// A line is printed without a print command once a character does not fit on it, and the paper is fed by a line
    /// unless a switch prevents it.
    #[test]
    fn full_line() {
        for (has_full_line_feed, y) in [(true, 1), (false, 0)] {
            let configuration = Configuration { has_full_line_feed, ..Default::default() };
            let mut printer = printer_of(configuration);
            assert!(print(&mut printer, &[b'A'; 80]).is_empty());
            let marks = print(&mut printer, b"B");
            assert_eq!(80, marks.len());
            assert!(marks.iter().all(|mark| mark.y == 0));
            let marks = print(&mut printer, b"\r");
            assert_eq!(vec![(b'B', 0, y)], characters(&marks));

            // An enlarged character does not fit in the room of an ordinary one.
            let marks = print(&mut printer, &[&[b'A'; 79], b"\x0EB\x0F\r".as_slice()].concat());
            let last = marks.last().unwrap();
            assert_eq!((Shape::Character(b'B'), 0), (last.shape, last.x));
        }
    }

    /// The character sets break into the same lines as on pages that a PC-8023A-C printed, where a single blank line
    /// follows them even if their last line is full (Apple Users, sample pages and their program).
    #[test]
    fn sample_pages() {
        let configuration = Configuration {
            country: Country::Japan,
            has_7_bit_codes: true,
            ..Model::Pc8023A_C.into()
        };
        let mut printer = printer_of(configuration);
        // ASCII, the graphic characters, the Greek letters and the katakana.
        let mut characters = [b"\x1B$".as_slice(), &(0x20..=0x7F).collect::<Vec<_>>()].concat();
        for set in [b"\x1B#".as_slice(), b"\x1B&", b"\x0E"] {
            characters.extend(set.iter().copied().chain(0x20..=0x5F));
        }
        characters.extend(b"\r\n\r\n");

        // The modes, of which DC2 enlarges the characters with these switches, and the first mark of each line. The
        // space at the beginning of the first line leaves none.
        let pages = [
            (b"\x1BN\x14", b"!p\xA0\xB0".as_slice()),
            (b"\x1BE\x14", b"!\x80\xC0"),
            (b"\x1BQ\x14", b"!\xE8\xD0"),
            (b"\x1BP\x14", b"!\x88\xB8\xC8"),
            (b"\x1BN\x12", b"!Hp\x98\xA0\xC8\xB0\xD8"),
            (b"\x1BE\x12", b"!P\x80\xF0\xC0\xB0"),
            (b"\x1BQ\x12", b"!d\xE8\xCC\xD0"),
            (b"\x1BP\x12", b"!T\x87\xEF\xB7\xDF\xC7"),
        ];
        for (modes, expected) in pages {
            let y = printer.y;
            let mut marks = print(&mut printer, &[modes, characters.as_slice()].concat());
            marks.sort_by_key(|mark| (mark.y, mark.x));
            marks.dedup_by_key(|mark| mark.y);
            let codes = expected.iter().map(|code| Shape::Character(*code));
            assert!(marks.iter().map(|mark| mark.shape).eq(codes));
            assert_eq!(y + 24 * (expected.len() as i32 + 1), printer.y);
        }
    }

    /// A switch makes each carriage return feed the paper by a line, in the current direction.
    #[test]
    fn return_feeds() {
        let configuration = Configuration { has_return_feed: true, ..Default::default() };
        let mut printer = printer_of(configuration);
        let marks = print(&mut printer, b"A\r\rB\r\nC\r\x1BrD\r");
        let lines = [(b'A', 0, 0), (b'B', 0, 2), (b'C', 0, 4), (b'D', 0, 5)];
        assert_eq!(lines.to_vec(), characters(&marks));
        assert_eq!(4 * 24, printer.y);
        let marks = print(&mut printer, b"\x1Bf\x1B[E\rF");
        assert_eq!(vec![(b'E', 0, 4), (b'F', 0, 5)], characters(&marks));
    }

    /// The pitches have 80, 96 and 136 characters per line, and enlarged characters are twice as wide.
    #[test]
    fn pitches() {
        let mut printer = printer();
        for (letter, count) in [(b'N', 80), (b'E', 96), (b'Q', 136)] {
            let mut bytes = vec![Pc8023::ESCAPE, letter];
            bytes.extend(vec![b'A'; count + 1]);
            bytes.extend([Pc8023::CANCEL, Pc8023::SHIFT_OUT]);
            bytes.extend(vec![b'B'; count / 2 + 1]);
            bytes.extend([Pc8023::CANCEL, Pc8023::SHIFT_IN]);
            let marks = print(&mut printer, &bytes);
            let line = |y: i32| marks.iter().filter(|mark| mark.y == y * 24).count();
            let first = marks[0].y / 24;
            assert_eq!((count, count / 2), (line(first), line(first + 1)));
            assert_eq!(Pc8023::LINE_WIDTH / count as u32, marks[0].width());
        }
    }

    /// In the proportional mode, the widths of letters, digits and signs differ, in dots of 1/160 inch, and spaces of 1
    /// to 6 dots can be added. The katakana stay as wide as in the pica pitch.
    #[test]
    fn proportional() {
        let mut printer = printer();
        let marks = print(&mut printer, b"\x1BPiMj\x1B\x06.\xB1A\x1BNA\r");
        let dot = PICA / 16;
        let positions: Vec<_> =
            marks.iter().map(|mark| (mark.x / dot, mark.width() / dot)).collect();
        assert_eq!(
            vec![(0, 8), (8, 18), (26, 6), (38, 7), (45, 16), (61, 16), (77, 16)],
            positions
        );
        let flags: Vec<_> = marks.iter().map(|mark| mark.is_proportional).collect();
        assert_eq!(vec![true, true, true, true, false, true, false], flags);

        // The capital I has serifs in this mode, on both sides of a stem of 7 dots.
        let strikes = print(&mut printer, b"\x1BPI\r")[0].strikes();
        assert!(strikes.len() > 3);
        assert_eq!(1, strikes.iter().filter(|strike| strike.pins == 0b111_1111).count());

        // A switch has the printer begin in this mode.
        let configuration = Configuration { is_initially_proportional: true, ..Default::default() };
        let marks = print(&mut printer_of(configuration), b"I\x1BNI\r");
        assert_eq!(strikes, marks[0].strikes());
        assert!(!marks[1].is_proportional);
    }

    /// An image is a number of columns of dots, as wide as those of the characters. The modes of the characters
    /// apply once it ends.
    #[test]
    fn image() {
        let mut printer = printer();
        let marks = print(&mut printer, b"A\x1BS0003\x01\x80\xFFB\r");
        let shapes: Vec<_> = marks.iter().map(|mark| (mark.shape, mark.x)).collect();
        let dot = PICA / 8;
        assert_eq!(
            vec![
                (Shape::Character(b'A'), 0),
                (Shape::Dots(0x01), 8 * dot),
                (Shape::Dots(0x80), 9 * dot),
                (Shape::Dots(0xFF), 10 * dot),
                (Shape::Character(b'B'), 11 * dot),
            ],
            shapes
        );

        // A line has 640 dots, after which the image goes on on the next line. A spacing of 16/144 inch joins the
        // lines.
        let mut bytes = b"\x1BT16\x1BS0641".to_vec();
        bytes.extend([0xFF; 641]);
        bytes.push(b'\r');
        let marks = print(&mut printer, &bytes);
        assert_eq!(641, marks.len());
        assert_eq!((639 * dot, 0), (marks[639].x, marks[639].y));
        assert_eq!((0, 16), (marks[640].x, marks[640].y));
    }

    /// The strikes of a mark are those of its columns, at two positions in a row for an enlarged one, twice each for an
    /// enhanced one, and with the ninth pin for an underlined one.
    #[test]
    fn strikes() {
        // The exclamation mark is a single column: 4 dots, a gap of 2, and a dot.
        const SHAPE: u16 = 0b100_1111;
        let mut printer = printer();
        let marks = print(&mut printer, b"!\x0E!\x0F\x1B!!\x1B\"\x1BX!\x1BY\x1BS0001\x05\r");
        let dot = PICA / 8;
        let strikes = |index: usize| {
            let strikes = marks[index].strikes();
            strikes
                .iter()
                .map(|strike| (strike.x - marks[index].x, strike.pins))
                .collect::<Vec<_>>()
        };

        assert_eq!(vec![(3 * dot, SHAPE)], strikes(0));
        assert_eq!(vec![(6 * dot, SHAPE), (7 * dot, SHAPE)], strikes(1));
        assert_eq!(vec![(3 * dot, SHAPE), (3 * dot + dot / 2, SHAPE)], strikes(2));
        assert_eq!(8, strikes(3).len());
        assert_eq!(((0, 0b1_0000_0000), (3 * dot, 0b1_0100_1111)), (strikes(3)[0], strikes(3)[3]));
        assert_eq!(vec![(0, 0b101)], strikes(4));
    }

    /// The letter A, as the printer draws it.
    #[test]
    fn shapes() {
        let expected = [
            "...#....", "..#.#...", ".#...#..", "#.....#.", "#######.", "#.....#.", "#.....#.",
            "........", "........",
        ];
        let shape = |code| font::fixed(Configuration::default().into(), code);
        assert_eq!(expected.to_vec(), rows(shape(b'A')));
        assert_eq!([0x0FF; 8], *shape(0x87));
        assert_eq!([&[0; 8]; 2], [shape(0x1F), shape(0xF8)]);
    }

    /// ESC & selects the hiragana until ESC $ or ESC #. None of them changes the codes of the marks.
    #[test]
    fn character_sets() {
        let mut printer = printer();
        let marks = print(&mut printer, b"A\x1B&\xB1A\x1B#\xB1A\x1B&\x1B$\xB1\r");
        let mut marks: Vec<_> =
            marks.iter().map(|mark| (mark.x, mark.shape, mark.character_set.script)).collect();
        marks.sort_by_key(|(x, ..)| *x);
        let expected = [
            (b'A', Script::Katakana),
            (0xB1, Script::Hiragana),
            (b'A', Script::Hiragana),
            (0xB1, Script::Katakana),
            (b'A', Script::Katakana),
            (0xB1, Script::Katakana),
        ];
        let marks = marks.iter().map(|(_, shape, script)| (*shape, *script));
        assert!(marks.eq(expected.map(|(code, script)| (Shape::Character(code), script))));

        // The hiragana differ from the katakana of the same codes, but for the long vowel mark.
        let mut strikes = |bytes: &[u8]| {
            let mark = print(&mut printer, bytes)[0];
            mark.strikes().iter().map(|strike| strike.pins).collect::<Vec<_>>()
        };
        for code in Pc8023::HIRAGANA {
            let (hiragana, katakana) =
                (strikes(&[0x1B, b'&', code, b'\r']), strikes(&[0x1B, b'$', code, b'\r']));
            assert_eq!(code == 0xB0, hiragana == katakana, "{code:02X}");
        }
        // The other codes print the same characters.
        for code in (0x21..*Pc8023::HIRAGANA.start()).chain([0xDE, 0xDF, 0xE1, 0xF7]) {
            assert_eq!(
                strikes(&[0x1B, b'&', code, b'\r']),
                strikes(&[0x1B, b'$', code, b'\r']),
                "{code:02X}"
            );
        }
    }

    /// The PC-8023A-C prints a backslash in place of the yen sign, Greek letters and signs in place of the katakana,
    /// and dashed lines in place of the kanji, as the 8510A does. ESC & changes nothing.
    #[test]
    fn western_characters() {
        let configuration = Configuration::from(Model::Pc8023A_C);
        let mut western = printer_of(configuration);
        let marks = print(&mut western, b"Az\\\xC0\xF1\x1B&@\xC0\r");
        assert!(marks.iter().all(|mark| mark.character_set == configuration.into()));
        let codes: Vec<_> = characters(&marks).iter().map(|(code, ..)| *code).collect();
        assert_eq!(vec![b'A', b'z', b'\\', 0xC0, 0xF1, b'@', 0xC0], codes);

        let shape = |mark: &Mark| rows(&mark.columns());
        let backslash = [
            "#.......", ".#......", "..#.....", "...#....", "....#...", ".....#..", "......#.",
            "........", "........",
        ];
        let alpha = [
            "........", "........", "..###..#", ".#...##.", ".#...#..", ".#...#..", "..###.##",
            "........", "........",
        ];
        let dashes = ["........"; 4].iter().chain(&["#.#.#.#."]).chain(&["........"; 4]);
        assert_eq!(backslash.to_vec(), shape(&marks[2]));
        assert_eq!(alpha.to_vec(), shape(&marks[3]));
        assert!(shape(&marks[4]).iter().eq(dashes));
        // The letters and the graphic characters are those of the PC-8023.
        let mut japanese = printer();
        let other = print(&mut japanese, b"Az\\\xC0\xF1\x87\r");
        assert!(other[..2].iter().zip(&marks[..2]).all(|(a, b)| shape(a) == shape(b)));
        assert!(other[2..5].iter().zip(&marks[2..5]).all(|(a, b)| shape(a) != shape(b)));
        assert_eq!([0x0FF; 8], *other[5].columns());

        // The proportional backslash is a stroke of 7 dots too.
        let marks = print(&mut western, b"\x1BP\\\r");
        assert_eq!(12, marks[0].columns().len());
        let pins: Vec<_> = marks[0].columns().iter().copied().filter(|pins| *pins != 0).collect();
        assert_eq!(vec![0x001, 0x002, 0x004, 0x008, 0x010, 0x020, 0x040], pins);
    }

    /// The country replaces some characters of ASCII on both models, in the proportional mode too.
    #[test]
    fn national_characters() {
        // The table of the manual (p. 64), with the yen sign of Japan.
        const CODES: &[u8] = b"#$@[\\]^`{|}~";
        let expected = [
            (Country::Japan, "#$@[¥]^`{|}~"),
            (Country::UnitedStates, "#$@[\\]^`{|}~"),
            (Country::UnitedKingdom, "£$@[\\]^`{|}~"),
            (Country::Germany, "#$§ÄÖÜ^`äöüß"),
            (Country::Sweden, "#¤ÉÄÖÅÜéäöåü"),
        ];
        for (country, characters) in expected {
            let character = |code| country.character(code).unwrap_or(char::from(code));
            assert_eq!(
                characters,
                (*CODES).iter().map(|code| character(*code)).collect::<String>()
            );
            let others = (0..=u8::MAX).filter(|code| !CODES.contains(code));
            assert!(others
                .map(|code| country.character(code))
                .all(|character| character.is_none()));

            for model in Model::ALL {
                let mut printer = printer_of(Configuration { country, ..model.into() });
                let mut american =
                    printer_of(Configuration { country: Country::UnitedStates, ..model.into() });
                for &pitch in b"NP" {
                    let columns = |printer: &mut Pc8023, code| {
                        print(printer, &[0x1B, pitch, code, b'\r'])[0].columns()
                    };
                    for code in 0x21..=0x7E {
                        let is_national = country.character(code).is_some();
                        let is_same = columns(&mut printer, code) == columns(&mut american, code);
                        assert_eq!(is_national, !is_same, "{model} {country} {code:02X}");
                    }
                }
            }
        }
    }

    /// The zero loses its slash in every pitch if a switch says so, and the other characters stay the same.
    #[test]
    fn plain_zero() {
        let configuration = Configuration { has_slashed_zero: false, ..Default::default() };
        let (mut slashed, mut plain) = (printer(), printer_of(configuration));
        for pitch in *b"NP" {
            let mut columns = |code| {
                let bytes = [0x1B, pitch, code, b'\r'];
                (print(&mut slashed, &bytes)[0].columns(), print(&mut plain, &bytes)[0].columns())
            };
            let (slashed, plain) = columns(b'0');
            assert_eq!(slashed.len(), plain.len());
            // Only dots inside the oval are missing.
            assert!(slashed
                .iter()
                .zip(plain.iter())
                .all(|(slashed, plain)| slashed & plain == *plain));
            let is_same = |(slashed, plain)| slashed == plain;
            assert!((0x21..=0x7E).all(|code| is_same(columns(code)) == (code != b'0')));
        }

        let expected = [
            "..###...", ".#...#..", ".#...#..", ".#...#..", ".#...#..", ".#...#..", "..###...",
            "........", "........",
        ];
        assert_eq!(expected.to_vec(), rows(font::fixed(configuration.into(), b'0')));
    }

    /// The PC-8023A-C prints katakana when it is set for Japan, and its Greek letters after ESC &.
    #[test]
    fn western_model_in_japan() {
        let configuration = Configuration { country: Country::Japan, ..Model::Pc8023A_C.into() };
        let mut western = printer_of(configuration);
        let mut columns = |bytes: &[u8]| print(&mut western, bytes)[0].columns();
        let (katakana, greek) = (columns(b"\xB1\r"), columns(b"\x1B&\xB1\r"));
        let mut japanese = printer();
        assert_eq!(print(&mut japanese, b"\xB1\r")[0].columns(), katakana);
        let mut american = printer_of(Model::Pc8023A_C.into());
        assert_eq!(print(&mut american, b"\xB1\r")[0].columns(), greek);
    }

    /// 7-bit codes print the characters of the 8-bit ones from the set that ESC $, ESC #, ESC & or SO selects.
    #[test]
    fn seven_bit_codes() {
        for model in Model::ALL {
            let configuration = Configuration { country: Country::Japan, ..model.into() };
            let mut eight = printer_of(configuration);
            let mut seven = printer_of(Configuration { has_7_bit_codes: true, ..configuration });
            // The first codes that print each column of 16 characters.
            let sets = [
                (b"\x1B$".as_slice(), b"\x1B$".as_slice(), [0x20, 0x30, 0x40, 0x50, 0x60, 0x70]),
                (b"\x1B#", b"\x1B$", [0x80, 0x90, 0xE0, 0xF0, 0x60, 0x70]),
                (b"\x0E", b"\x1B$", [0xA0, 0xB0, 0xC0, 0xD0, 0xE0, 0xF0]),
                (b"\x1B&", b"\x1B&", [0xA0, 0xB0, 0xC0, 0xD0, 0xE0, 0xF0]),
            ];
            for (set, eight_bit_set, columns) in sets {
                let codes = columns.iter().flat_map(|first| *first..=first + 0xF).skip(1);
                for (code, eight_bit_code) in (0x21..=0x7E).zip(codes) {
                    let strikes = |printer: &mut Pc8023, set: &[u8], code: u8| {
                        let marks = print(printer, &[set, &[code, b'\r']].concat());
                        marks[0].strikes().iter().map(|strike| strike.pins).collect::<Vec<_>>()
                    };
                    let expected = strikes(&mut eight, eight_bit_set, eight_bit_code);
                    // The eighth bit does not count.
                    for code in [code, code | 0x80] {
                        assert_eq!(expected, strikes(&mut seven, set, code), "{set:?} {code:02X}");
                    }
                }
            }
        }
    }

    /// With the 7-bit codes of Japan, SI goes back to ASCII, and DC2 and DC4 enlarge the characters instead of SO and
    /// SI. Images keep their eighth bit.
    #[test]
    fn shift_codes() {
        let sizes = |has_7_bit_codes, country| {
            let configuration = Configuration { has_7_bit_codes, country, ..Default::default() };
            let bytes = b"A\x0EA\x0FA\x12A\x14A\x1BS0001\xFF\r";
            let marks = print(&mut printer_of(configuration), bytes);
            assert_eq!(Shape::Dots(0xFF), marks[5].shape);
            marks[..5].iter().map(|mark| (mark.shape, mark.is_enlarged)).collect::<Vec<_>>()
        };
        let (a, kana) = (Shape::Character(b'A'), Shape::Character(0xC1));
        let japanese = [(a, false), (kana, false), (a, false), (a, true), (a, false)];
        assert_eq!(japanese.to_vec(), sizes(true, Country::Japan));
        let others = [(a, false), (a, true), (a, false), (a, false), (a, false)];
        assert_eq!(others.to_vec(), sizes(true, Country::Sweden));
        assert_eq!(others.to_vec(), sizes(false, Country::Japan));
    }

    /// The left margin is a number of characters, and the tab stops are columns from there on, the first of which is 1.
    #[test]
    fn margin_and_tabs() {
        let mut printer = printer();
        let mut columns = |bytes: &[u8]| {
            let mut characters = characters(&print(&mut printer, bytes));
            characters.sort();
            characters.iter().map(|(_, column, _)| *column).collect::<Vec<_>>()
        };
        // With these stops, a PC-8023A-C printed above the 10th and the 30th digit of a ruler (Apple Users, p. 23).
        assert_eq!(vec![0, 9, 29, 30], columns(b"\x1B(010,030.A\tB\tC\tD\r"));
        assert_eq!(vec![0, 79], columns(b"\x1B(080.A\tB\r"));
        assert_eq!(vec![5, 14, 24], columns(b"\x1BL005\x1B(010,020.A\tB\tC\r"));
        assert_eq!(vec![5, 24], columns(b"\x1B)010.A\tB\r"));
        // The numbers can begin with spaces.
        assert_eq!(vec![5, 14, 24], columns(b"\x1BL  5\x1B( 10, 20.A\tB\tC\r"));
        assert_eq!(vec![5, 6], columns(b"\x1B2A\tB\r"));
        // A margin that leaves no room on the line is 0.
        assert_eq!(vec![79, 0], columns(b"\x1BL079A\r\x1BL080B\r"));
        // So is one with a byte that is not a digit, which ends the command.
        assert_eq!(vec![5, 0], columns(b"\x1BL005A\r\x1BL00-B\r"));
        // The position does not change within a line, such as after a tab or in the incremental mode.
        assert_eq!(vec![9, 5], columns(b"\x1B(010.\t\x1BL005A\rB\r\x1BL000"));
        assert_eq!(vec![0, 1, 5], columns(b"\x1B[A\x1BL005B\rC\x1B]\r\x1BL000"));

        // Any error clears every stop: a column of 0, over 134 or beyond the end of the line, one that comes before the
        // previous one, too many of them, or a byte out of place.
        let too_many = ["(010", &",020".repeat(16)].concat();
        for list in [
            "(010,000",
            "(010,081",
            "Q\x1B(010,135",
            "(020,010",
            &too_many,
            "(010,02,",
            "(0100",
            "(010.\x1B)000",
        ] {
            let bytes = ["\x1B", list, "\rA\tB\r\x1BN"].concat();
            let mut marks = print(&mut printer, bytes.as_bytes());
            marks.sort_by_key(|mark| mark.x);
            assert_eq!(marks[0].x + marks[0].width(), marks[1].x, "{list}");
        }
    }

    /// In the incremental mode, characters are printed as they come, and the backspace moves back by one. Those that do
    /// not fit on the line are printed at its end.
    #[test]
    fn incremental() {
        let mut printer = printer();
        let marks = print(&mut printer, b"\x1B[AB");
        assert_eq!(vec![(b'A', 0, 0), (b'B', 1, 0)], characters(&marks));
        let marks = print(&mut printer, b"\x08\x08\x08_\rC\x1B]D");
        assert_eq!(vec![(b'_', 0, 0), (b'C', 0, 0)], characters(&marks));

        let marks = print(&mut printer, &[b"\r\x1B[".as_slice(), &[b'A'; 79], b"BC\x0ED"].concat());
        let expected = [(b'A', 78, 0), (b'B', 79, 0), (b'C', 79, 0), (b'D', 78, 0)];
        assert!(characters(&marks).ends_with(&expected), "{:?}", characters(&marks));
    }

    /// The paper is fed by the line spacing, forward or backward, and by several lines at once.
    #[test]
    fn line_feeds() {
        let mut printer = printer();
        let y = |printer: &mut Pc8023, bytes: &[u8]| {
            print(printer, bytes);
            printer.y
        };
        assert_eq!(24, y(&mut printer, b"\n"));
        assert_eq!(24 + 18, y(&mut printer, b"\x1BB\n"));
        assert_eq!(24 + 18 + 5, y(&mut printer, b"\x1BT05\n"));
        // An invalid spacing leaves the previous one.
        assert_eq!(24 + 18 + 10, y(&mut printer, b"\x1BT1-\n"));
        assert_eq!(24 + 18, y(&mut printer, b"\x1Br\n\n"));
        assert_eq!(24 + 18 + 3 * 24, y(&mut printer, b"\x1Bf\x1BA\x1F\x13"));
    }

    /// While a line waits to be printed, the codes that feed the paper are ignored.
    #[test]
    fn ignored_feeds() {
        for feed in [b"\n".as_slice(), b"\x0B", b"\x0C", b"\x1F\x13", b"\x1F\x02"] {
            let mut printer = printer();
            let marks = print(&mut printer, &[b"A", feed, b"B\r"].concat());
            assert_eq!(vec![(b'A', 0, 0), (b'B', 1, 0)], characters(&marks));
            assert_eq!(0, printer.y);
            print(&mut printer, feed);
            assert!(printer.y > 0);
            // No line waits in the incremental mode.
            let y = printer.y;
            print(&mut printer, &[b"\x1B[A", feed].concat());
            assert!(printer.y > y);
        }
    }

    /// A switch makes the codes that feed the paper print the line that waits first, with the paper where it was.
    #[test]
    fn printing_feeds() {
        let configuration = Configuration { are_feeds_print_commands: true, ..Default::default() };
        let feeds = [(b"\n".as_slice(), 1), (b"\x0B", 6), (b"\x0C", 66), (b"\x1F\x13", 3)];
        for (feed, lines) in feeds {
            let mut printer = printer_of(configuration);
            let marks = print(&mut printer, &[b"\x1BL002A", feed, b"B\r"].concat());
            assert_eq!(vec![(b'A', 2, 0), (b'B', 2, lines)], characters(&marks));
            // The head stays where it is in the incremental mode.
            let marks = print(&mut printer, &[b"\x1BL000\x1B[A", feed, b"B"].concat());
            assert_eq!([0, 1], [characters(&marks)[0].1, characters(&marks)[1].1]);
        }
    }

    /// The vertical tab feeds the paper to the next line that is a multiple of 6, and the form feed to the top of
    /// the next form of 66 lines. In reverse, they go back to the previous ones.
    #[test]
    fn form() {
        let mut printer = printer();
        assert_eq!(6, feed(&mut printer, b"\n\x0B"));
        assert_eq!(18, feed(&mut printer, b"\x0B\x1F\x02"));
        assert_eq!(66, feed(&mut printer, b"\x0C"));
        assert_eq!(132, feed(&mut printer, &[[b'\n'; 61].as_slice(), b"\x0B"].concat()));

        assert_eq!(126, feed(&mut printer, b"\x1Br\x0B"));
        assert_eq!(120, feed(&mut printer, b"\n\x0B"));
        assert_eq!(66, feed(&mut printer, b"\x0C"));
        assert_eq!(0, feed(&mut printer, b"\x0C"));
    }

    /// The top of the form stays where it is when the line spacing changes (Apple Users, p. 34). The length of a format
    /// depends on the spacing when it is loaded.
    #[test]
    fn line_spacing_in_form() {
        for spacing in [b"\x1BB".as_slice(), b"\x1BT16", b"\x1BT99"] {
            let mut printer = printer();
            let line_feeds = [b'\n'; 7];
            let bytes = [&line_feeds, spacing, &line_feeds, b"\x0C"].concat();
            assert_eq!(66, feed(&mut printer, &bytes));
            assert_eq!(66 + 6, feed(&mut printer, b"\x0B"));
        }

        // 8 lines of 1/8 inch, with the bottom on the seventh one.
        let mut printer = printer();
        let format = [b"\x1BB\x1DA@".as_slice(), &[b'@'; 10], b"C@@@A@\x1E\x1BA"].concat();
        assert_eq!(6, feed(&mut printer, &[&format, b"\x0C".as_slice()].concat()));
        // The end of the bottom line is 7/8 inch below the top, which the sixth line feed of 1/6 inch goes past.
        assert_eq!(6 + 5, feed(&mut printer, b"\n\n\n\n\n"));
        assert_eq!(12, feed(&mut printer, b"\n"));
    }

    /// The form is as long as its switch says, with a vertical tab every 6 lines, and a format can be as long.
    #[test]
    fn form_length() {
        for (form_length, lines) in [(FormLength::Lines66, 66), (FormLength::Lines72, 72)] {
            let mut printer = printer_of(Configuration { form_length, ..Default::default() });
            assert_eq!(lines, feed(&mut printer, b"\n\x0C"));
            assert_eq!(2 * lines, feed(&mut printer, &vec![b'\x0B'; lines as usize / 6]));

            // The format has channel 3 on its last line. If it is too long, the printer goes back to its default
            // format, which does not have this channel, so the paper goes to the top of the next form.
            for (count, expected) in [(lines, 3 * lines - 1), (lines + 1, 4 * lines - 1)] {
                let mut bytes = vec![Pc8023::FORMAT_START, 0x41, 0x40];
                bytes.extend([0x40; 2].repeat(count as usize - 2));
                bytes.extend([0x44, 0x40, 0x41, 0x40, Pc8023::FORMAT_END]);
                bytes.extend(b"\x1F\x03");
                assert_eq!(expected, feed(&mut printer, &bytes));
            }
        }
    }

    /// A format gives the length of the form, its bottom, after which line feeds go on to the next form, and the lines
    /// of each channel.
    #[test]
    fn format() {
        let mut printer = printer();
        // 6 lines: the top, a line of channel 3, 2 lines without a channel, the bottom, and another line.
        let lines = [0b01, 0b100, 0, 0, 0b11, 0, 0b01];
        let mut bytes = vec![Pc8023::FORMAT_START];
        bytes.extend(lines.iter().flat_map(|line| [0x40 | line, 0x40]));
        bytes.push(Pc8023::FORMAT_END);
        bytes.extend(b"\x1F\x03");
        assert_eq!(1, feed(&mut printer, &bytes));
        // The bottom is the only line of channel 2, and the form feed does not stop there.
        assert_eq!(4, feed(&mut printer, b"\x0B"));
        assert_eq!(12, feed(&mut printer, b"\x1F\x03\x0C"));
        // The fourth line feed reaches the bottom, and the fifth one the top. US with channel 1 stops at the bottom.
        assert_eq!(16, feed(&mut printer, b"\n\n\n\n"));
        assert_eq!(18, feed(&mut printer, b"\n"));
        assert_eq!(22, feed(&mut printer, b"\x1F\x01"));
        // Only the channels from 1 to 6 exist.
        assert_eq!(22, feed(&mut printer, b"\x1F\x00\x1F\x07\x1F\x09\x1F\x0B\x1F\x0F"));
        // In reverse, a line feed from the top reaches the bottom of the previous form.
        assert_eq!(18, feed(&mut printer, b"\x1Br\n\n\n\n"));
        assert_eq!(16, feed(&mut printer, b"\n"));
        assert_eq!(10, feed(&mut printer, b"\x1F\x15"));

        // A format that does not begin with the top of the form is refused, and the printer goes back to its default
        // one.
        assert_eq!(10 + 6, feed(&mut printer, b"\x1Bf\x1DB\x0B"));
        assert_eq!(10 + 66, feed(&mut printer, b"\x0C"));
    }

    /// With NEC's program for listings, 60 lines are printed on each form of 66 lines (p. 30). The program ends with a
    /// vertical tab to the bottom of the form and a line feed.
    #[test]
    fn bottom() {
        let mut printer = printer();
        let format = [b"\x1DA".as_slice(), &[b'@'; 117], b"C", &[b'@'; 13], b"A@\x1E\r\n"].concat();
        print(&mut printer, &[b"\x1BL010\x1BP", format.as_slice()].concat());
        assert_eq!(66, feed(&mut printer, b"\x0B\r\n"));
        let marks = print(&mut printer, &b"A\r\n".repeat(61));
        assert_eq!(66 + 59, marks[59].y / 24);
        assert_eq!(132, marks[60].y / 24);
    }

    /// The printer stays busy once its buffer is full, until its mechanism has caught up.
    #[test]
    fn full_buffer() {
        let mut printer = printer();
        // Line feeds of 1/144 inch take 4.2 ms each, which is longer than it takes to send them.
        print(&mut printer, b"\x1BT01");
        let mut longest = 0;
        let mut sent = 0;
        while longest < 2000 {
            longest = send(&mut printer, b'\n');
            sent += 1;
        }
        assert!(sent > 2019, "{sent}");
        // The buffer has room again once 2 line feeds are done, as a byte was sent before the printer became busy.
        assert!(longest <= 2 * RATE / 240 + 1000, "{longest}");
        print(&mut printer, b"");
        assert_eq!(sent, printer.y);
    }

    /// The printer shows that its buffer of 2 KB is full before it is, and keeps the bytes that it still receives as
    /// long as they fit.
    #[test]
    fn bytes_sent_to_busy_printer() {
        let mut printer = printer();
        print(&mut printer, b"\x1BT01");
        // The form feed takes 6.6 s, and the bytes 2.1 s.
        send(&mut printer, b'\x0C');
        let mut sent_while_ready = 0;
        for _ in 0..3000 {
            sent_while_ready += u32::from(!printer.is_busy());
            printer.advance(PERIOD, b'\n', true);
            printer.advance(699 * PERIOD, b'\n', false);
        }
        assert_eq!(2019, sent_while_ready);
        print(&mut printer, b"");
        assert_eq!(66 * 24 + 2048, printer.y);
    }
}
