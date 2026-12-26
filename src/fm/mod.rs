//! An emulator of the Yamaha YM2203 (OPN), a sound chip that has three channels of FM synthesis, an SSG, which is a
//! sound generator with the functions of a YM2149, two timers and two I/O ports.
//!
//! Comments refer to the following documents:
//! - The manual: Yamaha, "OPN YM2203 アプリケーションマニュアル" (LSI-1422032), August 1991.
//! - The data sheet: Yamaha, "YM2203" (LSI-2122032), November 1989.
//!
//! They also refer to these measurements of real chips and to this model of the circuit, by the name of their author:
//! - okuyam2y, tests on a PC-8801FH, in pull requests of <https://github.com/MiSTer-devel/PC88_MiSTer>.
//! - jotego, voltages of the outputs of the SSG, in `doc/lab.ods` of <https://github.com/jotego/jt49>.
//! - nukeykt, <https://github.com/nukeykt/YM2203-LLE>, a model that was drawn from photographs of the die.
//!
//! The documents hardly say what the chip does from one period of its clock, φM, to the next. This emulator follows the
//! model of nukeykt, and had the same outputs at the end of each period when both ran the same random programs. Errors
//! of the published model were corrected for this comparison: its clocks do not have the divisions of the manual, and
//! that of the SSG even stands still after a reset. The following is uncertain, or differs from the model:
//! - The bits that the chip does not drive during a read keep an earlier value for some time, as okuyam2y measured
//!   (pull requests 159, 215 and 219). The manual only says that what is read from an FM register is meaningless
//!   (p. 10).
//! - The chip is busy for 16 internal clocks after a write. okuyam2y measured 103 to 107 periods of φM from the write
//!   to the end (pull request 153), and the model takes 108 to 113 from the falling edge of WR.
//! - Address 2D after 2E does not change the divisions. The manual gives those of 2E for both addresses together, but
//!   not the order in which they are written (table 3-3, p. 20).
//! - A read also begins in the middle of a period, but gives the status from the beginning of this period. The flags
//!   can change in between with a division of 3.
//! - With a division of 2, the internal clock changes on the rising edges of φM, as in the model. The data sheet shows
//!   OP-O, which changes with it, on the falling edges (figure A-6, p. 11). They agree on the other divisions.
//! - A port that is an output is read as the levels of its pins, which the circuit around the chip is assumed to pull
//!   low more strongly than the chip pulls them high (data sheet, p. 8).
//! - The level of an envelope has 10 bits, for 96 dB (manual, table 3-9, p. 26). The model keeps it in 16 bits, so that
//!   a carry out of the lower 10, which only a key of the CSM mode can cause, changes the attacks that follow.
//! - A sum of the FM channels that has more than 16 bits is clipped to the nearest limit. The model goes to the
//!   opposite limit, which would be a loud noise and is assumed to be an error.
//! - In the CSM mode, timer A turns the keys of channel 3 on when it starts as well, as in the model. nukeykt's models
//!   of the YM3438 and of the YM2151, which come from the dies of these chips, do the same. The manual says that only
//!   an overflow does this (p. 16). Nemesis, who tested a YM2612, writes that it looks at the mode when the timer
//!   expires and not when it is loaded (<https://gendev.spritesmind.net/forum/viewtopic.php?start=75&t=386>), but
//!   describes no test of the start.
//! - Registers have random values when the chip is powered on, and are zeros here. The chip must be reset for at least
//!   12 internal clocks, which are 72 periods with a division of 6 (data sheet, p. 9). Some registers of the model
//!   survive a shorter reset, and this is not emulated.
//! - A reset clears the levels of the envelopes at once, since the manual says that it clears all registers (p. 15).
//!   The model takes 15 internal clocks to clear all of them, or 27 with an alternating shape of the SSG type (A, B, E
//!   or F), which is longer than the data sheet demands. Its integers also have more bits than the levels, and what
//!   remains in them after any reset can alter the next attack.
//! - The word that is being sent when a reset begins reaches the converter as a whole. In the model, it can be garbled.
//! - Register 21 is for tests of the chip, and must stay at 0 (manual, p. 16). It has no effect here.

