//! Cassette tapes, and a recorder that plays and records them for the cassette interface of a computer such as the NEC
//! PC-8001.
//!
//! A [`Tape`] holds the signal of a cassette. It can be read from and written to four kinds of files:
//! - T88 images describe a tape as a sequence of data, of tones and of silence, with the time that each one takes.
//!   See [`Tape::from_t88`] and [`Tape::to_t88`].
//! - CMT images only hold the bytes of a tape. Reading one means putting the tones back where N-BASIC records them,
//!   and writing one leaves them out. See [`Tape::from_cmt`] and [`Tape::to_cmt`].
//! - CSW images hold the time between the edges of the signal, in samples. See [`Tape::from_csw`] and [`Tape::to_csw`].
//! - WAV files are audio recordings of a tape. Reading and writing one goes through the circuits that connect the
//!   PC-8001 to a cassette recorder. See [`Tape::from_wav`] and [`Tape::to_wav`].
//!
//! [`Tape::from_file`] tells them apart by their contents.

mod cmt;
mod csw;
mod t88;
mod wav;

pub use csw::CswError;
use std::fmt;
pub use t88::T88Error;
pub use wav::{WavError, MAX_LOAD_LEVEL, NORMAL_LOAD_LEVEL, OUTPUT_TIME_CONSTANT};

/// An error in a file whose format was found from its contents.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FileError {
    T88(T88Error),
    Csw(CswError),
    Wav(WavError),
    /// The file has no known header, and is too long to be a CMT image.
    Cmt,
}

impl fmt::Display for FileError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            FileError::T88(error) => error.fmt(f),
            FileError::Csw(error) => error.fmt(f),
            FileError::Wav(error) => error.fmt(f),
            FileError::Cmt => f.write_str("its format is not known"),
        }
    }
}

impl std::error::Error for FileError {}

/// The signal of a tape, which is either low or high.
///
/// Data is recorded as a tone of 2400 Hz for a 1, which is also called a mark, and as a tone of 1200 Hz for a 0, or
/// space. A byte is made of a start bit at 0, its bits from the lowest one, and stop bits at 1.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tape {
    /// The durations for which the signal is alternately low and high, starting with low, in units of [`Tape::RATE`].
    intervals: Vec<u64>,
}

/// An area of a tape.
#[derive(Clone, Debug, PartialEq)]
enum Area {
    /// No signal, for a number of ticks.
    Blank(u32),
    /// The tone of a 0, for a number of ticks.
    Space(u32),
    /// The tone of a 1, for a number of ticks.
    Mark(u32),
    /// Bytes, each with one start bit, 8 data bits and 2 stop bits at 600 baud, which is how the PC-8001 records them.
    Data(Vec<u8>),
    /// Bytes in the same format at 1200 baud, which is the other rate of the PC-8001mkII.
    FastData(Vec<u8>),
}

impl Tape {
    /// The number of units of time of the signal in a second, which is the frequency of the CPU clock of the PC-8001.
    /// The signal of its cassette interface only changes every 832 units, or a multiple of that.
    pub const RATE: u32 = 3_993_600;

    /// The maximum duration of a tape in seconds, which is that of one side of a C-180 cassette. The readers of all
    /// formats refuse a longer one, as the signal that a damaged file describes may not fit in memory.
    const MAX_DURATION: u32 = 90 * 60;

    /// The number of ticks of the T88 format in a second. A tick is half a period of 2400 Hz.
    const TICK_RATE: u32 = 4800;
    /// The duration of a tick.
    const TICK: u64 = (Self::RATE / Self::TICK_RATE) as u64;
    /// The number of ticks in a bit at 600 baud, and in a byte with its start bit and 2 stop bits.
    const BIT_TICKS: usize = 8;
    const BYTE_TICKS: usize = 11 * Self::BIT_TICKS;
    /// The same at 1200 baud.
    const FAST_BIT_TICKS: usize = 4;
    const FAST_BYTE_TICKS: usize = 11 * Self::FAST_BIT_TICKS;

