//! The serial interface, which the cassette interface shares with the serial connector (schematic, p. 7).
//!
//! A µPD8251C sends and receives the data (IC70). Bits 4 and 5 of port 30 select what it is connected to, and where its
//! clocks come from (IC85 and IC86). PC-8001マシン語活用ハンドブック (p. 187) and PC-Techknow 8000 (p. 236) agree with the
//! schematic, and call the setting that connects nothing prohibited. The numbers of the parts are those of the PC-8001,
//! except in [`Circuit`], which describes what differs on other machines. The sources on the PC-8001mkII are
//! abbreviated as in `pc8001::mk2`.

use crate::serial::{Connector, Link, SerialInputs, SerialOutputs};
use crate::speaker::Speaker;
use crate::tape::{self, Recorder};
use crate::usart::{Variant, I8251};

/// The outputs of the divider that are used here (IC87), by the position of their bit in its value. The rates of the
/// cassette interface and of the connector also have theirs.
mod divider {
    /// 76.8 kHz, which times the signal of the cassette recorder.
    pub const DEMODULATOR: u32 = 1;
    /// 2.4 kHz, which makes the signal sent to the cassette recorder.
    pub const TONE: u32 = 6;
}

/// The number of clock cycles for which an edge of the cassette signal holds the counter of the demodulator in reset.
/// A delay of 11 kΩ and 220 pF makes this pulse (IC76, R59 and C108; R47 and C79 on the PC-8001mkII), which lasts for
/// 1.7 µs if the gate switches at half the supply voltage.
pub const RESET_DURATION: u64 = 7;

/// A rate of the cassette interface.
#[derive(Clone, Copy, PartialEq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
enum CassetteRate {
    Baud1200,
    Baud600,
    Baud300,
}

impl CassetteRate {
    /// Returns the output of the divider that clocks the transmitter at 16 times the rate, from 19.2 kHz.
    fn transmitter_clock(self) -> u32 {
        self as u32 + 3
    }

    /// Returns the output of the counter that clocks the receiver, which counts at 76.8 kHz. If this clock is made of
    /// pulses, they come from the next output. See [`SerialInterface::set_interval`].
    fn receiver_clock(self) -> u32 {
        self as u32 + 1
    }
}

/// What the USART is connected to.
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
#[derive(Clone, Copy, PartialEq)]
enum Channel {
    Cassette(CassetteRate),
    /// The serial connector, at the rate set by a jumper (CN8).
    Connector,
    /// Nothing. The schematic does not draw these inputs of the selectors (pins 3 and 13 of IC85 and IC86). They are
    /// taken to be open, which 74LS chips read as high, so the data and the clocks are high.
    Unused,
}

/// The parts of the interface that depend on the machine.
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
#[derive(Clone, Copy)]
pub struct Circuit {
    /// What each value of bits 5 and 4 of port 30 (BS2 and BS1) connects the USART to.
    channels: [Channel; 4],
    /// Whether the clock of the receiver for the cassette interface is a pulse on each edge of an output of the
    /// counter, instead of an output that is twice as fast.
    has_clock_pulses: bool,
    /// Whether the machine receives the signal that it sends to the recorder while the motor is off.
    has_loopback: bool,
    /// Whether the data sent through the cassette interface also appears on the connector.
    is_tape_data_on_connector: bool,
    /// Whether the connector has the levels of RS-232C. The circuits that receive them also invert the CD line.
    has_rs232c_levels: bool,
}

