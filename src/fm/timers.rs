//! The two timers of a YM2203. They count up once per sample, or once per 16 samples for timer B, and set their flag
//! when they overflow.

/// The bits of the timers in the status register (manual, table 2-2, p. 14).
const A: u8 = 1 << 0;
const B: u8 = 1 << 1;

/// The positions in register 27 of the bits that start the timers, let them set their flag and reset it (manual,
/// pp. 17-18).
mod control {
    pub const LOAD: u8 = 0;
    pub const ENABLE: u8 = 2;
    pub const RESET: u8 = 4;
}

/// The counts at which the timers overflow.
const LIMIT_A: u16 = 1 << 10;
const LIMIT_B: u16 = 1 << 8;
const PRESCALER_B: u8 = 16;

#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Timers {
    /// Registers 24 to 26, from which the timers count, and register 27.
    start_a: u16,
    start_b: u16,
    control: u8,
    count_a: u16,
    count_b: u16,
    /// The prescaler of timer B, which runs even if the timer does not.
    prescaler: u8,
    /// The timers whose load bit was set when they last counted.
    loaded: u8,
    flags: u8,
}

impl Timers {
    /// Clears the registers and the flags. The counts and the load bits only follow when the timers count.
    pub fn reset(&mut self) {
        let Self { count_a, count_b, loaded, .. } = *self;
        *self = Self { count_a, count_b, loaded, ..Self::default() };
    }

    pub fn write(&mut self, register: u8, data: u8) {
        match register {
            0x24 => self.start_a = u16::from(data) << 2 | self.start_a & 0b11,
            0x25 => self.start_a = self.start_a & !0b11 | u16::from(data & 0b11),
            0x26 => self.start_b = data.into(),
            0x27 => self.control = data,
            _ => {}
        }
    }

    /// Runs one internal clock. The timers count on one of the 12 clocks of a sample, and timer B overflows on the next
    /// one. A flag is not set on the clock that resets it. Returns whether timer A begins a period.
    pub fn clock(&mut self, is_count: bool, is_overflow: bool) -> bool {
        let is_period_start = is_count && self.count();
        if is_overflow && self.count_b == LIMIT_B {
            self.count_b = self.start_b;
            self.flags |= self.control >> control::ENABLE & B;
        }
        self.flags &= !(self.control >> control::RESET);
        self.control &= !((A | B) << control::RESET);
        is_period_start
    }

    /// Makes the timers count. Returns whether timer A begins a period.
    fn count(&mut self) -> bool {
        let loaded = self.control >> control::LOAD & (A | B);
        let was_loaded = std::mem::replace(&mut self.loaded, loaded);
        let mut is_period_start = loaded & A != 0;
        if was_loaded & A == 0 {
            self.count_a = self.start_a;
        } else {
            self.count_a += 1;
            is_period_start = self.count_a == LIMIT_A;
            if is_period_start {
                self.count_a = self.start_a;
                self.flags |= self.control >> control::ENABLE & A;
            }
        }

        self.prescaler = (self.prescaler + 1) % PRESCALER_B;
        if was_loaded & loaded & B == 0 {
            self.count_b = self.start_b;
        } else if self.prescaler == 0 {
            self.count_b += 1;
        }
        is_period_start
    }

    /// Returns the flags at their place in the status register.
    pub fn flags(&self) -> u8 {
        self.flags
    }

    /// Returns how many more times the timers must count at least before one of them sets its flag, as long as software
    /// does not write to their registers. This is 0 while timer B is about to overflow.
    pub fn counts_to_flag(&self) -> Option<u64> {
        let is_set = |bits: u8, timer: u8| bits & timer != 0;
        let load = self.control >> control::LOAD;
        let enabled = self.control >> control::ENABLE;
        let count_a = if is_set(self.loaded, A) { self.count_a } else { self.start_a };
        let count_b = if is_set(self.loaded, B) { self.count_b } else { self.start_b };
        let a = u64::from(LIMIT_A - count_a);
        let b = u64::from(LIMIT_B - count_b) * u64::from(PRESCALER_B) - u64::from(self.prescaler);
        let is_a_running = is_set(enabled, A) && is_set(load | self.loaded, A);
        let is_b_running = is_set(enabled & load, B);
        [is_a_running.then_some(a), is_b_running.then_some(b)].into_iter().flatten().min()
    }
}