    /// Reads a file of any of the supported formats. T88 images, CSW images and WAV files have a header, and any
    /// other file is taken for a CMT image, which does not.
    pub fn from_file(file: &[u8]) -> Result<Self, FileError> {
        if t88::is_t88(file) {
            Self::from_t88(file).map_err(FileError::T88)
        } else if csw::is_csw(file) {
            Self::from_csw(file).map_err(FileError::Csw)
        } else if wav::is_wav(file) {
            Self::from_wav(file, NORMAL_LOAD_LEVEL).map_err(FileError::Wav)
        } else {
            Self::from_cmt(file).ok_or(FileError::Cmt)
        }
    }

    /// Returns a tape whose signal is alternately low and high for the given durations, starting with low, in units
    /// of [`Tape::RATE`].
    pub fn from_intervals(intervals: Vec<u64>) -> Self {
        Self { intervals }
    }

    /// Returns the durations for which the signal is alternately low and high, starting with low.
    pub fn intervals(&self) -> &[u64] {
        &self.intervals
    }

    /// Returns the duration of the tape in units of [`Tape::RATE`].
    pub fn duration(&self) -> u64 {
        self.intervals.iter().sum()
    }

    /// Returns a tape on which the given areas are recorded, with the signal that the PC-8001 makes for them.
    ///
    /// The signal changes at the beginning of every even tick, counted from the start of the tape, which makes a tone
    /// of 1200 Hz for a 0. For a 1, it also goes high at the beginning of every odd tick, which makes 2400 Hz. Both
    /// tones follow the same clock, so one takes over from the other without a shorter or longer interval in between.
    fn from_areas(areas: &[Area]) -> Self {
        // What each tick carries: a mark, a space, or nothing.
        let mut ticks: Vec<Option<bool>> = vec![];
        for area in areas {
            match area {
                Area::Blank(length) => ticks.extend(std::iter::repeat_n(None, *length as usize)),
                Area::Space(length) => {
                    ticks.extend(std::iter::repeat_n(Some(false), *length as usize))
                }
                Area::Mark(length) => {
                    ticks.extend(std::iter::repeat_n(Some(true), *length as usize))
                }
                Area::Data(bytes) | Area::FastData(bytes) => {
                    let is_fast = matches!(area, Area::FastData(_));
                    let bit_ticks = if is_fast { Self::FAST_BIT_TICKS } else { Self::BIT_TICKS };
                    for byte in bytes {
                        // The start bit, the data bits from the lowest one, and 2 stop bits.
                        let frame = u16::from(*byte) << 1 | 0b11 << 9;
                        let bits = (0..11).map(|bit| frame >> bit & 1 != 0);
                        ticks
                            .extend(bits.flat_map(|bit| std::iter::repeat_n(Some(bit), bit_ticks)));
                    }
                }
            }
        }

        let mut intervals = vec![0];
        let mut level = false;
        for (index, tick) in ticks.iter().enumerate() {
            let next_level = match tick {
                // Without a tone, the signal stays where it is.
                None => level,
                // The clock of 2400 Hz rises on even ticks, where the signal changes.
                Some(_) if index % 2 == 0 => !level,
                // It falls on odd ticks, where a 1 forces the signal to be high.
                Some(is_mark) => level || *is_mark,
            };
            if next_level != level {
                level = next_level;
                intervals.push(0);
            }
            *intervals.last_mut().unwrap() += Self::TICK;
        }

        Self { intervals }
    }

