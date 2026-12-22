//! The serial interface, which the cassette interface shares with the serial connector (schematic, p. 7).
//!
//! A µPD8251C sends and receives the data (IC70). Bits 4 and 5 of port 30 select what it is connected to, and where its
//! clocks come from (IC85 and IC86). PC-8001マシン語活用ハンドブック and PC-Techknow 8000 describe these bits in the
//! same way as the schematic.

use crate::serial::Link;
use crate::usart::{Variant, I8251};

/// The outputs of the divider that are used here (IC87), by the position of their bit in its value.
mod divider {
    /// 76.8 kHz, which times the signal of the cassette recorder.
    pub const DEMODULATOR: u32 = 0;
    /// 9.6 kHz and 4.8 kHz, which are 16 times the rates of 600 and 300 baud.
    pub const BAUD_600: u32 = 3;
    pub const BAUD_300: u32 = 4;
    /// 2.4 kHz, which makes the signal sent to the cassette recorder.
    pub const TONE: u32 = 5;
}

/// What the USART is connected to, as selected by bits 5 and 4 of port 30 (BS2 and BS1).
#[derive(Clone, Copy, PartialEq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
enum Channel {
    /// 00: the cassette interface at 600 baud, which is the only rate that N-BASIC uses.
    Cassette600,
    /// 01: the cassette interface at 300 baud.
    Cassette300,
    /// 10: the serial connector, at the rate set by a jumper (CN8).
    Connector,
    /// 11: nothing. The inputs of the selectors are left floating, so the data is high and the clocks do not run.
    Unused,
}

/// The rate of the serial connector, which a jumper selects among the outputs of the divider (CN8), from the first one
/// at 76.8 kHz. The USART divides it by 16, or by 64 for a quarter of these rates.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub enum SerialRate {
    Baud4800,
    Baud2400,
    Baud1200,
    Baud600,
    /// The setting of a new machine (PC-8001・6001ハンドブック, p. 90).
    #[default]
    Baud300,
}

/// The lines of the serial connector that the machine reads, as their levels on the connector. They are all high when
/// nothing is connected: resistors pull up CTS, DSR and CD (R49, R45 and R73), and RxD is left floating.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct SerialInputs {
    /// Received data. It is low for a 1, and when the line is idle.
    pub rxd: bool,
    /// Clear to send. It lets the machine send data when it is high.
    pub cts: bool,
    /// Data set ready. It is bit 7 of the status of the USART.
    pub dsr: bool,
    /// Carrier detect. It is bit 2 of port 40, while the serial connector is selected.
    pub cd: bool,
}

impl Default for SerialInputs {
    fn default() -> Self {
        Self { rxd: true, cts: true, dsr: true, cd: true }
    }
}

/// The lines of the serial connector that the machine drives, as their levels on the connector.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct SerialOutputs {
    /// Transmitted data. It is low for a 1, and when the line is idle.
    pub txd: bool,
    /// Request to send. It is high while the output of the USART is active.
    pub rts: bool,
    /// Data terminal ready. It is high while the output of the USART is active.
    pub dtr: bool,
}

impl From<&I8251> for SerialOutputs {
    /// Returns the lines of a connector that a USART drives through inverters. Its RTS and DTR outputs are active low,
    /// so their lines are high while they are active.
    fn from(usart: &I8251) -> Self {
        Self { txd: !usart.txd(), rts: usart.rts(), dtr: usart.dtr() }
    }
}

/// The USART, and the circuits that connect it to a cassette recorder and to the serial connector.
///
/// Data is recorded on tape as a tone of 2400 Hz for a 1, and of 1200 Hz for a 0. The lines of the connector go through
/// inverters, at the levels of the logic chips of the machine (IC53, IC58 and IC62).
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub(super) struct SerialInterface {
    pub usart: I8251,
    channel: Channel,
    /// CINH, bit 2 of port 30, which holds the tone at 1200 Hz regardless of the data.
    is_carrier_inhibited: bool,
    /// Bit 3 of port 30, which closes the relay that lets the motor of the recorder run (RL1).
    is_motor_on: bool,

    /// The signal sent to the cassette recorder, which is the output of the modulator (IC82).
    tape_output: bool,
    /// The signal that comes from the cassette recorder, once a comparator has made it digital (IC75).
    tape_input: bool,
    /// The counter that measures the time since the last edge of the tape input, in periods of 76.8 kHz (IC77).
    interval: u8,
    /// Whether this time has exceeded 24 periods, or 312.5 µs (IC83, pin 1). The tone of 2400 Hz has an edge every
    /// 208 µs, and that of 1200 Hz every 417 µs.
    is_interval_long: bool,
    /// Whether the interval between the last two edges was short, which is the data that is received (IC83, pin 12).
    is_mark: bool,

    connector: SerialInputs,
    connector_rate: SerialRate,
    /// The link that is connected to the connector, if any, which then drives its inputs.
    link: Option<Link>,
}