mod clock;
mod converter;
mod envelope;
mod operator;
mod phase;
mod ssg;
mod synthesizer;
mod timers;

use crate::ppi::Access;
use clock::{Division, Event, InternalClock, Prescaler, WriteStrobe};
pub use converter::Ym3014;
use ssg::Ssg;
use synthesizer::Synthesizer;
use timers::Timers;

/// How long the bits of a read that the chip does not drive keep their last value, in periods of φM at the frequency of
/// the PC-8801FH, 3.9936 MHz. okuyam2y found that bit 5 of data is gone after 20 to 100 ms, the first of the other bits
/// after 3.0 to 3.9 s, and the last one after 3.8 to 4.4 s. The bits of the status were there after 120 ms and gone
/// after 140 ms, when the test looked again. These times change with the temperature of the chip and from one run to
/// the next. They are fixed choices within the measured ranges here, and all bits but bit 5 fade together.
mod retention {
    const MILLISECOND: u64 = 3994;
    pub const DATA: u64 = 4000 * MILLISECOND;
    pub const DATA_BIT_5: u64 = 60 * MILLISECOND;
    pub const STATUS: u64 = 130 * MILLISECOND;
    /// The time since these bits were last renewed up to which a read of the status renews them again. Reads every 5 ms
    /// kept all of them but one, and reads every 20 ms kept none, so this limit is an assumption.
    pub const STATUS_RENEWAL: u64 = 10 * MILLISECOND;
}

/// The bits of the status register that are not those of the timers (manual, table 2-2, p. 14).
mod status {
    pub const BUSY: u8 = 1 << 7;
    pub const UNUSED: u8 = 0b0111_1100;
}

/// The number of slots, each of which takes an internal clock in a sample.
const SLOTS: usize = 12;
/// The number of internal clocks for which the chip is busy after a write.
const BUSY_CLOCKS: u8 = 16;

/// An I/O port of the chip.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Port {
    A,
    B,
}

/// A Yamaha YM2203.
///
/// The circuit around the chip sets the levels of its inputs, then runs it for as long as they last with [`Self::run`].
/// Periods begin with a falling edge of φM, and the outputs are those at the end of the last one that it ran. A write
/// only begins in the middle of the next period, since a processor with the same clock begins it on a rising edge.
#[derive(Clone, Debug)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Ym2203 {
    access: Access,
    /// Whether the write has yet to begin, in the middle of the next period.
    is_write_starting: bool,
    is_reset: bool,
    /// The levels that the circuit around the chip drives on the pins of the ports.
    inputs: [u8; 2],
    /// The number of periods that the chip has run.
    time: u64,

    /// The last byte that was written, which remains on the internal bus, and the time at which it was.
    written_byte: u8,
    write_time: u64,
    /// The status, as it was when the last read began.
    status: u8,
    /// The last byte that was read from the data port, which remains in the unused bits of the status, and the time at
    /// which it was last renewed.
    read_byte: u8,
    read_time: u64,

    prescaler: Prescaler,
    ssg: Ssg,

    clock: InternalClock,
    /// The level of IC in the last period, and on the last rising edge of the internal clock.
    was_reset: bool,
    is_fm_reset: bool,
    /// The latch from which the FM part takes the bytes that are written.
    latch: u8,
    address_strobe: WriteStrobe,
    data_strobe: WriteStrobe,
    /// The last address that belongs to the FM part, and whether it is still selected.
    address: u8,
    is_selected: bool,
    /// The register below 30 to write on the next internal clock, and its data.
    write: Option<(u8, u8)>,
    /// The last data, and whether it is written to the selected register, from 30 on, whenever its slot reaches it.
    data: u8,
    is_writing: bool,
    /// The number of internal clocks before the chip stops being busy.
    busy_clocks: u8,
    /// The position of the internal clock in the sample.
    position: usize,
    /// The number of internal clocks since the sum of a sample was complete.
    clocks_since_sum: u8,
    timers: Timers,
    synthesizer: Synthesizer,
    /// The last word that the converter has taken.
    word: u16,
}