    /// Splits the signal into areas, which are runs of bytes, of either tone, and of silence.
    ///
    /// The signal is read like the PC-8001 does. It measures the interval between two changes with a counter that has 16
    /// periods per tick. An interval of less than 24 periods is a 1, and a longer one is a 0. The receive clock of the
    /// 8251 is derived from this counter, with a cycle every 8 periods, so it follows the speed of the tape. An interval
    /// of 64 periods or more is silence.
    ///
    /// Both rates have the same tones, so nothing but the bytes tells them apart. Those at 1200 baud soon lack a stop
    /// bit when they are read at 600 baud, and the other way around. A series of bytes is therefore at 1200 baud if it
    /// goes on for longer at this rate. If it is too short to be sure of that, its tones are returned instead, which
    /// describe its signal as well.
    fn areas(&self) -> Vec<Area> {
        const COUNTER_PERIOD: u64 = Tape::TICK / 16;
        const BIT_CLOCKS: usize = 2 * Tape::BIT_TICKS;
        const FAST_BIT_CLOCKS: usize = 2 * Tape::FAST_BIT_TICKS;
        /// The shortest series of bytes that is taken for data at 1200 baud, as noise can look like a few bytes. The
        /// shortest one in the images of six tapes of the PC-8801 has 9 bytes, noise aside.
        const MIN_FAST_BYTES: usize = 8;

        // The tone during each cycle of the receive clock, if there is one, and whether the 8251 receives a 1 then. The
        // length of an interval is only known at its end, so the 8251 receives its data during the next one.
        let (mut tones, mut data) = (vec![], vec![]);
        let mut time = 0;
        let mut is_last_mark = true;
        for interval in &self.intervals {
            let start = time / COUNTER_PERIOD;
            time += interval;
            let count = time / COUNTER_PERIOD - start;
            let tone = match count {
                0..24 => Some(true),
                24..64 => Some(false),
                _ => None,
            };
            // The clock rises in the middle of its cycles.
            let cycles = (count as usize + 4) / 8;
            tones.extend(std::iter::repeat_n(tone, cycles));
            data.extend(std::iter::repeat_n(is_last_mark, cycles));
            is_last_mark = tone == Some(true);
        }

        let mut areas = vec![];
        let mut position = 0;
        // Bytes are only read from this position on. It is past the first cycle and past each series of unknown rate.
        let mut data_start = 1;
        while position < tones.len() {
            let tone = tones[position];
            // A byte begins with a start bit once a 1 is received. This is still the case after silence that follows the
            // tone of a 1. Each bit is read in its middle, and the first stop bit must be a 1.
            let mut is_start = position >= data_start
                && tone == Some(false)
                && (data[position - 1] || data[position]);
            let delay = data[position..].iter().take_while(|is_mark| **is_mark).count();
            let middle = |bit: usize| position + delay + bit * BIT_CLOCKS + BIT_CLOCKS / 2;
            let is_mark = |bit: usize| data.get(middle(bit)) == Some(&true);
            // The rate does not change in the middle of a series of bytes.
            if is_start && !matches!(areas.last(), Some(Area::Data(_))) {
                let (_, slow_end) = read_series(&tones, &data, position, BIT_CLOCKS);
                let (bytes, end) = read_series(&tones, &data, position, FAST_BIT_CLOCKS);
                // The last byte does not count, as it can be made of the end of one at 600 baud and of the tone after
                // it.
                if end > slow_end + 11 * FAST_BIT_CLOCKS {
                    if bytes.len() >= MIN_FAST_BYTES {
                        areas.push(Area::FastData(bytes));
                        position = end;
                        continue;
                    }
                    is_start = false;
                    data_start = end;
                }
            }
            if is_start && !is_mark(0) && is_mark(9) {
                let byte = (0..8).fold(0, |byte, bit| byte | u8::from(is_mark(bit + 1)) << bit);
                match areas.last_mut() {
                    Some(Area::Data(bytes)) => bytes.push(byte),
                    _ => areas.push(Area::Data(vec![byte])),
                }
                // The next start bit can come a little before or after the end of the second stop bit.
                let mut stop_bits = tones.iter().skip(middle(9)).take(2 * BIT_CLOCKS);
                position = match stop_bits.position(|tone| *tone != Some(true)) {
                    Some(length) => middle(9) + length,
                    None => position + 11 * BIT_CLOCKS,
                };
                continue;
            }

            // Anything else is a tone or silence, which lasts for as long as it does not change.
            let length = tones[position..].iter().take_while(|other| **other == tone).count();
            let ticks = length.div_ceil(2) as u32;
            areas.push(match tone {
                None => Area::Blank(ticks),
                Some(false) => Area::Space(ticks),
                Some(true) => Area::Mark(ticks),
            });
            position += length;
        }

        areas
    }
}