impl Default for SerialInterface {
    /// Returns the interface in the state that it has when the machine is powered on.
    ///
    /// The flip-flop that holds the data received from the tape only changes on an edge of its signal, since its set
    /// and reset inputs are grounded (IC83). Its state is therefore unknown when a real machine is powered on, and
    /// it lasts until the cassette recorder sends a signal. Here, it starts as if a tone of 2400 Hz had been
    /// received. This is a 1, which is the level of a serial line at rest, so the USART does not see the beginning of
    /// a byte before a tape is played.
    fn default() -> Self {
        let mut interface = Self {
            // The parts list calls for a µPD8251C, which precedes the µPD8251AC.
            usart: I8251::new(Variant::I8251),
            channel: Channel::Cassette600,
            is_carrier_inhibited: false,
            is_motor_on: false,
            tape_output: false,
            tape_input: false,
            interval: 0,
            is_interval_long: false,
            is_mark: true,
            connector: SerialInputs::default(),
            connector_rate: SerialRate::default(),
            link: None,
        };
        interface.update_modem_inputs();

        interface
    }
}

impl SerialInterface {
    /// Updates the DSR and CTS inputs of the USART, which are active while the lines of the connector are high. CTS is
    /// also active whenever the cassette interface is selected, which bit 5 of port 30 tells (IC53 and IC62).
    fn update_modem_inputs(&mut self) {
        let is_cassette = matches!(self.channel, Channel::Cassette600 | Channel::Cassette300);
        let inputs = self.connector_inputs();
        self.usart.set_dsr(inputs.dsr);
        self.usart.set_cts(inputs.cts || is_cassette);
    }

    /// Returns the lines of the serial connector that the machine reads, which come from the link if there is one.
    fn connector_inputs(&self) -> SerialInputs {
        self.link.as_ref().map_or(self.connector, Link::inputs)
    }

    /// Sets the lines of the serial connector that the machine reads while no link is connected.
    pub fn set_connector(&mut self, inputs: SerialInputs) {
        self.connector = inputs;
        self.update_modem_inputs();
    }

    /// Connects a link to the serial connector, or disconnects it.
    pub fn set_link(&mut self, link: Option<Link>) {
        self.link = link;
        self.update_modem_inputs();
    }

    pub fn link(&mut self) -> Option<&mut Link> {
        self.link.as_mut()
    }

    /// Returns the lines of the serial connector that the machine drives.
    pub fn connector_outputs(&self) -> SerialOutputs {
        (&self.usart).into()
    }

    /// Returns the rate of the serial connector.
    pub fn connector_rate(&self) -> SerialRate {
        self.connector_rate
    }

    /// Sets the jumper that selects the rate of the serial connector.
    pub fn set_connector_rate(&mut self, rate: SerialRate) {
        self.connector_rate = rate;
    }

    /// Applies the bits of port 30 that control the interface.
    pub fn set_settings(&mut self, settings: u8) {
        self.is_carrier_inhibited = settings & 1 << 2 != 0;
        self.is_motor_on = settings & 1 << 3 != 0;

        let was_receiver_clock_high = self.receiver_clock();
        self.channel = match settings >> 4 & 0b11 {
            0b00 => Channel::Cassette600,
            0b01 => Channel::Cassette300,
            0b10 => Channel::Connector,
            _ => Channel::Unused,
        };
        self.update_receiver_clock(was_receiver_clock_high);
        self.update_modem_inputs();
    }

    /// Advances the divider that makes the clocks of the interface to the given value (IC87).
    pub fn set_divider(&mut self, value: u64) {
        // An output only changes when those below it go back to 0. It rises if it is then set.
        let edge = |bit: u32| (value.trailing_zeros() >= bit).then_some(value >> bit & 1 != 0);

        // The modulator samples the data on the same edge as the USART changes it, at the end of a bit.
        let was_marking = self.usart.txd();
        let is_connector = self.channel == Channel::Connector;
        match self.baud_rate().and_then(edge) {
            Some(true) => {
                self.usart.txc_rising_edge();
                if is_connector {
                    self.usart.rxc_rising_edge(self.received_data());
                }
            }
            Some(false) => {
                self.usart.txc_falling_edge();
                if is_connector {
                    self.usart.rxc_falling_edge(false);
                }
            }
            None => {}
        }
        // The link has the rate of the connector, whatever the USART is connected to. It acts after the USART on the
        // same edges, so that the data of each one is sampled before it changes.
        if let Some(link) = &mut self.link {
            let outputs = (&self.usart).into();
            match edge(self.connector_rate as u32) {
                Some(true) => link.rising_edge(outputs, self.usart.character_format()),
                Some(false) => link.falling_edge(outputs, self.usart.character_format()),
                None => {}
            }
        }
        if let Some(is_rising) = edge(divider::TONE) {
            self.modulate(is_rising, was_marking);
        }

        let was_receiver_clock_high = self.receiver_clock();
        if edge(divider::DEMODULATOR) == Some(false) {
            self.interval = (self.interval + 1) & 0x7F;
            self.is_interval_long |= self.interval & 0b11000 == 0b11000;
        }
        self.update_receiver_clock(was_receiver_clock_high);
    }