impl Default for Ym2203 {
    /// Returns a chip that was just powered on, with nothing connected to its ports, which have pull-up resistors. Its
    /// state is not defined until it is reset.
    fn default() -> Self {
        Self {
            access: Access::default(),
            is_write_starting: false,
            is_reset: false,
            inputs: [0xFF; 2],
            time: 0,
            written_byte: 0,
            write_time: 0,
            status: 0,
            read_byte: 0,
            read_time: 0,
            prescaler: Prescaler::default(),
            ssg: Ssg::default(),
            clock: InternalClock::default(),
            was_reset: false,
            is_fm_reset: false,
            latch: 0,
            address_strobe: WriteStrobe::default(),
            data_strobe: WriteStrobe::default(),
            address: 0,
            is_selected: false,
            write: None,
            data: 0,
            is_writing: false,
            busy_clocks: 0,
            position: 0,
            clocks_since_sum: u8::MAX,
            timers: Timers::default(),
            synthesizer: Synthesizer::default(),
            word: synthesizer::SILENCE,
        }
    }
}

impl Ym2203 {
    /// Sets the levels of the bus of the processor. The address is that on A0, which is low for the address of a
    /// register or the status, and high for data.
    pub fn set_bus(&mut self, access: Access) {
        let is_read_start = access.is_read && !self.access.is_read;
        self.is_write_starting =
            access.is_write && (self.is_write_starting || !self.access.is_write);
        self.access = access;
        if !is_read_start {
            return;
        }
        if access.address & 1 != 0 {
            self.read_byte = self.read_data();
            self.read_time = self.time;
        } else if self.time - self.read_time <= retention::STATUS_RENEWAL {
            self.read_time = self.time;
        }
        // The status does not change for as long as it is read.
        let is_kept = self.time - self.read_time < retention::STATUS;
        let remnant = if is_kept { self.read_byte & status::UNUSED } else { 0 };
        let busy = if self.busy_clocks > 0 { status::BUSY } else { 0 };
        self.status = busy | remnant | self.timers.flags();
    }

    /// Sets the level of IC, which resets the chip while it is active.
    pub fn set_reset(&mut self, is_active: bool) {
        self.is_reset = is_active;
    }

    /// Sets the levels that the circuit around the chip drives on the pins of a port, with `1` for high and for those
    /// that it does not drive.
    pub fn set_inputs(&mut self, port: Port, levels: u8) {
        self.inputs[port as usize] = levels;
    }

    /// Returns the byte that the chip drives on the data bus, during a read.
    pub fn read(&self) -> Option<u8> {
        let is_data = self.access.address & 1 != 0;
        self.access.is_read.then(|| if is_data { self.read_data() } else { self.status })
    }

    fn read_data(&self) -> u8 {
        let age = self.time - self.write_time;
        let kept_bits = match age {
            _ if age < retention::DATA_BIT_5 => 0xFF,
            _ if age < retention::DATA => !(1 << 5),
            _ => 0,
        };
        self.ssg.read(self.inputs, self.written_byte & kept_bits)
    }

    /// Returns the levels that the chip drives on the pins of a port, if it is an output. Only a write or a reset can
    /// change them, in its first period.
    pub fn output(&self, port: Port) -> Option<u8> {
        self.ssg.output(port as usize)
    }

    /// Returns the voltages of the analog outputs A, B and C, relative to those of silent channels.
    pub fn analog_outputs(&self) -> [f32; 3] {
        self.ssg.voltages()
    }

    /// Returns the word that the converter of the FM part, a [`Ym3014`], took last. It takes one per sample, on the
    /// falling edge of SH.
    pub fn fm_output(&self) -> u16 {
        self.word
    }

    /// Returns whether the chip requests an interrupt, by pulling IRQ low.
    pub fn irq(&self) -> bool {
        self.timers.flags() != 0
    }

