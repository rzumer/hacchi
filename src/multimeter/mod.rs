//! An emulator of the HP 3438A, a digital multimeter of 3½ digits with an HP-IB (IEEE-488) interface.
//!
//! Page, table and figure numbers are those of its Operating and Service Manual (HP part number 03438-90002). The
//! controller of the bus can start a measurement and read it, but only the front panel chooses the function and the
//! range (p. 3-11).
//!
//! The multimeter has no error: the display is the input, rounded to the nearest digit. The talk only and test modes,
//! the inputs at the back and the reading hold probe are not emulated.

mod interface;

use crate::clock::{Duration, MICROSECOND, MILLISECOND};
use crate::ieee488::Lines;
use interface::{Interface, MESSAGE_LENGTH};
use std::fmt::{self, Display, Formatter};
use std::ops::RangeInclusive;

/// The durations of the phases of a measurement (p. 8-5): the least time that the converter spends on the
/// cancellation of its offsets, the integration of the input, the time that the integrator then settles for, and the
/// time that it takes to discharge from the highest reading of a range.
const AUTO_ZERO_TIME: Duration = 100 * MILLISECOND;
const RUN_UP_TIME: Duration = 100 * MILLISECOND;
const HOLD_TIME: Duration = 1600 * MICROSECOND;
const RUN_DOWN_TIME: Duration = 200 * MILLISECOND;
/// The time that a reading takes to be available to the HP-IB board (table 3-2). With the durations above, there are
/// 2.4 to 4.7 readings per second, as the specifications give (table 1-2).
const OUTPUT_TIME: Duration = 9 * MILLISECOND;

/// The highest reading in digits, and that of the range of 1200 V (table 1-1).
const MAX_DIGITS: u16 = 1999;
const MAX_DIGITS_1200_V: u16 = 1199;
/// The reading below which the automatic ranging goes to the next lower range (p. 3-1).
const DOWN_RANGE_DIGITS: u16 = 180;

/// The quantity that the multimeter measures. Its code in the messages is its position here, from 1 (figure 3-14).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub enum Function {
    #[default]
    DcVoltage,
    AcVoltage,
    DcCurrent,
    AcCurrent,
    Resistance,
}

/// The range switches of the front panel, from left to right. Most of them are shared by the ranges of several units,
/// such as 200 mV, 200 µA and 200 Ω.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub enum RangeSwitch {
    /// 20 Ω or 20 mV DC.
    Ohms20,
    /// 200 mV, 200 µA or 200 Ω.
    Milli200,
    /// 2 V, 2 mA or 2 kΩ.
    Unit2,
    /// 20 V, 20 mA or 20 kΩ.
    Unit20,
    /// 200 V, 200 mA or 200 kΩ.
    Unit200,
    /// 1200 V, 2000 mA or 2000 kΩ.
    Unit2000,
    Megohms20,
    /// The multimeter chooses the range of a voltage or of a resistance.
    #[default]
    Auto,
}

impl Function {
    /// Returns the power of ten of the first digit of the display in V, A or Ω, with the given range switch.
    fn exponent(self, switch: RangeSwitch) -> i32 {
        switch as i32
            + match self {
                Self::DcVoltage | Self::AcVoltage => -2,
                Self::DcCurrent | Self::AcCurrent => -5,
                Self::Resistance => 1,
            }
    }

    /// Returns the exponents of the ranges that the function has (table 3-1). The specifications do not include that of
    /// 20 mV DC, but table 8-2 does.
    fn exponents(self) -> RangeInclusive<i32> {
        match self {
            Self::DcVoltage => -2..=3,
            Self::AcVoltage => -1..=3,
            Self::DcCurrent | Self::AcCurrent => -4..=0,
            Self::Resistance => 1..=7,
        }
    }