/// Reads the bytes that follow each other from a start bit, given the tone and the data that the 8251 receives during
/// each cycle of a clock, and the number of cycles in a bit. Returns the bytes and the position of their end.
fn read_series(
    tones: &[Option<bool>],
    data: &[bool],
    mut position: usize,
    bit_clocks: usize,
) -> (Vec<u8>, usize) {
    let mut bytes = vec![];
    while tones.get(position) == Some(&Some(false)) {
        let delay = data[position..].iter().take_while(|is_mark| **is_mark).count();
        let middle = |bit: usize| position + delay + bit * bit_clocks + bit_clocks / 2;
        let is_mark = |bit: usize| data.get(middle(bit)) == Some(&true);
        if is_mark(0) || !is_mark(9) {
            break;
        }
        bytes.push((0..8).fold(0, |byte, bit| byte | u8::from(is_mark(bit + 1)) << bit));
        // The next start bit can come a little before or after the end of the second stop bit.
        let mut stop_bits = tones.iter().skip(middle(9)).take(2 * bit_clocks);
        position = match stop_bits.position(|tone| *tone != Some(true)) {
            Some(length) => middle(9) + length,
            None => position + 11 * bit_clocks,
        };
    }

    (bytes, position)
}

impl Area {
    /// Returns the duration of the area in ticks.
    fn ticks(&self) -> u64 {
        match self {
            Area::Blank(ticks) | Area::Space(ticks) | Area::Mark(ticks) => (*ticks).into(),
            Area::Data(bytes) => (bytes.len() * Tape::BYTE_TICKS) as u64,
            Area::FastData(bytes) => (bytes.len() * Tape::FAST_BYTE_TICKS) as u64,
        }
    }
}

/// What a cassette recorder does with its tape.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Mode {
    #[default]
    Stop,
    /// Plays the tape from its current position, and stops at its end.
    Play,
    /// Records over the tape from its current position, and stops 90 minutes from the beginning of the tape. What comes
    /// after the recording stays.
    Record,
}

/// A cassette recorder, which plays a tape to the cassette interface of a computer, or records its signal on it.
///
/// The tape only moves while the computer lets the motor run, through the remote control plug.
#[derive(Default)]
pub struct Recorder {
    tape: Tape,
    mode: Mode,
    /// The position of the head: the interval of the tape that it is on, and the time since the beginning of it.
    interval: usize,
    time: u64,
    /// While recording, the intervals of the tape that the head has yet to reach, from the farthest one to the next
    /// one, and the level of the next one. The recording replaces them as it goes.
    ahead: Vec<u64>,
    is_ahead_high: bool,
    /// The time that the tape takes to reach its current position from its beginning, and to reach its end. These are
    /// sums of its intervals, of which there can be tens of millions.
    position: u64,
    duration: u64,
    /// Whether something was recorded since the tape was put in the recorder.
    is_modified: bool,
}

impl Recorder {
    /// The position at which a recording stops.
    const END: u64 = Tape::MAX_DURATION as u64 * Tape::RATE as u64;

    /// Returns a recorder with the given tape, at its beginning.
    pub fn new(tape: Tape) -> Self {
        Self { duration: tape.duration(), tape, ..Self::default() }
    }

    /// Returns a copy of the tape.
    pub fn tape(&self) -> Tape {
        let mut tape = self.tape.clone();
        Self::join(&mut tape.intervals, &self.ahead, self.is_ahead_high);
        tape
    }