    /// Returns the number of periods after which IRQ can change at the earliest, or `None` if this takes a change of
    /// the inputs. The circuit around the chip does not have to look at IRQ until then.
    pub fn time_to_irq(&self) -> Option<u64> {
        if !self.is_idle() {
            return Some(1);
        }
        if self.irq() {
            return None;
        }
        // The next count is less than a sample away.
        let samples = self.timers.counts_to_flag()?.saturating_sub(1);
        Some(samples * SLOTS as u64 * self.prescaler.division().period() + 1)
    }

    /// Returns whether no write or reset is in progress or about to take effect.
    fn is_idle(&self) -> bool {
        let is_reset =
            self.is_reset || self.was_reset || self.is_fm_reset || self.clock.is_stopped();
        let is_writing = self.access.is_write || self.write.is_some();
        !is_reset
            && !is_writing
            && self.prescaler.is_idle()
            && self.address_strobe.is_idle()
            && self.data_strobe.is_idle()
    }

    /// Runs the chip with constant inputs for the given number of periods of φM, or until IRQ, an analog output or the
    /// word of the converter changes. Returns the number of periods that have passed.
    pub fn run(&mut self, periods: u64) -> u64 {
        let outputs = |chip: &Self| (chip.irq(), chip.ssg.levels(), chip.word);
        let initial_outputs = outputs(self);
        let mut elapsed = 0;
        while elapsed < periods && outputs(self) == initial_outputs {
            elapsed += if self.is_idle() {
                self.run_idle(periods - elapsed)
            } else {
                self.run_period();
                1
            };
        }
        elapsed
    }

    /// Runs the chip for the given number of periods, or until an output changes, while no access or reset is in
    /// progress. The outputs may also be the same when it stops earlier. Returns the number of periods that have
    /// passed.
    fn run_idle(&mut self, limit: u64) -> u64 {
        let division = self.prescaler.division();
        let edges = self.edges_to_fm_output();
        let mut periods = limit.min(self.clock.periods_to_edge(division, edges));

        // The SSG and the FM part are independent, and only change on the edges of their clocks.
        let levels = self.ssg.levels();
        let mut time = self.prescaler.time_to_ssg_clock();
        while time <= periods {
            self.ssg.run_half_period(false, None);
            self.ssg.run_half_period(true, None);
            if self.ssg.levels() != levels {
                periods = time;
            }
            time += division.ssg_period();
        }
        self.prescaler.skip(periods);
        self.ssg.run_half_period(self.prescaler.ssg_clock(true), None);

        for _ in 0..self.clock.skip(division, periods) {
            self.run_clock();
        }
        self.take_word();
        self.time += periods;
        periods
    }

    /// Returns the number of edges of the internal clock until the FM part can change IRQ or the word. The timers set
    /// their flags at the beginning of clocks 5 and 6 after a sum, and the converter takes the word in the middle of
    /// clock 9.
    fn edges_to_fm_output(&self) -> u64 {
        // A clock begins with a falling edge.
        let is_high = u64::from(self.clock.is_high());
        match 2 * u64::from(self.clocks_since_sum) + is_high {
            edge @ ..10 => 10 - edge,
            edge @ ..12 => 12 - edge,
            edge @ ..19 => 19 - edge,
            _ => 2 * (15 - self.position as u64) - is_high,
        }
    }