    /// Returns the exponents of the ranges that the multimeter can choose by itself, if it can (figure 3-2).
    fn automatic_exponents(self) -> Option<RangeInclusive<i32>> {
        match self {
            Self::DcVoltage | Self::AcVoltage => Some(-1..=3),
            Self::DcCurrent | Self::AcCurrent => None,
            Self::Resistance => Some(1..=7),
        }
    }
}

/// A reading of the multimeter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Reading {
    function: Function,
    is_negative: bool,
    /// The digits of the display without their decimal point, or `None` for an overload.
    digits: Option<u16>,
    /// The power of ten of the first digit, in V, A or Ω.
    exponent: i32,
}

impl Reading {
    /// Returns the unit that is lit next to the display, and its power of ten.
    fn unit_with_exponent(&self) -> (&'static str, i32) {
        match self.function {
            Function::DcVoltage | Function::AcVoltage if self.exponent < 0 => ("mV", -3),
            Function::DcVoltage | Function::AcVoltage => ("V", 0),
            Function::DcCurrent | Function::AcCurrent if self.exponent < -3 => ("µA", -6),
            Function::DcCurrent | Function::AcCurrent => ("mA", -3),
            Function::Resistance if self.exponent < 3 => ("Ω", 0),
            Function::Resistance if self.exponent < 7 => ("kΩ", 3),
            Function::Resistance => ("MΩ", 6),
        }
    }

    /// Returns the unit that is lit next to the display.
    pub fn unit(&self) -> &'static str {
        self.unit_with_exponent().0
    }

    /// Returns the message that gives the reading on the bus: the value in V, A or Ω, and the code of the function
    /// (figure 3-14). An overload has the exponent 9 and random digits, which are zeros here (p. 3-11).
    fn message(&self) -> [u8; MESSAGE_LENGTH] {
        let sign = if self.is_negative { '-' } else { '+' };
        let (digits, exponent) = match self.digits {
            Some(digits) => (digits, self.exponent),
            None => (1000, 9),
        };
        let (first, others) = (digits / 1000, digits % 1000);
        let function = self.function as u8 + 1;
        let message = format!("{sign}{first}.{others:03}E{exponent:+},{function}\r\n");
        message.into_bytes().try_into().expect("a message has a fixed length")
    }
}

/// Formats a reading as on the display.
impl Display for Reading {
    fn fmt(&self, formatter: &mut Formatter) -> fmt::Result {
        let Some(digits) = self.digits else {
            return formatter.pad("OL");
        };
        let sign = if self.is_negative { "-" } else { "" };
        // The first of the four digits is blank instead of 0.
        let digits = format!("{digits:03}");
        let decimals = self.unit_with_exponent().1 - self.exponent + 3;
        let (integer, fraction) = digits.split_at(digits.len() - decimals as usize);
        let point = if fraction.is_empty() { "" } else { "." };
        formatter.pad(&format!("{sign}{integer}{point}{fraction}"))
    }
}

/// The phases of a measurement with a dual-slope converter (figure 8-8).
#[derive(Clone, Copy, Debug, Default)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
enum Phase {
    /// The converter cancels its offsets until the next measurement.
    #[default]
    AutoZero,
    /// It integrates the input.
    RunUp,
    /// It settles and discharges, for a time that is proportional to the reading, which it then passes on.
    RunDown(Reading),
}

/// An HP 3438A.
#[derive(Debug)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Hp3438a {
    /// The voltage, the current or the resistance at the input, in V, A or Ω. Those of AC are RMS values.
    pub input: f64,
    /// The switches of the front panel.
    pub function: Function,
    pub range: RangeSwitch,
    /// The exponent of the last range that the multimeter chose by itself.
    automatic_exponent: i32,
    phase: Phase,
    /// The time until the end of the phase. The auto-zero phase can last longer.
    time_left: Duration,
    /// Whether the controller asked for a measurement that has not started yet.
    is_triggered: bool,
    display: Option<Reading>,
    interface: Interface,
}