impl Circuit {
    /// The circuit of the PC-8001. BASIC only uses the cassette interface at 600 baud.
    pub const PC8001: Self = Self {
        channels: [
            Channel::Cassette(CassetteRate::Baud600),
            Channel::Cassette(CassetteRate::Baud300),
            Channel::Connector,
            Channel::Unused,
        ],
        has_clock_pulses: false,
        has_loopback: false,
        is_tape_data_on_connector: true,
        has_rs232c_levels: false,
    };
    /// The circuit of the PC-8001mkII, which comes from its schematic (PS). This one lacks most resistors. The
    /// photographs that come with it show resistors of the same values as on the PC-8801mkII, whose schematic tells
    /// what they are connected to (TK2, pp. 312, 314 and 315).
    /// - Bit 4 of port 30 selects 1200 baud (PC-8001mkII 解析マニュアル II, pp. 170 and 178). Setting bit 5 as well
    ///   selects the connector (IC49 and IC50), which 解析マニュアル II describes as synchronous transmission (p. 178). On
    ///   the PC-8801, it lets the USART use a clock from the connector (PC-8801 N88-BASIC 解析マニュアル, p. 248), but the
    ///   connector of the PC-8001mkII has no pin for one (User's Manual, p. 13-7).
    /// - A gate makes a pulse of each edge of the output of the counter (IC68 and IC69). At 600 baud, a bit then has
    ///   16 pulses whenever its tone is recognized, so this allows for larger errors in the speed of the tape.
    /// - The relay of the motor has a second contact, which connects the signal of the recorder only while the motor
    ///   runs (RL1, whose pin 15 leads to the cassette connector on the photographs that come with PS). The rest of the
    ///   time, the machine is taken to receive the signal that it sends, as the PC-8801mkII does (TK2, p. 315).
    /// - A gate keeps the data of the cassette interface from the connector (IC45).
    /// - The connector has the levels of RS-232C (IC53 and IC61). While nothing is connected, resistors to -12 V and
    ///   +12 V make the receivers take RxD as low, and CTS, DSR and CD as high. Accordingly, TK2 connects CD to the
    ///   ground to keep it active (p. 257).
    pub const PC8001_MK2: Self = Self {
        channels: [
            Channel::Cassette(CassetteRate::Baud600),
            Channel::Cassette(CassetteRate::Baud1200),
            Channel::Connector,
            Channel::Connector,
        ],
        has_clock_pulses: true,
        has_loopback: true,
        is_tape_data_on_connector: false,
        has_rs232c_levels: true,
    };
    /// The circuit of the PC-8001mkIISR, which only reads tapes at 600 baud, the rate that its three versions of BASIC
    /// use (PiO, April 1985, p. 36; 月刊マイコン, March 1985, p. 237; I/O, October 1985, p. 245). No source tells what bit 4
    /// of port 30 does there, so it is taken to have no effect.
    ///
    /// The rest of the interface is taken to work like that of the PC-8001mkII, but its cassette circuit has other
    /// parts. A photograph of the board shows a module next to the relay instead of the chips (IC89,
    /// <https://posfie.com/@mucom88/p/eSimK9I?page=9>). No schematic of it was found, and マイコンBASICマガジン suspects
    /// a difference, because some tapes for the PC-8001mkII with a loader of their own do not load (March 1985, p. 33).
    pub const PC8001_MK2_SR: Self = Self {
        channels: [
            Channel::Cassette(CassetteRate::Baud600),
            Channel::Cassette(CassetteRate::Baud600),
            Channel::Connector,
            Channel::Connector,
        ],
        ..Self::PC8001_MK2
    };
    /// The circuit of the first PC-8801 (川村清, PC-8801 N88-BASIC 解析マニュアル, 1982, pp. 248-249). The relay of the motor
    /// has a single contact, so the signal of the recorder always stays connected. With bits 4 and 5 of port 30 both
    /// set, the clock of the USART can come from the connector, if a jumper selects it (J2). It is taken to select
    /// the internal one.
    pub const PC8801: Self = Self { has_loopback: false, ..Self::PC8001_MK2 };
}

/// The rate of the serial connector, which a jumper selects among the outputs of the divider (CN8), from the first one
/// at 153.6 kHz. The USART divides it by 16, or by 64 for a quarter of these rates.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub enum SerialRate {
    Baud9600,
    Baud4800,
    Baud2400,
    Baud1200,
    Baud600,
    /// The setting of a new machine (PC-8001・6001ハンドブック, p. 90; PC-8001mkII User's Manual, p. 9-4).
    #[default]
    Baud300,
    Baud150,
    Baud75,
}

impl SerialRate {
    /// The rates of the PC-8001 (schematic, p. 7, CN8) and of the PC-8011 (its manual, p. 3-5).
    pub const PC8001: &[Self] =
        &[Self::Baud300, Self::Baud600, Self::Baud1200, Self::Baud2400, Self::Baud4800];
    /// All the rates, which the PC-8001mkII (PC-8001mkII User's Manual, p. 9-4) and the PC-8801 have, as their jumper
    /// selects any output of the divider (PS, IC48; 川村清, PC-8801 N88-BASIC 解析マニュアル, p. 248, J1).
    pub const ALL: &[Self] = &[
        Self::Baud75,
        Self::Baud150,
        Self::Baud300,
        Self::Baud600,
        Self::Baud1200,
        Self::Baud2400,
        Self::Baud4800,
        Self::Baud9600,
    ];
}

