//! Cassette tapes, and a recorder that plays and records them for the cassette interface of a computer such as the NEC
//! PC-8001.
//!
//! A [`Tape`] holds the signal of a cassette. It can be read from four kinds of files, and written to two of them:
//! - T88 images describe a tape as a sequence of data, of tones and of silence, with the time that each one takes.
//!   See [`Tape::from_t88`] and [`Tape::to_t88`].
//! - CMT images only hold the bytes of a tape. The tones are put back where N-BASIC records them. See
//!   [`Tape::from_cmt`].
//! - CSW images hold the time between the edges of the signal, in samples. See [`Tape::from_csw`] and [`Tape::to_csw`].
//! - WAV files are audio recordings of a tape, whose signal goes through the circuit that connects the PC-8001 or the
//!   PC-8001mkII to a cassette recorder. See [`Tape::from_wav`].
//!
//! [`Tape::from_file`] tells them apart by their contents.

mod check;
mod cmt;
mod connector;
mod csw;
mod t88;
mod wav;

use crate::circuits::serial::RESET_DURATION;
pub use check::Check;
pub(crate) use connector::Connector;
pub use csw::CswError;
use std::f64::consts::PI;
use std::fmt;
use std::ops::Range;
pub use t88::T88Error;
pub use wav::{
    channel_count, InputCircuit, WavError, MAX_LOAD_LEVEL, NORMAL_LOAD_LEVEL, OUTPUT_TIME_CONSTANT,
};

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
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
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
    /// Bytes, each with one start bit, 8 data bits and 2 stop bits at 600 baud, which is how N-BASIC records them.
    Data(Vec<u8>),
    /// Bytes in the same format at 1200 baud, which is the other rate of the PC-8001mkII.
    FastData(Vec<u8>),
}

impl Tape {
    /// The number of units of time of the signal in a second, which is the frequency of the CPU clock of the PC-8001.
    /// The signal of its cassette interface only changes every 832 units, or a multiple of that.
    pub const RATE: u32 = 3_993_600;

    /// The maximum duration of a tape in seconds, which is that of one side of a C-120 cassette (see
    /// [`Self::side_duration`]). The readers of all formats refuse a longer one, as the signal that a damaged file
    /// describes may not fit in memory.
    const MAX_DURATION: u32 = 120 * 63 / 2;

    /// The common cassettes, by the minutes that both sides last together according to their names, such as C-60.
    ///
    /// Those of 30 minutes or more are in the standard series of Sony and TDK around 1980
    /// (<https://compactcassettes.jp/sony/sonychf011.html>, <https://compactcassettes.jp/tdk/tdkd211.html>). A shop for
    /// microcomputers in Akihabara, which also sold the PC-8001, listed those up to 30 minutes (advertisement of RAM,
    /// 月刊マイコン, October 1979, p. 161).
    pub const CASSETTES: [u32; 8] = [10, 15, 20, 30, 46, 60, 90, 120];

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
    /// other file is taken for a CMT image, which does not. The signal of a WAV file goes through the given circuit, at
    /// the normal load level.
    pub fn from_file(file: &[u8], circuit: InputCircuit) -> Result<Self, FileError> {
        if t88::is_t88(file) {
            Self::from_t88(file).map_err(FileError::T88)
        } else if csw::is_csw(file) {
            Self::from_csw(file).map_err(FileError::Csw)
        } else if wav::is_wav(file) {
            Self::from_wav(file, circuit, NORMAL_LOAD_LEVEL, None).map_err(FileError::Wav)
        } else {
            Self::from_cmt(file).ok_or(FileError::Cmt)
        }
    }

    /// Returns a tape whose signal is alternately low and high for the given durations, starting with low, in units
    /// of [`Tape::RATE`].
    pub fn from_intervals(intervals: Vec<u64>) -> Self {
        Self { intervals }
    }

    /// Returns the duration of a side of a cassette in units of [`Tape::RATE`], given the minutes in its name.
    ///
    /// It is 5% longer than this name says. The tape of a C-60 has a length of 90 m, that of a C-90 of 135 m, and that
    /// of a C-120 of 180 m (Heinz Ritter, "Tape Questions - Tape Answers", BASF, 1971, table 4), of which 47.6 mm pass
    /// in a second. The other cassettes are taken to have as much tape for each minute.
    fn side_duration(minutes: u32) -> u64 {
        u64::from(minutes) * 63 * u64::from(Self::RATE) / 2
    }

