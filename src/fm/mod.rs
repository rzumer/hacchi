//! An emulator of the Yamaha YM2203 (OPN), a sound chip that has three channels of FM synthesis, an SSG, which is a
//! sound generator with the functions of a YM2149, two timers and two I/O ports. The FM synthesis is yet to come.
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
//! - With a division of 2, the internal clock changes on the rising edges of φM, as in the model. The data sheet shows
//!   OP-O, which changes with it, on the falling edges (figure A-6, p. 11). They agree on the other divisions.
//! - A port that is an output is read as the levels of its pins, which the circuit around the chip is assumed to pull
//!   low more strongly than the chip pulls them high (data sheet, p. 8).
//! - Registers have random values when the chip is powered on, and are zeros here. The chip must be reset for at least
//!   12 internal clocks, which are 72 periods with a division of 6 (data sheet, p. 9). Some registers of the model
//!   survive a shorter reset, and this is not emulated.
//! - Register 21 is for tests of the chip, and must stay at 0 (manual, p. 16). It has no effect here.

mod clock;
mod converter;
mod ssg;
mod timers;

use crate::ppi::Access;
use clock::{Division, Edge, InternalClock, Prescaler, WriteStrobe};
pub use converter::Ym3014;
use ssg::Ssg;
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
/// Periods begin with a falling edge of φM, and the outputs are those at the end of the last one that it ran.
#[derive(Clone, Debug)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Ym2203 {
    access: Access,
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
    address: u8,
    /// The register to write on the next internal clock, and its data.
    write: Option<(u8, u8)>,
    /// The number of internal clocks before the chip stops being busy.
    busy_clocks: u8,
    /// The position of the internal clock in the sample.
    position: usize,
    /// The number of internal clocks since the sum of a sample was complete.
    clocks_since_sum: u8,
    timers: Timers,
}

impl Default for Ym2203 {
    /// Returns a chip that was just powered on, with nothing connected to its ports, which have pull-up resistors. Its
    /// state is not defined until it is reset.
    fn default() -> Self {
        Self {
            access: Access::default(),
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
            write: None,
            busy_clocks: 0,
            position: 0,
            clocks_since_sum: u8::MAX,
            timers: Timers::default(),
        }
    }
}

impl Ym2203 {
    /// Sets the levels of the bus of the processor. The address is that on A0, which is low for the address of a
    /// register or the status, and high for data.
    pub fn set_bus(&mut self, access: Access) {
        let is_read_start = access.is_read && !self.access.is_read;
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
        let is_reset = self.is_reset || self.was_reset || self.is_fm_reset;
        let is_writing = self.access.is_write || self.write.is_some();
        !is_reset
            && !is_writing
            && self.prescaler.is_idle()
            && self.address_strobe.is_idle()
            && self.data_strobe.is_idle()
    }

    /// Runs the chip with constant inputs for the given number of periods of φM, or until IRQ or an analog output
    /// changes. Returns the number of periods that have passed.
    pub fn run(&mut self, periods: u64) -> u64 {
        let outputs = |chip: &Self| (chip.irq(), chip.ssg.levels());
        let initial_outputs = outputs(self);
        let mut elapsed = 0;
        while elapsed < periods && outputs(self) == initial_outputs {
            self.run_period();
            elapsed += 1;
        }
        elapsed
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

        // The internal clock only follows the prescaler in the next period.
        let division = self.prescaler.division();
        self.prescaler.clock(self.is_reset);
        if self.is_reset {
            self.ssg.reset();
        } else if is_address_write {
            self.ssg.select(data);
        }
        let ssg_data = is_data_write.then_some(data);
        self.ssg.run_half_period(self.prescaler.ssg_clock(false), ssg_data);
        self.prescaler.select(self.latch, is_address_write, self.is_reset);
        self.ssg.run_half_period(self.prescaler.ssg_clock(true), ssg_data);

        if self.is_reset && !self.was_reset && self.clock.reset() {
            self.falling_edge(previous_latch, false);
        }
        self.address_strobe.clock();
        self.data_strobe.clock();
        self.run_fm_half_period(division, previous_latch, self.was_reset);
        self.address_strobe.request(is_address_write && !self.is_reset);
        self.data_strobe.request(is_data_write);
        self.run_fm_half_period(division, self.latch, self.is_reset);
        self.was_reset = self.is_reset;
    }

    /// Runs the FM part for half a period, given the latch of the bus and whether IC is active.
    fn run_fm_half_period(&mut self, division: Division, latch: u8, is_reset: bool) {
        match self.clock.run_half_period(division) {
            Some(Edge::Rising) => {
                self.address_strobe.rising_edge();
                self.data_strobe.rising_edge();
                self.is_fm_reset = self.was_reset;
            }
            Some(Edge::Falling) => self.falling_edge(latch, is_reset),
            None => {}
        }
    }

    fn falling_edge(&mut self, latch: u8, is_reset: bool) {
        if let Some((register, data)) = self.write.take() {
            self.timers.write(register, data);
        }
        self.run_clock();

        let is_data = self.data_strobe.falling_edge();
        self.write = is_data.then_some((self.address, latch));
        if self.address_strobe.falling_edge() {
            self.address = latch;
        }

        if is_reset {
            self.busy_clocks = 0;
        }
        // Another write does not make the chip busy for longer, unless it takes effect right at the end.
        if is_data && self.busy_clocks == 0 {
            self.busy_clocks = BUSY_CLOCKS;
        }

        if self.is_fm_reset {
            self.address = 0;
            self.timers.reset();
        }
    }

    /// Runs one internal clock.
    fn run_clock(&mut self) {
        self.position = if self.is_fm_reset { 0 } else { (self.position + 1) % SLOTS };
        // The sum has all slots at position 10. The chip counts with a shift register, which a reset does not clear.
        self.clocks_since_sum =
            if self.position == 10 { 0 } else { self.clocks_since_sum.saturating_add(1) };
        self.timers.clock(self.clocks_since_sum == 5, self.clocks_since_sum == 6);
        self.busy_clocks = self.busy_clocks.saturating_sub(1);
    }
}