/// The USART, and the circuits that connect it to a cassette recorder and to the serial connector.
///
/// Data is recorded on tape as a tone of 2400 Hz for a 1, and of 1200 Hz for a 0. The lines of the connector go through
/// inverters. On the PC-8001, these are logic chips (IC53, IC58 and IC62), so the connector does not have the levels of
/// RS-232C.
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct SerialInterface {
    pub usart: I8251,
    circuit: Circuit,
    channel: Channel,
    /// CINH, bit 2 of port 30, which holds the tone at 1200 Hz regardless of the data.
    is_carrier_inhibited: bool,
    /// Bit 3 of port 30, which closes the relay that lets the motor of the recorder run (RL1). 解析マニュアル II has it
    /// the other way around for the PC-8001mkII (p. 178), but a 1 turns the transistor of the relay on (PS, TR3).
    is_motor_on: bool,

    /// The outputs of the divider that makes the clocks (IC87).
    divider: u8,
    /// The signal sent to the cassette recorder, which is the output of the modulator (IC82).
    tape_output: bool,
    /// The signal that comes from the cassette recorder, in digital form.
    tape_input: bool,
    cassette: tape::Connector,
    /// The output of the comparator that makes the signal digital (IC75).
    comparator_output: bool,
    /// The counter that measures the time since the last edge of the comparator, in periods of 76.8 kHz (IC77).
    interval: u8,
    /// The clock cycle until which this edge holds the counter in reset.
    reset_end: u64,
    /// Whether this time has reached 24 periods, or 312.5 µs (IC83, pin 1). The tone of 2400 Hz has an edge every
    /// 208 µs, and that of 1200 Hz every 417 µs.
    is_interval_long: bool,
    /// Whether the interval between the last two edges was short, which is the data that is received (IC83, pin 12).
    is_mark: bool,

    connector: Connector,
    /// The rate that the jumper of the connector selects.
    pub connector_rate: SerialRate,
}

impl SerialInterface {
    /// Returns the interface in the state that it has when the machine is powered on.
    ///
    /// The flip-flop that holds the data received from the tape only changes on an edge of its signal, since its set
    /// and reset inputs are grounded (IC83). Its state is therefore unknown when a real machine is powered on, and
    /// it lasts until the cassette recorder sends a signal, or the PC-8001mkII itself. Here, it starts as if a tone of
    /// 2400 Hz had been received. This is a 1, which is the level of a serial line at rest, so the USART does not see
    /// the beginning of a byte before a tape is played.
    pub fn new(circuit: Circuit) -> Self {
        let lines = SerialInputs { rxd: !circuit.has_rs232c_levels, ..SerialInputs::default() };
        let mut interface = Self {
            // The parts list calls for a µPD8251C, which precedes the µPD8251AC.
            usart: I8251::new(Variant::I8251),
            circuit,
            channel: circuit.channels[0],
            is_carrier_inhibited: false,
            is_motor_on: false,
            divider: 0,
            tape_output: false,
            tape_input: false,
            cassette: tape::Connector::default(),
            comparator_output: false,
            interval: 0,
            reset_end: 0,
            is_interval_long: false,
            is_mark: true,
            connector: Connector { lines, link: None },
            connector_rate: SerialRate::default(),
        };
        interface.update_modem_inputs();

        interface
    }

    /// Updates the DSR and CTS inputs of the USART, which are active while the lines of the connector are high. CTS is
    /// also active whenever the cassette interface is selected, which bit 5 of port 30 tells (IC53 and IC62).
    fn update_modem_inputs(&mut self) {
        let is_cassette = matches!(self.channel, Channel::Cassette(_));
        let inputs = self.connector.inputs();
        self.usart.set_dsr(inputs.dsr);
        self.usart.set_cts(inputs.cts || is_cassette);
    }

    /// Sets the lines of the serial connector that the machine reads while no link is connected.
    pub fn set_connector(&mut self, inputs: SerialInputs) {
        self.connector.lines = inputs;
        self.update_modem_inputs();
    }

    /// Connects a link to the serial connector, or disconnects it.
    pub fn set_link(&mut self, link: Option<Box<Link>>) {
        self.connector.link = link;
        self.update_modem_inputs();
    }