    /// Returns a blank side of a cassette, given the minutes in its name.
    pub fn blank(minutes: u32) -> Self {
        Self { intervals: vec![Self::side_duration(minutes)] }
    }

    /// Adds silence up to the end of a side of the shortest common cassette that the tape fits on, as images usually
    /// end with the last program.
    pub fn fit_cassette(mut self) -> Self {
        let duration = self.duration();
        let mut sides = Self::CASSETTES.into_iter().map(Self::side_duration);
        // The readers accept less than a second more than the longest side.
        let silence = sides.find(|side| *side >= duration).map_or(0, |side| side - duration);
        match self.intervals.last_mut() {
            Some(last) => *last += silence,
            None => self.intervals.push(silence),
        }
        self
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
                    // The 8251 needs a 1 before a start bit, and the machine always sends one before data. If there is
                    // silence instead, its last 3 ticks are a 1, from an odd one on, where a 1 makes the signal high.
                    // The end of the silence looks like a start bit, which the 8251 discards if it then finds this 1.
                    let start = (ticks.len() / 2 * 2).saturating_sub(3);
                    for tick in &mut ticks[start..] {
                        tick.get_or_insert(true);
                    }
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
                // Silence begins with a change, which ends the last interval of the tone before it.
                None => level != (index > 0 && ticks[index - 1].is_some()),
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
    /// The signal is read as the computer with the given circuit does (see [`crate::pc8001`]). It measures the interval
    /// between two changes with a counter that has 16 periods per tick (IC77). The receive clock of the 8251 is derived
    /// from this counter, so it follows the speed of the tape.
    ///
    /// Both rates have the same tones, so nothing but the bytes tells them apart. Those at 1200 baud soon lack a stop
    /// bit when they are read at 600 baud, and the other way around. A series of bytes is therefore at 1200 baud if it
    /// goes on for longer at this rate.
    ///
    /// As noise can look like a few bytes, a short series at 1200 baud is only taken for data if the signal changes as
    /// often from each start bit to the next as the bits in between make it. In 36 recordings of real tapes, this is
    /// the case of all but 2 of the 21,641 pairs of bytes at this rate, and of 68 of the 223,583 pairs that data at 600
    /// baud and noise give.
    fn areas(&self, circuit: InputCircuit) -> Vec<Area> {
        const COUNTER_PERIOD: u64 = Tape::TICK / 16;
        /// The shortest series of bytes that is taken for data at 1200 baud without this check, which fails if there is
        /// another number of stop bits.
        const MIN_FAST_BYTES: usize = 8;

        let mut time = 0;
        let count_periods = |interval: &u64| {
            let start = (time + RESET_DURATION) / COUNTER_PERIOD;
            time += interval;
            (time / COUNTER_PERIOD).saturating_sub(start)
        };
        let lengths: Vec<u64> = self.intervals.iter().map(count_periods).collect();

        let mut slow = receive(&lengths, Self::BIT_TICKS, |length| circuit.clocks(length));
        // Only the PC-8001mkII receives data at 1200 baud, with a clock that is twice as fast.
        let mut fast = receive(&lengths, Self::FAST_BIT_TICKS, |length| {
            InputCircuit::PC8001_MK2.clocks(2 * length)
        });
        fast.retain(|fast| {
            let mut others = overlapping(&slow, &fast.range);
            // The last byte at the wrong rate does not count, as it can be made of the end of one at the right rate and
            // of the tone after it.
            if fast.is_regular {
                others.all(|slow| slow.last_start - slow.range.start < fast.range.len())
            } else {
                let length = fast.last_start - fast.range.start;
                fast.bytes.len() >= MIN_FAST_BYTES && others.all(|slow| slow.range.len() < length)
            }
        });
        slow.retain(|slow| overlapping(&fast, &slow.range).next().is_none());

        let slow = slow.into_iter().map(|slow| (slow.range, Area::Data(slow.bytes)));
        let fast = fast.into_iter().map(|fast| (fast.range, Area::FastData(fast.bytes)));
        let mut data: Vec<_> = slow.chain(fast).collect();
        data.sort_unstable_by_key(|(range, _)| range.start);

        // Anything else is a tone or silence, which lasts for as long as it does not change. The receive clock at 600
        // baud has two cycles per tick.
        let tones = |lengths: &[u64]| -> Vec<Area> {
            let clocks = lengths.iter().flat_map(|length| {
                let (last, new) = circuit.clocks(*length);
                std::iter::repeat_n(tone(*length), last + new)
            });
            let clocks: Vec<_> = clocks.collect();
            let runs = clocks.chunk_by(|tone, next| tone == next).map(|run| {
                let ticks = run.len().div_ceil(2) as u32;
                match run[0] {
                    None => Area::Blank(ticks),
                    Some(false) => Area::Space(ticks),
                    Some(true) => Area::Mark(ticks),
                }
            });
            runs.collect()
        };
        let mut areas = vec![];
        let mut position = 0;
        for (range, area) in data {
            areas.extend(tones(&lengths[position..range.start]));
            areas.push(area);
            position = range.end;
        }
        areas.extend(tones(&lengths[position..]));

        areas
    }
}

/// Returns the tone of an interval, given its length in periods of the counter. One of less than 24 periods is a 1, and
/// a longer one is a 0. One of 64 periods or more, which is twice that of a 0, is taken for silence here, while the
/// machine receives a 0.
fn tone(length: u64) -> Option<bool> {
    match length {
        0..24 => Some(true),
        24..64 => Some(false),
        _ => None,
    }
}

/// Bytes that follow each other on a tape.
struct Series {
    bytes: Vec<u8>,
    /// The intervals that they are made of.
    range: Range<usize>,
    /// The first interval of the last byte.
    last_start: usize,
    /// Whether there are several bytes, and as many intervals from each start bit to the next as the bits in between
    /// make.
    is_regular: bool,
}

/// Returns the bytes that the 8251 receives, given the lengths of the intervals in periods of the counter, the number
/// of ticks in a bit, and the clocks that an interval gives, as in [`InputCircuit::clocks`].
///
/// A byte without a stop bit is left out, and the 8251 goes on from the middle of that bit. So is a byte that does not
/// begin with a change from 1 to 0, such as those that a tone of 1200 Hz gives.
fn receive(
    lengths: &[u64],
    bit_ticks: usize,
    clocks: impl Fn(u64) -> (usize, usize),
) -> Vec<Series> {
    // The interval whose tone is the data of the 8251, at each of its clocks.
    let mut samples = lengths.windows(2).enumerate().flat_map(|(index, pair)| {
        let (last, new) = clocks(pair[1]);
        std::iter::repeat_n(index, last).chain(std::iter::repeat_n(index + 1, new))
    });
    let is_mark = |index: usize| tone(lengths[index]) == Some(true);

    let mut all: Vec<Series> = vec![];
    let mut was_mark = true;
    while let Some(start) = samples.next() {
        let has_start = std::mem::replace(&mut was_mark, is_mark(start));
        if was_mark {
            continue;
        }
        // The start bit is checked in its middle. The other bits are read in theirs, up to the first stop bit.
        let Some(middle) = samples.nth(7) else { break };
        was_mark = is_mark(middle);
        if was_mark {
            continue;
        }
        let bits: Vec<usize> = samples.by_ref().skip(15).step_by(16).take(9).collect();
        let Some(stop) = bits.get(8).copied() else { break };
        was_mark = is_mark(stop);
        if !has_start || !was_mark {
            continue;
        }
        // The machine receives the 0 of silence during the next interval. If the start bit is made of it, the byte
        // begins there.
        let start = start + usize::from(tone(lengths[start]).is_none());

        let byte = (0..8).fold(0, |byte, bit| byte | u8::from(is_mark(bits[bit])) << bit);
        // The second stop bit ends 1.5 bits after the middle of the first one, unless the next byte begins before.
        let end = lengths.len().min(stop + 3 * bit_ticks / 2 - 1);
        let end = (stop..end).find(|index| !is_mark(*index)).unwrap_or(end);
        match all.last_mut() {
            // The next byte can begin a little later, but not after silence.
            Some(series)
                if start < series.range.end + bit_ticks
                    && lengths[series.range.end..start]
                        .iter()
                        .all(|length| tone(*length).is_some()) =>
            {
                // A 1 is made of as many intervals as it has ticks, and a 0 of half as many. The two stop bits are 1s.
                let last = series.bytes[series.bytes.len() - 1];
                let length = (11 + 2 + last.count_ones() as usize) * bit_ticks / 2;
                series.is_regular = (series.is_regular || series.bytes.len() == 1)
                    && start - series.last_start == length;
                series.bytes.push(byte);
                (series.last_start, series.range.end) = (start, end);
            }
            _ => all.push(Series {
                bytes: vec![byte],
                range: start..end,
                last_start: start,
                is_regular: false,
            }),
        }
    }

    all
}

/// Returns the series that overlap with a range, out of some that are in the order of the tape.
fn overlapping<'a>(all: &'a [Series], range: &Range<usize>) -> impl Iterator<Item = &'a Series> {
    let Range { start, end } = *range;
    let first = all.partition_point(|series| series.range.end <= start);
    all[first..].iter().take_while(move |series| series.range.start < end)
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
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub enum Mode {
    #[default]
    Stop,
    /// Plays the tape from its current position, and stops at its end.
    Play,
    /// Records over the tape from its current position, and stops at its end. What comes after the recording stays.
    Record,
    /// Winds the tape back, and stops at its beginning.
    Rewind,
    /// Winds the tape forwards, and stops at its end.
    FastForward,
}

