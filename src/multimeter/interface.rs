//! The HP-IB board of the multimeter, which receives commands from the bus and sends readings.
//!
//! Its processor runs a program of which no dump was found, so the delays are those of table 3-2. The board activates
//! NRFD and NDAC as soon as ATN is active, without the processor (figure 8-15). The processor is taken to release NRFD
//! at once, as the manual does not tell how long it needs.

use crate::clock::{Duration, MICROSECOND};
use crate::ieee488::Lines;
use std::collections::VecDeque;

/// The length of a message, which gives a reading.
pub const MESSAGE_LENGTH: usize = 13;
/// The time that the board typically takes to read a character, and the longest that it takes to send one. The latter
/// is taken to be for each character, like the former.
const READING_TIME: Duration = 100 * MICROSECOND;
const SENDING_TIME: Duration = 900 * MICROSECOND;

/// The progress of the reception of a byte.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
enum Reception {
    #[default]
    Ready,
    /// The board reads the byte, for the given time.
    Reading(Duration),
    /// It has read the byte, and waits for the end of DAV.
    Accepted,
}

/// The progress of the transmission of a byte.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
enum Transmission {
    #[default]
    Idle,
    /// The byte is on the data lines, and can be valid after the given time.
    Preparing(Duration),
    /// The byte is valid, and the board waits for the listeners to accept it.
    Valid,
}

/// The HP-IB board.
#[derive(Debug, Default)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Interface {
    /// The address on the bus, from 0 to 30.
    address: u8,
    pub is_listener: bool,
    pub is_talker: bool,
    /// Whether the controller starts the measurements.
    pub is_remote: bool,
    /// The lines that the board drives.
    pub lines: Lines,
    reception: Reception,
    transmission: Transmission,
    /// The characters that are left to send.
    message: VecDeque<u8>,
}

impl Interface {
    pub fn new(address: u8) -> Self {
        Self { address, ..Self::default() }
    }

    pub fn address(&self) -> u8 {
        self.address
    }

    /// Lets time pass, given the state of the bus. Returns whether the controller asked for a measurement.
    pub fn advance(&mut self, duration: Duration, bus: Lines) -> bool {
        if bus.ifc {
            self.is_listener = false;
            self.stop_talking();
        }
        self.is_remote &= bus.ren;
        self.send(duration, bus);
        // The multimeter has no use for data.
        self.receive(duration, bus) && bus.atn && self.execute(bus.data & 0x7F, bus.ren)
    }

    /// Replaces the message with a new one, unless a part of it is already sent.
    pub fn set_message(&mut self, message: [u8; MESSAGE_LENGTH]) {
        if self.message.is_empty() || self.message.len() == MESSAGE_LENGTH && !self.lines.dav {
            self.message = message.into();
            self.transmission = Transmission::Idle;
        }
    }

    /// Follows the handshake of a byte that the board receives. Returns whether it has just read the byte.
    fn receive(&mut self, duration: Duration, bus: Lines) -> bool {
        let is_receiving = bus.atn || self.is_listener;
        let mut has_read = false;
        self.reception = match self.reception {
            Reception::Ready if is_receiving && bus.dav => Reception::Reading(READING_TIME),
            Reception::Reading(time) if time > duration => Reception::Reading(time - duration),
            Reception::Reading(_) => {
                has_read = true;
                Reception::Accepted
            }
            Reception::Accepted if !bus.dav => Reception::Ready,
            reception => reception,
        };
        self.lines.nrfd = is_receiving && self.reception != Reception::Ready;
        self.lines.ndac = is_receiving && self.reception != Reception::Accepted;
        has_read
    }

    /// Follows the handshake of a byte that the board sends. EOI is taken to come with the last one. The manual only
    /// describes the line in general (p. 2-2), but the board has a driver for it (figure 8-15).
    fn send(&mut self, duration: Duration, bus: Lines) {
        let byte = self.message.front().filter(|_| self.is_talker && !bus.atn);
        let Some(byte) = byte.copied() else {
            self.transmission = Transmission::Idle;
            (self.lines.data, self.lines.dav, self.lines.eoi) = (0, false, false);
            return;
        };
        match self.transmission {
            Transmission::Idle => {
                self.lines.data = byte;
                self.lines.eoi = self.message.len() == 1;
                self.transmission = Transmission::Preparing(SENDING_TIME);
            }
            Transmission::Preparing(time) if time > duration => {
                self.transmission = Transmission::Preparing(time - duration);
            }
            // Without any listener, both lines are inactive, which the board checks first (figure 3-13).
            Transmission::Preparing(_) if !bus.nrfd && bus.ndac => {
                self.lines.dav = true;
                self.transmission = Transmission::Valid;
            }
            Transmission::Valid if !bus.ndac => {
                self.lines.dav = false;
                self.message.pop_front();
                self.transmission = Transmission::Idle;
            }
            _ => {}
        }
    }

    /// Carries out a command of the controller (table 3-4). Returns whether it asks for a measurement.
    fn execute(&mut self, command: u8, is_remote_enabled: bool) -> bool {
        let is_own_address = self.address == command & 0x1F;
        match command {
            // GTL, go to local.
            0x01 if self.is_listener => self.is_remote = false,
            // GET, group execute trigger. Without remote control, the measurements do not wait for it.
            0x08 if self.is_listener && self.is_remote => {
                self.message.clear();
                return true;
            }
            // UNL, unlisten.
            0x3F => self.is_listener = false,
            0x20..=0x3E if is_own_address => {
                self.is_listener = true;
                self.is_remote |= is_remote_enabled;
                self.stop_talking();
            }
            0x40..=0x5E if is_own_address => {
                self.is_talker = true;
                self.is_listener = false;
            }
            // The address of another talker, or UNT, untalk.
            0x40..=0x5F => self.stop_talking(),
            _ => {}
        }
        false
    }

    /// Stops sending the message. The rest of it is lost if a part is already sent.
    fn stop_talking(&mut self) {
        self.is_talker = false;
        if self.message.len() < MESSAGE_LENGTH {
            self.message.clear();
        }
    }
}