    pub fn link(&mut self) -> Option<&mut Link> {
        self.connector.link.as_deref_mut()
    }

    /// Returns the lines of the serial connector that the machine drives.
    pub fn connector_outputs(&self) -> SerialOutputs {
        let mut outputs = SerialOutputs::from(&self.usart);
        if matches!(self.channel, Channel::Cassette(_)) {
            outputs.txd &= self.circuit.is_tape_data_on_connector;
        }
        outputs
    }

    /// Applies the bits of port 30 that control the interface, at the given clock cycle.
    pub fn set_settings(&mut self, settings: u8, time: u64) {
        // The recorder is updated both before and after, as its motor may stop or start.
        self.update_recorder(time);
        self.is_carrier_inhibited = settings & 1 << 2 != 0;
        self.is_motor_on = settings & 1 << 3 != 0;

        let clocks = self.clocks();
        self.channel = self.circuit.channels[usize::from(settings >> 4 & 0b11)];
        self.update_clocks(clocks);
        self.update_modem_inputs();
        self.update_comparator(time);
        self.update_recorder(time);
    }

    /// Advances the divider that makes the clocks of the interface to the given value (IC87), at the given clock cycle.
    pub fn set_divider(&mut self, value: u64, time: u64) {
        // The signal that the recorder receives may change.
        self.update_recorder(time);
        // An output only changes when those below it go back to 0. It rises if it is then set.
        let edge = |bit: u32| (value.trailing_zeros() >= bit).then_some(value >> bit & 1 != 0);

        // The modulator samples the data on the same edge as the USART changes it, at the end of a bit.
        let was_marking = self.usart.txd();
        let clocks = self.clocks();
        self.divider = value as u8;
        self.update_clocks(clocks);
        // The connector has its own clock, whatever the USART is connected to.
        if let Some(is_rising) = edge(self.connector_rate as u32) {
            let outputs = self.connector_outputs();
            self.connector.clock_edge(is_rising, outputs, self.usart.character_format());
        }
        if let Some(is_rising) = edge(divider::TONE) {
            self.modulate(is_rising, was_marking);
            self.update_comparator(time);
        }

        if edge(divider::DEMODULATOR) == Some(false) && time >= self.reset_end {
            self.set_interval((self.interval + 1) & 0x7F);
            self.is_interval_long |= self.interval & 0b11000 == 0b11000;
        }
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

    /// Connects a cassette recorder at the given clock cycle.
    pub fn connect_recorder(&mut self, recorder: Recorder, time: u64) {
        self.cassette.connect(recorder, time);
        self.update_recorder(time);
    }

    /// Disconnects the cassette recorder, if any, at the given clock cycle.
    pub fn disconnect_recorder(&mut self, time: u64) -> Option<Recorder> {
        self.update_recorder(time);
        self.cassette.disconnect()
    }

    /// Returns the speaker of the cassette recorder after it has played the sound up to the given clock cycle.
    pub fn recorder_speaker(&mut self, time: u64) -> &mut Speaker {
        self.cassette.speaker(time)
    }

    /// Receives the signal of the tape if it changes at the given clock cycle.
    #[inline]
    pub fn follow_tape(&mut self, time: u64) {
        if time >= self.cassette.next_edge {
            self.update_recorder(time);
        }
    }

    /// Lets the cassette recorder, if any, go through the clock cycles since the last time, and receives the signal of
    /// its tape. This is only done when the signal of the tape changes, when the motor starts or stops, and before the
    /// signal that is recorded can change.
    fn update_recorder(&mut self, time: u64) {
        // The comparator keeps its state without a signal, as its input then rests between its two references (IC75).
        if let Some(input) = self.cassette.advance(time, self.is_motor_on, self.tape_output) {
            self.set_tape_input(input, time);
        }
    }

    /// Sets the signal that comes from the cassette recorder, at the given clock cycle.
    fn set_tape_input(&mut self, level: bool, time: u64) {
        self.tape_input = level;
        self.update_comparator(time);
    }

    /// Updates the output of the comparator, which receives the signal of the recorder, or that of the machine itself
    /// if it is looped back. The latter comes without the delay of the input circuit, which does not change the data
    /// that is received.
    ///
    /// Each of its edges restarts the counter that measures the time until the next one, and records whether this one
    /// came before the counter reached 24 (IC76, IC77, IC83 and IC84).
    fn update_comparator(&mut self, time: u64) {
        let is_looped_back = self.circuit.has_loopback && !self.is_motor_on;
        let level = if is_looped_back { self.tape_output } else { self.tape_input };
        if level == self.comparator_output {
            return;
        }
        self.comparator_output = level;

        // This edge can also give a pulse of the clock of the USART (see [`Circuit`]), which is taken to sample the
        // new data. Both signals go through as many gates, and the USART samples about 3 periods of CLK after the edge
        // of its clock (NEC 1979, p. 335, see [`crate::usart`]).
        self.is_mark = !self.is_interval_long;
        self.is_interval_long = false;
        self.set_interval(0);
        self.reset_end = time + RESET_DURATION;
    }

    /// Sets the counter that measures the time since the last edge of the comparator.
    ///
    /// One of its outputs is the clock of the receiver for the cassette interface. On the PC-8001, it changes every
    /// 4 periods of 76.8 kHz at 600 baud. This makes 16 periods of the clock per bit, in step with the signal and with
    /// the speed of the tape. On the PC-8001mkII, it changes every 8 periods, and each change is a pulse of the clock.
    fn set_interval(&mut self, interval: u8) {
        let clocks = self.clocks();
        let changes = self.interval ^ interval;
        self.interval = interval;
        match self.channel {
            Channel::Cassette(rate) if self.circuit.has_clock_pulses => {
                if changes & 1 << (rate.receiver_clock() + 1) != 0 {
                    self.usart.rxc_rising_edge(self.received_data());
                    self.usart.rxc_falling_edge(false);
                }
            }
            _ => self.update_clocks(clocks),
        }
    }

    /// Returns the levels of the clocks of the transmitter and of the receiver. If the latter is made of pulses, it is
    /// low between them.
    fn clocks(&self) -> [bool; 2] {
        let output = |bit: u32| self.divider >> bit & 1 != 0;
        match self.channel {
            Channel::Cassette(rate) => [
                output(rate.transmitter_clock()),
                !self.circuit.has_clock_pulses && self.interval >> rate.receiver_clock() & 1 != 0,
            ],
            // The rates are in the order of the outputs of the divider.
            Channel::Connector => [output(self.connector_rate as u32); 2],
            Channel::Unused => [true; 2],
        }
    }

    /// Passes the edges of the clocks on to the USART, given the levels that they had. Selecting another channel makes
    /// one if its clock is at another level, since nothing synchronizes the selectors.
    fn update_clocks(&mut self, [was_txc_high, was_rxc_high]: [bool; 2]) {
        let [is_txc_high, is_rxc_high] = self.clocks();
        match (was_txc_high, is_txc_high) {
            (false, true) => self.usart.txc_rising_edge(),
            (true, false) => self.usart.txc_falling_edge(),
            _ => {}
        }
        match (was_rxc_high, is_rxc_high) {
            (false, true) => self.usart.rxc_rising_edge(self.received_data()),
            (true, false) => self.usart.rxc_falling_edge(false),
            _ => {}
        }
    }

    /// Returns the level of the data input of the USART.
    fn received_data(&self) -> bool {
        match self.channel {
            Channel::Cassette(_) => self.is_mark,
            Channel::Connector => !self.connector.inputs().rxd,
            Channel::Unused => true,
        }
    }

    /// Returns the carrier detection signal, which is bit 2 of port 40.
    ///
    /// With the cassette interface, this is the data itself, which is high while a tone of 2400 Hz is received. With
    /// the serial connector, it is the CD line, which is inverted if it has the levels of RS-232C.
    pub fn carrier(&self) -> bool {
        match self.channel {
            Channel::Cassette(_) => self.is_mark,
            Channel::Connector => self.connector.inputs().cd != self.circuit.has_rs232c_levels,
            Channel::Unused => true,
        }
    }

    pub fn is_motor_on(&self) -> bool {
        self.is_motor_on
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::circuits::clock::Divider;
    use crate::tape::{tests::bytes, InputCircuit, Tape};
    use std::collections::BTreeSet;
    use test_case::test_case;

    /// A character starts on the first falling edge of the clock after it is written. Selecting another channel gives
    /// this edge if the clock goes from high to low.
    #[test]
    fn clock_of_selected_channel() {
        let mut interface = SerialInterface::new(Circuit::PC8001);
        // The transmitter is enabled, with 8 bits without parity and a 0 to send.
        for (address, data) in [(0x21, 0x4E), (0x21, 0x01), (0x20, 0x00)] {
            interface.usart.write(address, data);
        }
        // The clock of the cassette interface at 600 baud rises, while that of the connector at 300 baud is low.
        interface.set_divider(1 << 4, 0);
        assert!(interface.usart.txd());

        interface.set_settings(0x20, 0);
        assert!(!interface.usart.txd());
    }

    /// A tape is converted to the bytes that the interface receives, even if its edges are so far from their places
    /// that these are not the right ones, or are lost. Bit 4 of the settings selects 1200 baud on the PC-8001mkII.
    #[test_case(false, 0x08, 220)]
    #[test_case(true, 0x08, 220)]
    #[test_case(true, 0x18, 180)]
    fn tape_conversion(is_mk2: bool, settings: u8, max_shift: u64) {
        const TICK: u64 = 832;
        const USART_CONTROL: u8 = 0x21;
        const FRAMING_ERROR: u8 = 0x20;

        let is_fast = settings & 0x10 != 0;
        let mut seed = 1u32;
        let mut random = |end: u64| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            u64::from(seed >> 8) % end
        };
        for _ in 0..100 {
            // 16 bytes between two tones of 2400 Hz.
            let frames =
                (0..16).map(|_| random(256) << 1 | 0b11 << 9).collect::<Vec<_>>().into_iter();
            let bits = frames.flat_map(|frame| (0..11).map(move |bit| frame >> bit & 1));
            let bits = [1; 20].into_iter().chain(bits).chain([1; 20]);
            let mut edges = vec![0];
            for bit in bits {
                let (length, count) = if bit == 1 { (TICK, 8) } else { (2 * TICK, 4) };
                for _ in 0..if is_fast { count / 2 } else { count } {
                    edges.push(edges[edges.len() - 1] + length);
                }
            }
            for edge in &mut edges[2..] {
                *edge = *edge + random(2 * max_shift) - max_shift;
            }
            // At 600 baud, most edges are lost at 4 places, where 9 intervals become 3.
            for _ in 0..if is_fast { 0 } else { 4 } {
                let start = 2 + random(edges.len() as u64 - 12) as usize;
                for index in start..start + 3 {
                    edges.drain(index..index + 2);
                }
            }

            let circuit = if is_mk2 { Circuit::PC8001_MK2 } else { Circuit::PC8001 };
            let mut interface = SerialInterface::new(circuit);
            interface.usart.write(USART_CONTROL, 0xCE);
            interface.usart.write(USART_CONTROL, 0x14);
            interface.set_settings(settings, 0);
            // The bytes, and whether each one lacks a stop bit.
            let mut received = vec![];
            let mut divider = Divider::new(is_mk2);
            let mut time = 0;
            for edge in &edges[1..] {
                while time + 1 < *edge {
                    time += 1;
                    let Some(value) = divider.falling_edge() else { continue };
                    interface.set_divider(value, time);
                    if interface.usart.rxrdy() {
                        let has_error = interface.usart.read(USART_CONTROL) & FRAMING_ERROR != 0;
                        received.push((interface.usart.read(0x20), has_error));
                        interface.usart.write(USART_CONTROL, 0x14);
                    }
                }
                interface.set_tape_input(!interface.tape_input, *edge);
            }
            // At 1200 baud, the few bytes between two errors may not be recognized.
            if is_fast && received.iter().any(|(_, has_error)| *has_error) {
                continue;
            }

            let circuit = if is_mk2 { InputCircuit::PC8001_MK2 } else { InputCircuit::PC8001 };
            let intervals = edges.windows(2).map(|pair| pair[1] - pair[0]).collect();
            let converted = bytes(&Tape::from_intervals(intervals), circuit);
            // The numbers of converted bytes that can match those received so far. After an error, a byte can begin in
            // the middle of the missing stop bit, and is then left out as well.
            let mut counts = BTreeSet::from([0]);
            let mut had_error = false;
            for (byte, has_error) in received {
                if !has_error {
                    let is_same = |count: &&usize| converted.get(**count) == Some(&byte);
                    let same = counts.iter().filter(is_same).map(|count| count + 1);
                    let left_out = counts.iter().copied().filter(|_| had_error);
                    counts = same.chain(left_out).collect();
                }
                had_error = has_error;
            }
            assert!(counts.contains(&converted.len()));
        }
    }
}