    /// Puts the intervals that a recording has not reached back after those that it has made.
    fn join(intervals: &mut Vec<u64>, ahead: &[u64], is_ahead_high: bool) {
        let Some((next, rest)) = ahead.split_last() else {
            return;
        };
        // Intervals are alternately low and high, so the next one extends the last one if they have the same level.
        let is_last_high = intervals.len() % 2 == 0;
        match intervals.last_mut() {
            Some(last) if is_ahead_high == is_last_high => *last += next,
            _ => intervals.push(*next),
        }
        intervals.extend(rest.iter().rev());
    }

    /// Returns the time that the tape takes to reach its current position from its beginning, in units of
    /// [`Tape::RATE`].
    pub fn position(&self) -> u64 {
        self.position
    }

    /// Returns the duration of the tape in units of [`Tape::RATE`], including what is being recorded.
    pub fn duration(&self) -> u64 {
        self.duration
    }

    /// Goes back to the beginning of the tape, and stops.
    pub fn rewind(&mut self) {
        self.set_mode(Mode::Stop);
        self.interval = 0;
        self.time = 0;
        self.position = 0;
    }

    /// Returns whether something was recorded since the tape was put in the recorder, or since
    /// [`Self::clear_modified`].
    pub fn is_modified(&self) -> bool {
        self.is_modified
    }

    /// Forgets that something was recorded, once the tape is saved.
    pub fn clear_modified(&mut self) {
        self.is_modified = false;
    }

    /// Returns what the recorder is doing.
    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// Changes what the recorder is doing.
    pub fn set_mode(&mut self, mode: Mode) {
        if mode == self.mode {
            return;
        }

        let intervals = &mut self.tape.intervals;
        if self.mode == Mode::Record {
            Self::join(intervals, &self.ahead, self.is_ahead_high);
            self.ahead.clear();
        }
        if mode == Mode::Record {
            // The signal is recorded from here on, as an interval that starts with the level of the current one. The
            // rest of that one and those that follow are set aside.
            let next = (self.interval + 1).min(intervals.len());
            self.ahead = intervals.split_off(next);
            self.ahead.reverse();
            intervals.resize(self.interval + 1, 0);
            self.ahead.push(intervals[self.interval].saturating_sub(self.time));
            self.is_ahead_high = self.interval % 2 == 1;
            intervals[self.interval] = self.time;
        }
        self.mode = mode;
    }