/// A cassette recorder, which plays a tape to the cassette interface of a computer, or records its signal on it. A tape
/// without any length stands for no cassette.
///
/// The tape is only played or recorded while the computer lets the motor run, through the remote control plug. It
/// starts and stops at once here. Recordings of real tapes lack the first 0.2 to 0.5 s of the signal after a start, and
/// their tape moved on by about 0.2 s after a stop.
///
/// The tape can be wound at any time, as on the data recorders of NEC: a label on the PC-DR330 says that its FF and REW
/// keys turn the motor while the remote control is off (<https://www.msx.org/wiki/NEC_PC-DR330>). The computer gets no
/// signal meanwhile.
#[derive(Default)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Recorder {
    tape: Tape,
    mode: Mode,
    /// Whether the pause key is down, which holds the tape in play and in record. It is taken to have no effect on
    /// winding, as on the CCR-81 of Tandy, which has the same keys (Owner's Manual, p. 8), and to stay down until it is
    /// pressed again, whatever the other keys do.
    pub is_paused: bool,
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
    /// The position from which the tape is wound, and for how long, so that the steps in which time passes do not
    /// matter.
    wind_start: u64,
    wind_time: u64,
    /// Whether something was recorded since the tape was put in the recorder, or since it was last saved.
    is_modified: bool,
}

