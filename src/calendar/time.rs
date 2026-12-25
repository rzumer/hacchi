//! The time counter.

/// The time kept by the chip, which consists of two binary-coded decimal digits for each field
/// unless noted otherwise. There is no year.
///
/// The chip accepts invalid values, but how it counts from them is not documented. Here, a field
/// above its last value rolls over as if it had reached it, and a digit from A to F counts up to F
/// before it carries.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Time {
    /// The second (00 to 59).
    pub second: u8,
    /// The minute (00 to 59).
    pub minute: u8,
    /// The hour (00 to 23).
    pub hour: u8,
    /// The day of the month (01 to 31).
    pub date: u8,
    /// The day of the week (0 to 6), which starts on Sunday by convention.
    pub day_of_week: u8,
    /// The month in binary (1 to 12).
    pub month: u8,
}

impl Time {
    /// Returns the time held by the 40-bit shift register.
    ///
    /// Some bits of the shift register have no counterpart in the time counter, such as the fourth
    /// bit of the tens of seconds, which never exceed 5. The manual gives them as 0 (section 1-7),
    /// so a 1 that is shifted into one of them is not kept.
    pub(crate) fn from_register(register: u64) -> Self {
        let [second, minute, hour, date, day_of_week_and_month, ..] = register.to_le_bytes();

        Self {
            second: second & 0x7F,
            minute: minute & 0x7F,
            hour: hour & 0x3F,
            date: date & 0x3F,
            day_of_week: day_of_week_and_month & 0x07,
            month: day_of_week_and_month >> 4,
        }
    }

    /// Returns the contents of the 40-bit shift register that match the time.
    pub(crate) fn to_register(self) -> u64 {
        let day_of_week_and_month = self.month << 4 | self.day_of_week & 0x07;
        let Self { second, minute, hour, date, .. } = self;
        u64::from_le_bytes([second, minute, hour, date, day_of_week_and_month, 0, 0, 0])
    }

    /// Advances the time by a second.
    pub(crate) fn advance(&mut self) {
        let is_new_day = self.advance_second() && self.advance_minute() && self.advance_hour();
        if is_new_day {
            self.advance_day_of_week();
            if self.advance_date() {
                self.advance_month();
            }
        }
    }

    /// Advances every field independently from the others.
    pub(crate) fn advance_fields(&mut self) {
        self.advance_second();
        self.advance_minute();
        self.advance_hour();
        self.advance_day_of_week();
        self.advance_date();
        self.advance_month();
    }

    fn advance_second(&mut self) -> bool {
        advance_digits(&mut self.second, 0x00, 0x59)
    }

    fn advance_minute(&mut self) -> bool {
        advance_digits(&mut self.minute, 0x00, 0x59)
    }

    fn advance_hour(&mut self) -> bool {
        advance_digits(&mut self.hour, 0x00, 0x23)
    }

    /// Advances the date, taking the length of months into account, but not leap years. However,
    /// February 29 can be set, and is followed by March 1 (NEC, "Function specifications").
    ///
    /// On the PC-8001 too, February 28 is followed by March 1 (PC-Techknow 8000, 1982, p. 192).
    /// Morrow Designs' manual claims that all months have 31 days on the µPD1990C (p. 41), but it
    /// numbers them from 0 (p. 40), so that the chip takes each short month for the previous one,
    /// which has 31 days.
    fn advance_date(&mut self) -> bool {
        let last_date = match self.month {
            2 => 0x28,
            4 | 6 | 9 | 11 => 0x30,
            _ => 0x31,
        };
        advance_digits(&mut self.date, 0x01, last_date)
    }

    fn advance_day_of_week(&mut self) {
        self.day_of_week = if self.day_of_week >= 6 { 0 } else { self.day_of_week + 1 };
    }

    fn advance_month(&mut self) {
        self.month = if self.month >= 12 { 1 } else { self.month + 1 };
    }
}

/// Advances two binary-coded decimal digits, and returns whether they rolled over.
fn advance_digits(digits: &mut u8, first: u8, last: u8) -> bool {
    let is_last = *digits >= last;
    *digits = match *digits {
        _ if is_last => first,
        digits if digits & 0x0F == 9 => digits + 7,
        digits => digits + 1,
    };

    is_last
}