    /// Lets time pass, in units of [`Tape::RATE`], with the given state of the motor control and of the signal that
    /// the computer sends. Returns the signal that the recorder sends to the computer while it plays the tape, and the
    /// time until this signal changes.
    pub fn advance(
        &mut self,
        duration: u64,
        is_motor_on: bool,
        input: bool,
    ) -> Option<(bool, u64)> {
        if !is_motor_on {
            return None;
        }

        match self.mode {
            Mode::Stop => {}
            Mode::Play => {
                self.position = (self.position + duration).min(self.duration);
                self.time += duration;
                while let Some(interval) = self.tape.intervals.get(self.interval) {
                    if self.time < *interval {
                        return Some((self.interval % 2 == 1, interval - self.time));
                    }
                    self.time -= interval;
                    self.interval += 1;
                }
                // The recorder stops by itself at the end of the tape.
                self.time = 0;
                self.mode = Mode::Stop;
            }
            Mode::Record if self.position >= Self::END => self.set_mode(Mode::Stop),
            // The motor can stop at the moment when the signal changes, before anything is recorded of it.
            Mode::Record if duration == 0 => {}
            Mode::Record => {
                let duration = duration.min(Self::END - self.position);
                self.position += duration;
                self.duration = self.duration.max(self.position);
                self.is_modified = true;
                // Intervals are alternately low and high.
                if input != (self.interval % 2 == 1) {
                    self.interval += 1;
                    self.time = 0;
                    self.tape.intervals.push(0);
                }
                self.time += duration;
                self.tape.intervals[self.interval] = self.time;

                // The recording takes the place of what was there for as long as it lasts.
                let mut erased = duration;
                while let Some(next) = self.ahead.last_mut() {
                    if *next > erased {
                        *next -= erased;
                        break;
                    }
                    erased -= *next;
                    self.ahead.pop();
                    self.is_ahead_high = !self.is_ahead_high;
                }
            }
        }

        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn areas() -> Vec<Area> {
        vec![
            Area::Space(400),
            Area::Mark(100),
            Area::Data(b"\xD3\xD3\xD3name\x00\xFF".to_vec()),
            Area::Mark(40),
            Area::Data(vec![0x55, 0xAA]),
            Area::Mark(30),
            Area::Blank(1000),
        ]
    }

    /// The signal only changes after one or two ticks while there is a tone, and bytes take 88 ticks.
    #[test]
    fn signal() {
        let tape = Tape::from_areas(&[Area::Mark(4), Area::Data(vec![0x00]), Area::Mark(4)]);
        let ticks: Vec<_> = tape.intervals().iter().map(|interval| interval / Tape::TICK).collect();
        // The signal rises at once, so the low level that every tape begins with does not last, and the first half
        // period is twice as long, as the signal is already high where a 1 would force it to be. A byte of zeros is
        // then 9 bits of the lower tone, between the higher tone of the marks and of its own stop bits.
        let expected = [vec![0, 2, 1, 1], vec![2; 36], vec![1; 16 + 4]].concat();
        assert_eq!(expected, ticks);
        assert_eq!(96 * Tape::TICK, tape.duration());
    }

    /// Asserts that areas are the same, but for the tick where a tone begins or ends. That depends on the level of the
    /// signal at that point, which may only change a tick or two later.
    pub(super) fn assert_same_areas(expected: &[Area], areas: &[Area]) {
        assert_eq!(expected.len(), areas.len(), "{areas:?}");
        for (expected, area) in expected.iter().zip(areas) {
            match (expected, area) {
                (Area::Data(expected), Area::Data(bytes))
                | (Area::FastData(expected), Area::FastData(bytes)) => assert_eq!(expected, bytes),
                _ => {
                    assert_eq!(
                        std::mem::discriminant(expected),
                        std::mem::discriminant(area),
                        "{areas:?}"
                    );
                    assert!(expected.ticks().abs_diff(area.ticks()) <= 2, "{areas:?}");
                }
            }
        }
        let duration = |areas: &[Area]| areas.iter().map(Area::ticks).sum::<u64>();
        assert_eq!(duration(expected), duration(areas));
    }

    /// Data at 1200 baud is told apart from data at 600 baud, whatever the bytes are.
    #[test]
    fn rates() {
        let all: Vec<u8> = (0..=255).collect();
        for bytes in [vec![0x00; 20], vec![0xFF; 20], vec![0x55; 20], vec![0xD3; 9], all] {
            let areas = [
                Area::Space(400),
                Area::Mark(100),
                Area::FastData(bytes.clone()),
                Area::Mark(100),
                Area::Data(bytes.clone()),
                Area::Mark(100),
            ];
            let tape = Tape::from_areas(&areas);
            assert_same_areas(&areas, &tape.areas());
            assert_same_areas(&areas, &Tape::from_t88(&tape.to_t88()).unwrap().areas());
            assert_eq!(bytes.repeat(2), tape.to_cmt());
        }
    }

    /// The areas that make a signal are found again in it.
    #[test]
    fn areas_from_signal() {
        let tape = Tape::from_areas(&areas());
        assert_same_areas(&areas(), &tape.areas());
    }

    /// A byte is also found if the signal is lost during the stop bits before it, as the machine still receives a 1 until
    /// the next change.
    #[test]
    fn bytes_after_dropout() {
        let tape = Tape::from_areas(&[
            Area::Mark(100),
            Area::Data(vec![0x07, 0x4C, 0xF1]),
            Area::Mark(100),
        ]);
        let mut recording = tape.clone();
        // The stop bits are the only runs of 16 intervals of a tick in these bytes, after the tone that precedes them.
        let is_stop = |intervals: &[u64]| intervals.iter().all(|interval| *interval == Tape::TICK);
        let mut index = 101;
        let mut count = 0;
        while count < 2 {
            if is_stop(&recording.intervals[index..index + 16]) {
                recording.intervals.splice(index + 3..index + 16, [13 * Tape::TICK]);
                count += 1;
            }
            index += 1;
        }
        assert_eq!(tape.duration(), recording.duration());
        assert_eq!(b"\x07\x4C\xF1", &recording.to_cmt()[..]);
    }

    /// Bytes are also found if every change of tone is spread over two intervals of 1.5 ticks, which is common in
    /// recordings of real tapes.
    #[test]
    fn bytes_from_recorded_signal() {
        let tape = Tape::from_areas(&areas());
        let mut recording = tape.clone();
        for index in 1..recording.intervals.len() {
            let pair = &mut recording.intervals[index - 1..=index];
            if pair[0] + pair[1] == 3 * Tape::TICK {
                pair.fill(3 * Tape::TICK / 2);
            }
        }
        assert_eq!(tape.to_cmt(), recording.to_cmt());

        // The last change before a start bit can also be lost, along with the one that follows it. This makes a single
        // interval out of three.
        let mut recording = tape.clone();
        let mut index = 2;
        while index < recording.intervals.len() {
            let intervals = &mut recording.intervals;
            if intervals[index - 2..=index] == [Tape::TICK, Tape::TICK, 2 * Tape::TICK] {
                intervals.splice(index - 2..=index, [7 * Tape::TICK / 2]);
            }
            index += 1;
        }
        assert!(recording.intervals.len() < tape.intervals.len());
        assert_eq!(tape.to_cmt(), recording.to_cmt());
    }

    /// The format of a file is found from its header. One that begins like that of another format is not taken for
    /// a CMT image, even if it cannot be read.
    #[test]
    fn file_formats() {
        let tape = Tape::from_areas(&areas());
        assert_eq!(Tape::from_cmt(b"\xD3\xD3"), Tape::from_file(b"\xD3\xD3").ok());
        assert_eq!(
            Tape::from_t88(&tape.to_t88()).unwrap(),
            Tape::from_file(&tape.to_t88()).unwrap()
        );
        assert_eq!(Ok(tape.clone()), Tape::from_file(&tape.to_csw()));
        let recording = tape.to_wav(44_100);
        assert_eq!(
            Tape::from_wav(&recording, NORMAL_LOAD_LEVEL).unwrap(),
            Tape::from_file(&recording).unwrap()
        );
        let header = Tape::from_file(b"PC-8801 Tape Image(T88)");
        assert_eq!(Err(FileError::T88(T88Error::Header)), header);
        let header = Tape::from_file(b"Compressed Square Wave");
        assert_eq!(Err(FileError::Csw(CswError::Header)), header);
        assert_eq!(Err(FileError::Wav(WavError::Format)), Tape::from_file(b"RIFF"));
        // More bytes than a tape can hold, which are those of another kind of file.
        assert_eq!(Err(FileError::Cmt), Tape::from_file(&[0; 300_000]));
    }

    /// A recorder plays back what it has recorded, and only while the motor is on.
    #[test]
    fn recorder() {
        let signal = Tape::from_areas(&areas());
        let levels = |tape: &Tape| -> Vec<bool> {
            let intervals = tape.intervals().iter().enumerate();
            intervals.flat_map(|(index, n)| vec![index % 2 == 1; (n / 16) as usize]).collect()
        };

        let mut recorder = Recorder::default();
        recorder.set_mode(Mode::Record);
        for level in levels(&signal) {
            recorder.advance(16, true, level);
            recorder.advance(16, false, !level);
        }
        assert_eq!(signal, recorder.tape());

        recorder.rewind();
        recorder.set_mode(Mode::Play);
        let played: Vec<_> = levels(&signal)
            .iter()
            .map_while(|_| recorder.advance(16, true, false))
            .map(|(level, _)| level)
            .collect();
        // The level of an interval is played from its second step on, as the first one moves the head onto it.
        assert_eq!(levels(&signal)[1..], played);
    }

    /// A recording replaces what was on the tape for as long as it lasts, and leaves what comes after.
    #[test]
    fn record_over() {
        // Low for 100, high for 100, and so on.
        let mut recorder = Recorder::new(Tape::from_intervals(vec![100; 6]));
        recorder.set_mode(Mode::Play);
        recorder.advance(150, true, false);

        // The recording begins in the middle of a high interval, and ends in the middle of the next high one.
        recorder.set_mode(Mode::Record);
        assert_eq!(vec![100; 6], recorder.tape().intervals());
        assert!(!recorder.is_modified());
        recorder.advance(30, true, false);
        recorder.advance(170, true, true);
        assert!(recorder.is_modified());
        assert_eq!(vec![100, 50, 30, 220, 100, 100], recorder.tape().intervals());
        recorder.set_mode(Mode::Stop);
        assert_eq!(vec![100, 50, 30, 220, 100, 100], recorder.tape().intervals());

        assert_eq!(350, recorder.position());

        // Playing goes on from where the recording ended.
        recorder.set_mode(Mode::Play);
        assert_eq!(Some((true, 1)), recorder.advance(49, true, false));
        assert_eq!(Some((false, 100)), recorder.advance(1, true, false));
        assert_eq!(None, recorder.advance(1, false, false));

        // It stops at the end of the tape.
        recorder.advance(1000, true, false);
        assert_eq!(Mode::Stop, recorder.mode());
        assert_eq!(recorder.tape().duration(), recorder.position());

        // A recording that ends where the tape has the same level, which it extends, then one that goes past the end of
        // the tape.
        recorder.rewind();
        recorder.set_mode(Mode::Record);
        recorder.advance(120, true, true);
        assert_eq!(vec![0, 150, 30, 220, 100, 100], recorder.tape().intervals());
        recorder.advance(1000, true, false);
        assert_eq!(vec![0, 120, 1000], recorder.tape().intervals());
    }

    /// The position and the duration are sums of intervals, whatever the recorder does.
    #[test]
    fn position() {
        let mut recorder = Recorder::new(Tape::from_intervals(vec![0, 100, 30, 250, 1, 80]));
        let modes = [Mode::Play, Mode::Record, Mode::Play, Mode::Stop, Mode::Record];
        for step in 0..200 {
            if step % 67 == 66 {
                recorder.rewind();
            }
            recorder.set_mode(modes[step / 7 % modes.len()]);
            recorder.advance(step as u64 * 13 % 40, step % 5 != 0, step % 3 == 0);
            let passed: u64 = recorder.tape.intervals[..recorder.interval].iter().sum();
            assert_eq!(passed + recorder.time, recorder.position(), "step {step}");
            assert_eq!(recorder.tape().duration(), recorder.duration(), "step {step}");
        }
    }

    /// A recording stops at the end of the tape, whose images can still be read.
    #[test]
    fn end_of_tape() {
        // Intervals that are rounded up to a tick.
        let mut recorder = Recorder::new(Tape::from_intervals(vec![Tape::TICK * 7 / 2; 100]));
        recorder.set_mode(Mode::Play);
        recorder.advance(Tape::TICK * 350, true, false);
        recorder.set_mode(Mode::Record);
        let end = u64::from(Tape::MAX_DURATION) * u64::from(Tape::RATE);
        recorder.advance(end, true, true);
        recorder.advance(1, true, false);
        assert_eq!(Mode::Stop, recorder.mode());
        assert_eq!(end, recorder.position());
        assert_eq!(end, recorder.tape().duration());
        assert!(Tape::from_t88(&recorder.tape().to_t88()).is_ok());
        assert!(Tape::from_csw(&recorder.tape().to_csw()).is_ok());

        // Nothing is recorded from there on.
        recorder.clear_modified();
        recorder.set_mode(Mode::Record);
        recorder.advance(1, true, true);
        assert_eq!(Mode::Stop, recorder.mode());
        assert!(!recorder.is_modified());
        assert_eq!(end, recorder.tape().duration());
    }
}