impl Recorder {
    /// The speed of the tape in play, in mm/s.
    const TAPE_SPEED: f64 = 47.625;
    /// The radius of the hubs of a cassette in mm (ECMA-34, 3rd edition, 1976, p. 11).
    const HUB_RADIUS: f64 = 11.0;
    /// The thickness of the tape of a C-60 in mm. Longer cassettes have thinner tape, and shorter ones only have less
    /// of it (National Diet Library, 国立国会図書館資料デジタル化の手引 録音資料編, 2018, p. 9).
    const C60_THICKNESS: f64 = 0.018;
    /// The turns per second of the reel that takes up the tape while it is wound. This was measured in videos of the
    /// PC-6081 (<https://www.youtube.com/watch?v=URpPRwqOGps>) and of the PC-6082
    /// (<https://www.youtube.com/watch?v=_KrIa_lCMl0>). It winds a C-60 in 92 s, and Matsushita gives 90 s for a data
    /// recorder of that time (RQ-8200 Service Manual, p. 1).
    const REEL_SPEED: f64 = 8.6;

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

    /// Returns the duration of the tape in units of [`Tape::RATE`].
    pub fn duration(&self) -> u64 {
        self.duration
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
        (self.wind_start, self.wind_time) = (self.position, 0);
        self.mode = mode;
    }

    /// Moves the head to another position of the tape.
    fn seek(&mut self, position: u64) {
        let intervals = &self.tape.intervals;
        if position < self.position {
            // At the beginning of the tape, the head is on the first interval, even if this one is empty.
            let mut distance = self.position - position;
            while self.interval > 0 && self.time <= distance {
                distance -= self.time;
                self.interval -= 1;
                self.time = intervals[self.interval];
            }
            self.time -= distance;
        } else {
            self.time += position - self.position;
            while let Some(interval) = intervals.get(self.interval).filter(|&&n| n <= self.time) {
                self.time -= interval;
                self.interval += 1;
            }
        }
        self.position = position;
    }