    fn run_period(&mut self) {
        let Access { address, data, is_read, is_write } = self.access;
        // RD prevails over WR.
        let is_write = is_write && !is_read;
        let is_address_write = is_write && address & 1 == 0;
        let is_data_write = is_write && address & 1 != 0 && !self.is_reset;
        let previous_latch = self.latch;
        self.time += 1;
        if is_write {
            self.written_byte = data;
            self.write_time = self.time;
            self.latch = data;
        }
        if self.is_reset {
            self.latch = 0;
        }
        // What changes on the edge with which a write begins still depends on the byte that was in the latch before.
        let is_write_starting = std::mem::take(&mut self.is_write_starting);
        let latch = if is_write_starting { previous_latch } else { self.latch };

        // The internal clock only follows the prescaler in the next period.
        let division = self.prescaler.division();
        self.prescaler.clock(self.is_reset);
        if self.is_reset {
            self.ssg.reset();
        } else if is_address_write {
            self.ssg.select(data);
        }
        let ssg_data = is_data_write.then_some(data);
        let first_ssg_data = ssg_data.filter(|_| !is_write_starting);
        self.ssg.run_half_period(self.prescaler.ssg_clock(false), first_ssg_data);
        self.prescaler.select(latch, is_address_write, self.is_reset);
        self.ssg.run_half_period(self.prescaler.ssg_clock(true), ssg_data);

        if self.is_reset && !self.was_reset && self.clock.reset() {
            self.falling_edge(previous_latch, false);
        }
        self.address_strobe.clock();
        self.data_strobe.clock();
        self.run_fm_half_period(division, previous_latch, self.was_reset);
        self.address_strobe.request(is_address_write && !self.is_reset);
        self.data_strobe.request(is_data_write);
        self.run_fm_half_period(division, latch, self.is_reset);
        self.was_reset = self.is_reset;
    }

    /// Runs the FM part for half a period, given the latch of the bus and whether IC is active.
    fn run_fm_half_period(&mut self, division: Division, latch: u8, is_reset: bool) {
        match self.clock.run_half_period(division) {
            Some(Event::RisingEdge) => {
                self.address_strobe.rising_edge();
                self.data_strobe.rising_edge();
                self.is_fm_reset = self.was_reset;
                self.take_word();
            }
            Some(Event::FallingEdge) => self.falling_edge(latch, is_reset),
            Some(Event::RepeatedSerialClock) => {
                let half_clock = 2 * self.position + usize::from(self.clock.is_high());
                self.synthesizer.repeat_bit(half_clock);
            }
            None => {}
        }
    }

    /// Lets the converter take the word on the rising edge of the internal clock on which SH falls.
    fn take_word(&mut self) {
        if self.clock.is_high() && self.clocks_since_sum == 9 {
            self.word = self.synthesizer.word();
        }
    }

    fn falling_edge(&mut self, latch: u8, is_reset: bool) {
        if let Some((register, data)) = self.write.take() {
            self.timers.write(register, data);
            self.synthesizer.write_mode(register, data);
        }
        self.run_clock();

        let was_selected = self.is_selected;
        let is_data = self.data_strobe.falling_edge();
        if is_data {
            self.data = latch;
            self.write = was_selected.then_some((self.address, latch));
        }
        if self.address_strobe.falling_edge() {
            self.is_writing = false;
            self.is_selected = latch >= 0x20;
            if self.is_selected {
                self.address = latch;
            }
        }
        self.is_writing |= is_data && was_selected;

        if is_reset {
            self.busy_clocks = 0;
        }
        // Another write does not make the chip busy for longer, unless it takes effect right at the end.
        if is_data && self.busy_clocks == 0 {
            self.busy_clocks = BUSY_CLOCKS;
        }

        if self.is_fm_reset {
            self.is_selected = false;
            self.is_writing = false;
            self.timers.reset();
        }
    }

    /// Runs one internal clock.
    fn run_clock(&mut self) {
        let position = (self.position + 1) % SLOTS;
        self.position = if self.is_fm_reset { 0 } else { position };
        // The sum has all slots at position 10. The chip counts with a shift register, which a reset does not clear.
        self.clocks_since_sum =
            if self.position == 10 { 0 } else { self.clocks_since_sum.saturating_add(1) };
        if self.timers.clock(self.clocks_since_sum == 5, self.clocks_since_sum == 6) {
            self.synthesizer.key_on_csm();
        }
        if self.is_fm_reset {
            self.synthesizer.reset(position);
        } else {
            let write = self.is_writing.then_some((self.address, self.data));
            self.synthesizer.clock(position, write);
        }
        self.busy_clocks = self.busy_clocks.saturating_sub(1);
    }
}