    /// Updates the signal sent to the cassette recorder on an edge of the 2400 Hz clock.
    ///
    /// A flip-flop divides this clock by 2, which makes the tone of 1200 Hz. While the data is high, a short pulse
    /// also sets it on every falling edge of the clock, so that it follows the clock instead (IC53, C109 and R76).
    /// When this edge is the one where the data changes, the pulse is there both before and after: it lasts for about
    /// 3 µs according to the parts list, whereas the USART takes 1 µs at most to change its output (NEC). The flip-flop
    /// is therefore set if the data is high on either side.
    fn modulate(&mut self, is_rising: bool, was_marking: bool) {
        if is_rising {
            self.tape_output = !self.tape_output;
        } else if (was_marking || self.usart.txd()) && !self.is_carrier_inhibited {
            self.tape_output = true;
        }
    }

    /// Sets the signal that comes from the cassette recorder.
    ///
    /// Each of its edges restarts the counter that measures the time until the next one, and records whether this one
    /// came before the counter reached 24 (IC76, IC77, IC83 and IC84).
    pub fn set_tape_input(&mut self, level: bool) {
        if level == self.tape_input {
            return;
        }
        self.tape_input = level;

        let was_receiver_clock_high = self.receiver_clock();
        self.is_mark = !self.is_interval_long;
        self.is_interval_long = false;
        self.interval = 0;
        self.update_receiver_clock(was_receiver_clock_high);
    }

    /// Returns the output of the divider that clocks the transmitter, and the receiver of the serial connector.
    fn baud_rate(&self) -> Option<u32> {
        match self.channel {
            Channel::Cassette600 => Some(divider::BAUD_600),
            Channel::Cassette300 => Some(divider::BAUD_300),
            // The rates are in the order of the outputs of the divider.
            Channel::Connector => Some(self.connector_rate as u32),
            Channel::Unused => None,
        }
    }

    /// Returns the level of the clock of the receiver.
    ///
    /// With the cassette interface, it is an output of the counter that the tape signal restarts, which changes every
    /// 4 or 8 periods of 76.8 kHz. This makes 16 periods per bit, in step with the signal and with the speed of
    /// the tape. The serial connector uses the clock of the transmitter instead, which [`Self::set_divider`] handles.
    fn receiver_clock(&self) -> bool {
        match self.channel {
            Channel::Cassette600 => self.interval & 1 << 2 != 0,
            Channel::Cassette300 => self.interval & 1 << 3 != 0,
            Channel::Connector | Channel::Unused => true,
        }
    }

    /// Passes an edge of the clock of the receiver on to the USART, if there was one.
    fn update_receiver_clock(&mut self, was_high: bool) {
        match (was_high, self.receiver_clock()) {
            (false, true) => self.usart.rxc_rising_edge(self.received_data()),
            (true, false) => self.usart.rxc_falling_edge(false),
            _ => {}
        }
    }

    /// Returns the level of the data input of the USART.
    fn received_data(&self) -> bool {
        match self.channel {
            Channel::Cassette600 | Channel::Cassette300 => self.is_mark,
            Channel::Connector => !self.connector_inputs().rxd,
            Channel::Unused => true,
        }
    }

    /// Returns the carrier detection signal, which is bit 2 of port 40.
    ///
    /// With the cassette interface, this is the data itself, which is high while a tone of 2400 Hz is received. With the
    /// serial connector, it is the CD line.
    pub fn carrier(&self) -> bool {
        match self.channel {
            Channel::Cassette600 | Channel::Cassette300 => self.is_mark,
            Channel::Connector => self.connector_inputs().cd,
            Channel::Unused => true,
        }
    }

    pub fn tape_output(&self) -> bool {
        self.tape_output
    }

    pub fn is_motor_on(&self) -> bool {
        self.is_motor_on
    }
}