    /// Winds the tape for some time.
    ///
    /// The reel that takes it up turns at a constant speed, so the tape moves faster as this reel fills. A side that is
    /// longer than that of a C-60 has thinner tape, which takes the same space.
    fn wind(&mut self, duration: u64) {
        let seconds = |time: u64| time as f64 / f64::from(Tape::RATE);
        self.wind_time += duration;
        let is_forward = self.mode == Mode::FastForward;
        let start = if is_forward { self.wind_start } else { self.duration - self.wind_start };

        let c60_duration = Tape::side_duration(60);
        let thickness =
            Self::C60_THICKNESS * (seconds(c60_duration) / seconds(self.duration)).min(1.0);
        // From the side, the tape is a ring around the hub. This is the tape per mm² of it, in seconds of play.
        let density = 1.0 / (thickness * Self::TAPE_SPEED);
        let hub = PI * Self::HUB_RADIUS.powi(2) * density;
        let radius = ((seconds(start) + hub) / (PI * density)).sqrt()
            + Self::REEL_SPEED * seconds(self.wind_time) * thickness;
        let wound = (PI * radius.powi(2) * density - hub) * f64::from(Tape::RATE);

        let wound = (wound as u64).clamp(start, self.duration);
        self.seek(if is_forward { wound } else { self.duration - wound });
        if wound == self.duration {
            self.mode = Mode::Stop;
        }
    }