impl Default for Hp3438a {
    /// Returns a multimeter with the address that HP gives it (p. 3-7).
    fn default() -> Self {
        Self::new(23)
    }
}

impl Hp3438a {
    /// Returns a multimeter that was just turned on, with the given address on the bus, from 0 to 30.
    pub fn new(address: u8) -> Self {
        Self {
            input: 0.0,
            function: Default::default(),
            range: Default::default(),
            automatic_exponent: 0,
            phase: Default::default(),
            time_left: AUTO_ZERO_TIME,
            is_triggered: false,
            display: None,
            interface: Interface::new(address),
        }
    }

    /// Returns the address of the multimeter on the bus.
    pub fn address(&self) -> u8 {
        self.interface.address()
    }

    /// Returns the reading on the display, once there is one.
    pub fn display(&self) -> Option<Reading> {
        self.display
    }

    /// Returns whether the lamps LISTEN, TALK and REMOTE are lit.
    pub fn is_listener(&self) -> bool {
        self.interface.is_listener
    }

    pub fn is_talker(&self) -> bool {
        self.interface.is_talker
    }

    pub fn is_remote(&self) -> bool {
        self.interface.is_remote
    }

    /// Returns the lines of the bus that the multimeter drives.
    pub fn lines(&self) -> Lines {
        self.interface.lines
    }

    /// Lets time pass, given the state of the bus.
    pub fn advance(&mut self, duration: Duration, bus: Lines) {
        if self.interface.advance(duration, bus) {
            self.is_triggered = true;
            // A measurement that began before the command does not answer it.
            if !matches!(self.phase, Phase::AutoZero) {
                self.phase = Phase::AutoZero;
                self.time_left = AUTO_ZERO_TIME;
            }
        }
        self.time_left = self.time_left.saturating_sub(duration);
        if self.time_left > 0 {
            return;
        }
        match self.phase {
            Phase::AutoZero if self.interface.is_remote && !self.is_triggered => {}
            Phase::AutoZero => {
                self.is_triggered = false;
                self.phase = Phase::RunUp;
                self.time_left = RUN_UP_TIME;
            }
            Phase::RunUp => {
                let reading = self.read_input();
                let digits = u64::from(reading.digits.unwrap_or(MAX_DIGITS + 1));
                self.phase = Phase::RunDown(reading);
                self.time_left =
                    HOLD_TIME + RUN_DOWN_TIME * digits / u64::from(MAX_DIGITS + 1) + OUTPUT_TIME;
            }
            Phase::RunDown(reading) => {
                self.phase = Phase::AutoZero;
                self.time_left = AUTO_ZERO_TIME;
                if self.change_range(reading) {
                    self.is_triggered = true;
                } else {
                    self.display = Some(reading);
                    self.interface.set_message(reading.message());
                }
            }
        }
    }

    /// Converts the input to a reading in the current range. A function without the range of the switch shows an
    /// overload (p. 3-1).
    fn read_input(&self) -> Reading {
        let function = self.function;
        let (exponent, exponents) = match (self.range, function.automatic_exponents()) {
            (RangeSwitch::Auto, Some(exponents)) => {
                (self.automatic_exponent.clamp(*exponents.start(), *exponents.end()), exponents)
            }
            (switch, _) => (function.exponent(switch), function.exponents()),
        };
        let is_dc = matches!(function, Function::DcVoltage | Function::DcCurrent);
        let is_voltage = matches!(function, Function::DcVoltage | Function::AcVoltage);
        let max = if is_voltage && exponent == 3 { MAX_DIGITS_1200_V } else { MAX_DIGITS };
        let digits = (self.input.abs() / 10f64.powi(exponent - 3)).round();
        let is_overload = !exponents.contains(&exponent) || digits > f64::from(max);
        Reading {
            function,
            is_negative: is_dc && self.input < 0.0,
            digits: (!is_overload).then_some(digits as u16),
            exponent,
        }
    }