    /// Lets time pass, in units of [`Tape::RATE`], with the given state of the motor control and of the signal that
    /// the computer sends. Returns the signal that the recorder sends to the computer while it plays the tape, and the
    /// time until this signal changes.
    ///
    /// The recorder sends nothing while it records, since an ordinary one only connects its earphone output when it
    /// plays (Tandy CCR-81 Service Manual, p. 4). NEC's data recorders are assumed to do the same.
    pub fn advance(
        &mut self,
        duration: u64,
        is_motor_on: bool,
        input: bool,
    ) -> Option<(bool, u64)> {
        match self.mode {
            Mode::Stop => {}
            // Without a cassette, nothing ends that would release the keys.
            _ if self.duration == 0 => {}
            Mode::Rewind | Mode::FastForward => self.wind(duration),
            _ if !is_motor_on || self.is_paused => {}
            Mode::Play => {
                self.seek((self.position + duration).min(self.duration));
                if let Some(interval) = self.tape.intervals.get(self.interval) {
                    return Some((self.interval % 2 == 1, interval - self.time));
                }
                // The recorder stops by itself at the end of the tape.
                self.mode = Mode::Stop;
            }
            Mode::Record if self.position >= self.duration => self.set_mode(Mode::Stop),
            // The motor can stop at the moment when the signal changes, before anything is recorded of it.
            Mode::Record if duration == 0 => {}
            Mode::Record => {
                let duration = duration.min(self.duration - self.position);
                self.position += duration;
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
pub(crate) mod tests {
    use super::*;
    use test_case::test_case;

    /// Returns the bytes of a tape that a computer with the given circuit receives.
    pub(crate) fn bytes(tape: &Tape, circuit: InputCircuit) -> Vec<u8> {
        let data = tape.areas(circuit).into_iter().filter_map(|area| match area {
            Area::Data(bytes) | Area::FastData(bytes) => Some(bytes),
            _ => None,
        });
        data.flatten().collect()
    }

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
        let ticks = |tape: &Tape| -> Vec<u64> {
            tape.intervals().iter().map(|interval| interval / Tape::TICK).collect()
        };
        // The signal rises at once, so the low level that every tape begins with does not last, and the first half
        // period is twice as long, as the signal is already high where a 1 would force it to be. A byte of zeros is
        // then 9 bits of the lower tone, between the higher tone of the marks and of its own stop bits.
        let expected = [vec![0, 2, 1, 1], vec![2; 36], vec![1; 16 + 4]].concat();
        assert_eq!(expected, ticks(&tape));
        assert_eq!(96 * Tape::TICK, tape.duration());

        // Silence does not extend the last interval of a tone. Before data, it ends with 3 ticks of a 1, so that the
        // start bit has two intervals of 2 ticks as after any other 1.
        let data = [vec![2, 2], vec![1; 4], vec![2; 14], vec![1; 8]].concat();
        for (mark, silence, expected) in
            [(0, 10, vec![7, 1, 1, 1]), (0, 11, vec![7, 1, 1, 1]), (2, 10, vec![0, 2, 7, 1, 1, 1])]
        {
            let areas = [Area::Mark(mark), Area::Blank(silence), Area::FastData(vec![0x01])];
            let expected = [expected, data.clone()].concat();
            assert_eq!(expected, ticks(&Tape::from_areas(&areas))[..expected.len()]);
        }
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
    #[test_case(InputCircuit::PC8001)]
    #[test_case(InputCircuit::PC8001_MK2)]
    fn rates(circuit: InputCircuit) {
        let all: Vec<u8> = (0..=255).collect();
        let long = [vec![0x00; 20], vec![0xFF; 20], vec![0x55; 20], vec![0xD3; 9], all];
        let short = (0..=255u8).flat_map(|byte| {
            let other = byte.wrapping_mul(29);
            [vec![byte, other], vec![other, byte, !byte]]
        });
        for data in long.into_iter().chain(short) {
            let areas = [
                Area::Space(400),
                Area::Mark(100),
                Area::FastData(data.clone()),
                Area::Mark(100),
                Area::Data(data.clone()),
                Area::Mark(100),
            ];
            let tape = Tape::from_areas(&areas);
            assert_same_areas(&areas, &tape.areas(circuit));
            assert_same_areas(
                &areas,
                &Tape::from_t88(&tape.to_t88(circuit)).unwrap().areas(circuit),
            );
            assert_eq!(data.repeat(2), bytes(&tape, circuit));
        }
    }

    /// The areas that make a signal are found again in it.
    #[test_case(InputCircuit::PC8001)]
    #[test_case(InputCircuit::PC8001_MK2)]
    fn areas_from_signal(circuit: InputCircuit) {
        let tape = Tape::from_areas(&areas());
        assert_same_areas(&areas(), &tape.areas(circuit));
    }

    /// A byte is also found if the signal is lost during the stop bits before it, as the machine still receives a 1
    /// until the next change.
    #[test_case(InputCircuit::PC8001)]
    #[test_case(InputCircuit::PC8001_MK2)]
    fn bytes_after_dropout(circuit: InputCircuit) {
        let tape = Tape::from_areas(&[
            Area::Mark(100),
            Area::Data(vec![0x05, 0x4A, 0x51]),
            Area::Mark(100),
        ]);
        let mut recording = tape.clone();
        // These bytes do not have two 1 bits in a row, and their last bit is a 0, so the stop bits are the only runs of
        // 16 intervals of a tick after the tone that precedes them.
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
        assert_eq!(b"\x05\x4A\x51"[..], bytes(&recording, circuit));
    }

    /// A long interval is received as a 0, which can be that of a start bit. The silence before the byte is kept.
    #[test_case(InputCircuit::PC8001)]
    #[test_case(InputCircuit::PC8001_MK2)]
    fn silence(circuit: InputCircuit) {
        let ticks = [vec![1; 10], vec![100, 40], vec![1; 4], vec![2; 8], vec![1; 40]].concat();
        let tape = Tape::from_intervals(ticks.iter().map(|ticks| ticks * Tape::TICK).collect());
        let areas = tape.areas(circuit);
        assert_eq!([Area::Mark(10), Area::Blank(100), Area::Data(vec![0x90])], areas[..3]);

        // It is kept between two bytes, but for the 1 before the second one.
        let tape = Tape::from_areas(&[Area::Data(vec![1]), Area::Blank(100), Area::Data(vec![2])]);
        let expected = [Area::Data(vec![1]), Area::Blank(97), Area::Mark(3), Area::Data(vec![2])];
        assert_eq!(expected.to_vec(), tape.areas(circuit));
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
        assert_eq!(bytes(&tape, InputCircuit::PC8001), bytes(&recording, InputCircuit::PC8001));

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
        assert_eq!(bytes(&tape, InputCircuit::PC8001), bytes(&recording, InputCircuit::PC8001));
    }

    /// The format of a file is found from its header. One that begins like that of another format is not taken for
    /// a CMT image, even if it cannot be read.
    #[test]
    fn file_formats() {
        let tape = Tape::from_areas(&areas());
        let read = |file: &[u8]| Tape::from_file(file, InputCircuit::PC8001);
        assert_eq!(Tape::from_cmt(b"\xD3\xD3"), read(b"\xD3\xD3").ok());
        assert_eq!(
            Tape::from_t88(&tape.to_t88(InputCircuit::PC8001)).unwrap(),
            read(&tape.to_t88(InputCircuit::PC8001)).unwrap()
        );
        assert_eq!(Ok(tape.clone()), read(&tape.to_csw()));
        let recording = wav::tests::recording(&tape, 44_100);
        for circuit in [InputCircuit::PC8001, InputCircuit::PC8001_MK2] {
            assert_eq!(
                Tape::from_wav(&recording, circuit, NORMAL_LOAD_LEVEL, None).unwrap(),
                Tape::from_file(&recording, circuit).unwrap()
            );
        }
        let header = read(b"PC-8801 Tape Image(T88)");
        assert_eq!(Err(FileError::T88(T88Error::Header)), header);
        let header = read(b"Compressed Square Wave");
        assert_eq!(Err(FileError::Csw(CswError::Header)), header);
        assert_eq!(Err(FileError::Wav(WavError::Format)), read(b"RIFF"));
        // More bytes than a tape can hold, which are those of another kind of file.
        assert_eq!(Err(FileError::Cmt), read(&[0; 210_000]));
    }

    /// Winds a tape of some seconds back to its beginning.
    fn rewind(recorder: &mut Recorder) {
        recorder.set_mode(Mode::Rewind);
        recorder.advance(u64::from(Tape::RATE), true, false);
        assert_eq!((Mode::Stop, 0), (recorder.mode(), recorder.position()));
    }

    /// A recorder plays back what it has recorded, and only while the motor is on.
    #[test]
    fn recorder() {
        let signal = Tape::from_areas(&areas());
        let levels = |tape: &Tape| -> Vec<bool> {
            let intervals = tape.intervals().iter().enumerate();
            intervals.flat_map(|(index, n)| vec![index % 2 == 1; (n / 16) as usize]).collect()
        };

        let mut recorder = Recorder::new(Tape::from_intervals(vec![signal.duration()]));
        recorder.set_mode(Mode::Record);
        for level in levels(&signal) {
            recorder.advance(16, true, level);
            recorder.advance(16, false, !level);
        }
        assert_eq!(signal, recorder.tape());

        rewind(&mut recorder);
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

        // A recording that ends where the tape has the same level, which it extends, then one that stops at the end of
        // the tape.
        rewind(&mut recorder);
        recorder.set_mode(Mode::Record);
        recorder.advance(120, true, true);
        assert_eq!(vec![0, 150, 30, 220, 100, 100], recorder.tape().intervals());
        recorder.advance(1000, true, false);
        assert_eq!(vec![0, 120, 480], recorder.tape().intervals());
    }

    /// The position and the duration are sums of intervals, whatever the recorder does.
    #[test]
    fn position() {
        let mut recorder = Recorder::new(Tape::from_intervals(vec![0, 100, 30, 250, 1, 80]));
        let modes = [Mode::Play, Mode::Record, Mode::Play, Mode::Stop, Mode::Record];
        for step in 0..200 {
            if step % 67 == 66 {
                rewind(&mut recorder);
            }
            recorder.set_mode(modes[step / 7 % modes.len()]);
            recorder.advance(step as u64 * 13 % 40, step % 5 != 0, step % 3 == 0);
            let passed: u64 = recorder.tape.intervals[..recorder.interval].iter().sum();
            assert_eq!(passed + recorder.time, recorder.position(), "step {step}");
            assert_eq!(recorder.tape().duration(), recorder.duration(), "step {step}");
        }
    }

    /// The tape is wound faster and faster, whether the motor is on or not. The seconds that this takes do not depend
    /// on the direction, nor on the steps in which time passes.
    #[test_case(1, 4.7)]
    #[test_case(5, 20.9)]
    #[test_case(30, 88.8)]
    #[test_case(45, 131.4)]
    fn winding(minutes: u64, seconds: f64) {
        const RATE: u64 = Tape::RATE as u64;
        let tape = Tape::from_intervals(vec![RATE / 50; minutes as usize * 60 * 50]);
        let mut recorder = Recorder::new(tape);
        for (mode, end) in [(Mode::FastForward, minutes * 60 * RATE), (Mode::Rewind, 0)] {
            recorder.set_mode(mode);
            let mut steps = 0;
            while recorder.mode() == mode {
                assert_eq!(None, recorder.advance(Tape::TICK, false, true));
                steps += 1;
                if steps == Tape::TICK_RATE {
                    // The first second moves the tape by 12.6 s, or by 12.5 s if it is thinner.
                    let distance = recorder.position().abs_diff(minutes * 60 * RATE - end);
                    assert!((124..=127).contains(&(distance * 10 / RATE)), "{distance}");
                }
            }
            assert_eq!(end, recorder.position());
            let time = f64::from(steps) / f64::from(Tape::TICK_RATE);
            assert!((time - seconds).abs() < 0.1, "{time}");
        }
        assert!(!recorder.is_modified());
    }

    /// The pause key holds the tape in play and in record until it is pressed again, but not while it is wound.
    #[test]
    fn pause() {
        let mut recorder = Recorder::new(Tape::from_intervals(vec![100; 6]));
        recorder.set_mode(Mode::Play);
        assert_eq!(Some((true, 50)), recorder.advance(150, true, false));
        recorder.is_paused = true;
        for mode in [Mode::Play, Mode::Stop, Mode::Record] {
            recorder.set_mode(mode);
            assert_eq!(None, recorder.advance(100, true, true));
            assert_eq!((mode, 150), (recorder.mode(), recorder.position()));
        }
        assert!(!recorder.is_modified());
        rewind(&mut recorder);
        recorder.set_mode(Mode::Play);
        assert_eq!(None, recorder.advance(50, true, false));
        recorder.is_paused = false;
        assert_eq!(Some((false, 50)), recorder.advance(50, true, false));
    }

    /// A recording stops at the end of the tape, whose images can still be read.
    #[test]
    fn end_of_tape() {
        let mut recorder = Recorder::new(Tape::blank(120));
        recorder.set_mode(Mode::Record);
        let end = u64::from(Tape::MAX_DURATION) * u64::from(Tape::RATE);
        recorder.advance(end - 1, true, true);
        assert_eq!(Mode::Record, recorder.mode());
        recorder.advance(2, true, true);
        assert_eq!(end, recorder.position());
        recorder.clear_modified();
        recorder.advance(1, true, false);
        assert_eq!((Mode::Stop, end), (recorder.mode(), recorder.position()));
        assert!(!recorder.is_modified());
        assert_eq!([0, end], recorder.tape().intervals());
        assert!(Tape::from_t88(&recorder.tape().to_t88(InputCircuit::PC8001)).is_ok());
        assert!(Tape::from_csw(&recorder.tape().to_csw()).is_ok());
    }

    /// The keys stay down without a cassette, until another one is pressed.
    #[test]
    fn no_cassette() {
        let mut recorder = Recorder::default();
        for mode in [Mode::Play, Mode::Rewind, Mode::FastForward] {
            recorder.set_mode(mode);
            assert_eq!(None, recorder.advance(Tape::RATE.into(), true, false));
            assert_eq!((mode, 0), (recorder.mode(), recorder.position()));
        }
        assert_eq!(Tape::default(), recorder.tape());
    }

    /// A tape gets the length of the shortest cassette that it fits on, once.
    #[test]
    fn cassettes() {
        let minute = 60 * u64::from(Tape::RATE);
        for (intervals, expected) in [
            (vec![], Some(vec![5 * minute + minute / 4])),
            // The tape of a C-30 lasts for longer than 15 minutes.
            (vec![832, 15 * minute], Some(vec![832, 15 * minute + minute * 3 / 4 - 832])),
            (vec![15 * minute, minute], Some(vec![15 * minute, 9 * minute + minute * 3 / 20])),
            (vec![63 * minute + 1], None),
        ] {
            let tape = Tape::from_intervals(intervals.clone()).fit_cassette();
            assert_eq!(expected.unwrap_or(intervals), tape.intervals());
            assert_eq!(tape, tape.clone().fit_cassette());
        }
        for tape in Tape::CASSETTES.map(Tape::blank) {
            assert_eq!(tape, tape.clone().fit_cassette());
            assert_eq!(Ok(&tape), Tape::from_csw(&tape.to_csw()).as_ref());
        }
    }
}