    /// Goes to the next range if the reading is out of the current one and the multimeter chooses the range. Returns
    /// whether it did. The measurement then starts again, and the reading is taken to be left out.
    fn change_range(&mut self, reading: Reading) -> bool {
        let Some(exponents) = reading.function.automatic_exponents() else { return false };
        let exponent = match reading.digits {
            None => reading.exponent + 1,
            Some(digits) if digits < DOWN_RANGE_DIGITS => reading.exponent - 1,
            Some(_) => reading.exponent,
        };
        let is_changed = self.range == RangeSwitch::Auto
            && exponent != reading.exponent
            && exponents.contains(&exponent);
        if is_changed {
            self.automatic_exponent = exponent;
        }
        is_changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::SECOND;
    use test_case::test_case;
    use Function::*;
    use RangeSwitch::*;

    const TALK: u8 = 0x40 + 23;
    const LISTEN: u8 = 0x20 + 23;
    const TRIGGER: u8 = 0x08;
    const GO_TO_LOCAL: u8 = 0x01;
    const UNTALK: u8 = 0x5F;
    const UNLISTEN: u8 = 0x3F;

    /// A multimeter on a bus, with the lines that the controller drives.
    struct Bus {
        multimeter: Hp3438a,
        controller: Lines,
    }

    impl Bus {
        fn new(multimeter: Hp3438a) -> Self {
            Self { multimeter, controller: Lines::default() }
        }

        /// Lets time pass until the condition on the lines of the multimeter is true. Returns the time that it took,
        /// or `None` if it is still false after a second.
        fn wait(&mut self, condition: impl Fn(Lines) -> bool) -> Option<Duration> {
            const STEP: Duration = 10 * MICROSECOND;
            let mut time = 0;
            while !condition(self.multimeter.lines()) {
                if time > SECOND {
                    return None;
                }
                self.multimeter.advance(STEP, self.controller | self.multimeter.lines());
                time += STEP;
            }
            Some(time)
        }

        /// Sends commands to the devices on the bus.
        fn command(&mut self, commands: &[u8]) {
            self.controller.atn = true;
            self.wait(|lines| lines.ndac).unwrap();
            for command in commands {
                self.wait(|lines| !lines.nrfd).unwrap();
                self.controller.data = *command;
                self.controller.dav = true;
                self.wait(|lines| !lines.ndac).unwrap();
                self.controller.dav = false;
                self.wait(|lines| lines.ndac).unwrap();
            }
            self.controller.atn = false;
            self.controller.data = 0;
            self.multimeter.advance(MICROSECOND, self.controller | self.multimeter.lines());
        }

        /// Receives a character, with the state of EOI. Returns `None` if there is not any for a second.
        fn receive(&mut self) -> Option<(char, bool)> {
            self.controller.nrfd = false;
            self.controller.ndac = true;
            self.wait(|lines| lines.dav)?;
            let Lines { data, eoi, .. } = self.multimeter.lines();
            self.controller.nrfd = true;
            self.controller.ndac = false;
            self.wait(|lines| !lines.dav).unwrap();
            self.controller.ndac = true;
            Some((data.into(), eoi))
        }

        /// Receives the characters that come up to EOI.
        fn receive_message(&mut self) -> Option<String> {
            let mut message = String::new();
            loop {
                let (character, eoi) = self.receive()?;
                message.push(character);
                if eoi {
                    return Some(message);
                }
            }
        }

        /// Returns the state of the lamps LISTEN, TALK and REMOTE.
        fn lamps(&self) -> [bool; 3] {
            let Self { multimeter, .. } = self;
            [multimeter.is_listener(), multimeter.is_talker(), multimeter.is_remote()]
        }
    }

    /// The first ones are the examples of the manual (figure 3-14 and p. 3-15).
    #[test]
    fn readings() {
        for (function, range, input, display, message) in [
            (DcVoltage, Unit20, 17.9, "17.90 V", "+1.790E+1,1"),
            (Resistance, Ohms20, 0.22, "0.22 Ω", "+0.022E+1,5"),
            (Resistance, Unit200, 100.1e3, "100.1 kΩ", "+1.001E+5,5"),
            (DcVoltage, Unit200, 0.0, "00.0 V", "+0.000E+2,1"),
            (DcVoltage, Ohms20, 1.234e-3, "1.23 mV", "+0.123E-2,1"),
            (DcVoltage, Milli200, -0.1999, "-199.9 mV", "-1.999E-1,1"),
            (DcVoltage, Milli200, 0.2, "OL mV", "+1.000E+9,1"),
            (DcVoltage, Unit2000, -1199.0, "-1199 V", "-1.199E+3,1"),
            (DcVoltage, Unit2000, 1200.0, "OL V", "+1.000E+9,1"),
            (DcVoltage, Megohms20, 1.0, "OL V", "+1.000E+9,1"),
            (AcVoltage, Unit2, 1.5, "1.500 V", "+1.500E+0,2"),
            (AcVoltage, Ohms20, 0.0, "OL mV", "+1.000E+9,2"),
            (DcCurrent, Milli200, 123.4e-6, "123.4 µA", "+1.234E-4,3"),
            (DcCurrent, Auto, 0.0, "OL mA", "+1.000E+9,3"),
            (AcCurrent, Unit2000, 1.5, "1500 mA", "+1.500E+0,4"),
            (Resistance, Unit2, 1999.0, "1.999 kΩ", "+1.999E+3,5"),
            (Resistance, Megohms20, 10e6, "10.00 MΩ", "+1.000E+7,5"),
            (Resistance, Auto, f64::INFINITY, "OL MΩ", "+1.000E+9,5"),
        ] {
            let mut bus = Bus::new(Hp3438a { function, range, input, ..Hp3438a::default() });
            for _ in 0..4 * SECOND / MILLISECOND {
                bus.multimeter.advance(MILLISECOND, Lines::default());
            }
            let reading = bus.multimeter.display().unwrap();
            assert_eq!(display, format!("{reading} {}", reading.unit()));
            bus.command(&[TALK]);
            assert_eq!(Some(format!("{message}\r\n")), bus.receive_message());
        }
    }

    /// The multimeter goes to the next higher range above 1999 and to the next lower one below 180.
    #[test]
    fn automatic_range() {
        let mut multimeter = Hp3438a::default();
        for (input, expected) in [
            (1.999, "1.999"),
            (2.0, "2.00"),
            (1.8, "1.80"),
            (1.79, "1.790"),
            (0.18, ".180"),
            (0.179, "179.0"),
            (1000.0, "1000"),
            (0.0, "00.0"),
        ] {
            multimeter.input = input;
            for _ in 0..4 * SECOND / MILLISECOND {
                multimeter.advance(MILLISECOND, Lines::default());
            }
            assert_eq!(expected, multimeter.display().unwrap().to_string());
        }
    }

    /// There are 2.4 to 4.7 readings per second (table 1-2).
    #[test_case(0.0, 4.7)]
    #[test_case(-1.999, 2.4)]
    fn reading_rate(input: f64, expected: f64) {
        let mut bus = Bus::new(Hp3438a { input, range: Unit2, ..Hp3438a::default() });
        bus.command(&[TALK]);
        // The listener is always ready, and accepts each character at once.
        let mut characters = 0;
        for _ in 0..10 * SECOND / (100 * MICROSECOND) {
            let mut lines = bus.multimeter.lines();
            characters += u32::from(lines.dav);
            lines.ndac = !lines.dav;
            bus.multimeter.advance(100 * MICROSECOND, lines);
        }
        let rate = f64::from(characters) / MESSAGE_LENGTH as f64 / 10.0;
        assert!((rate - expected).abs() < 0.11, "{rate}");
    }

    /// In remote control, each measurement waits for a trigger, and is sent once.
    #[test]
    fn trigger() {
        let mut bus = Bus::new(Hp3438a { input: 1.0, range: Unit2, ..Hp3438a::default() });
        bus.controller.ren = true;
        bus.command(&[LISTEN, TRIGGER, UNLISTEN, TALK]);
        let time = bus.wait(|lines| lines.dav);
        assert_eq!(None, time, "a listener is ready");
        assert_eq!(Some("+1.000E+0,1\r\n".to_string()), bus.receive_message());
        assert_eq!(None, bus.receive_message());

        bus.multimeter.input = 1.5;
        bus.command(&[LISTEN, TRIGGER, UNLISTEN, TALK]);
        (bus.controller.nrfd, bus.controller.ndac) = (false, true);
        // The integration takes 100 ms and the discharge 150 ms here (p. 8-5).
        let time = bus.wait(|lines| lines.dav).unwrap() / MILLISECOND;
        assert!((255..265).contains(&time), "{time} ms");
        assert_eq!(Some("+1.500E+0,1\r\n".to_string()), bus.receive_message());

        // Without remote control, the measurements go on by themselves.
        bus.controller.ren = false;
        for _ in 0..3 {
            assert_eq!(Some("+1.500E+0,1\r\n".to_string()), bus.receive_message());
        }
    }

    /// The commands of table 3-4 change the state of the interface that the lamps show.
    #[test]
    fn commands() {
        let mut bus = Bus::new(Hp3438a::default());
        bus.command(&[LISTEN]);
        assert_eq!([true, false, false], bus.lamps());
        bus.controller.ren = true;
        bus.command(&[]);
        assert_eq!([true, false, false], bus.lamps());
        bus.command(&[LISTEN]);
        assert_eq!([true, false, true], bus.lamps());
        bus.command(&[GO_TO_LOCAL]);
        assert_eq!([true, false, false], bus.lamps());
        bus.command(&[LISTEN, UNLISTEN]);
        assert_eq!([false, false, true], bus.lamps());
        // GTL is only for listeners.
        bus.command(&[GO_TO_LOCAL, TALK]);
        assert_eq!([false, true, true], bus.lamps());
        bus.command(&[LISTEN]);
        assert_eq!([true, false, true], bus.lamps());
        bus.command(&[TALK]);
        assert_eq!([false, true, true], bus.lamps());
        // The addresses of other devices.
        bus.command(&[LISTEN + 1]);
        assert_eq!([false, true, true], bus.lamps());
        bus.command(&[TALK + 1]);
        assert_eq!([false, false, true], bus.lamps());
        bus.command(&[TALK, UNTALK]);
        assert_eq!([false, false, true], bus.lamps());

        bus.command(&[TALK]);
        bus.controller.ifc = true;
        bus.multimeter.advance(MICROSECOND, bus.controller);
        assert_eq!([false, false, true], bus.lamps());
        bus.controller = Lines::default();
        bus.multimeter.advance(MICROSECOND, bus.controller);
        assert_eq!([false; 3], bus.lamps());
    }

    /// The controller can interrupt a message. The multimeter goes on with it afterwards, unless it is no longer the
    /// talker in the meantime.
    #[test]
    fn interrupted_message() {
        let mut bus = Bus::new(Hp3438a { input: 1.0, range: Unit2, ..Hp3438a::default() });
        bus.command(&[TALK]);
        for expected in "+1.0".chars() {
            assert_eq!(Some((expected, false)), bus.receive());
        }
        bus.command(&[UNLISTEN]);
        assert_eq!(Some("00E+0,1\r\n".to_string()), bus.receive_message());

        assert_eq!(Some(('+', false)), bus.receive());
        bus.command(&[UNTALK]);
        assert_eq!(None, bus.receive());
        bus.command(&[TALK]);
        assert_eq!(Some("+1.000E+0,1\r\n".to_string()), bus.receive_message());
    }
}
