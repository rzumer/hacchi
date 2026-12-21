//! The instructions written to the chip and the status read from it.

use super::{Parity, Variant};

/// The mode instruction, which follows a reset and defines the format of characters.
#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub(crate) struct Mode(pub u8);

impl Mode {
    /// The mode in effect between a reset and the next mode instruction, while the chip is idle.
    /// NEC (1984) states that resets force the µPD8251AF into this mode: asynchronous, with a clock
    /// factor of 64. All that matters here is that SYNDET is an inactive output.
    pub const RESET: Mode = Mode(0x03);

    pub fn is_synchronous(self) -> bool {
        self.0 & 0x03 == 0
    }

    /// Returns the number of clock periods per bit, which is always 1 in synchronous mode.
    pub fn clock_factor(self) -> u8 {
        match self.0 & 0x03 {
            2 => 16,
            3 => 64,
            _ => 1,
        }
    }

    /// Returns the number of data bits in a character, excluding the parity bit.
    pub fn character_length(self) -> u8 {
        5 + (self.0 >> 2 & 0x03)
    }

    /// Returns the number of parity bits in a character.
    pub fn parity_length(self) -> u8 {
        self.0 >> 4 & 0x01
    }

    /// Returns the parity of characters, if they have a parity bit.
    pub fn parity(self) -> Option<Parity> {
        let parity = if self.0 & 0x20 != 0 { Parity::Even } else { Parity::Odd };
        (self.parity_length() != 0).then_some(parity)
    }

    /// Returns the parity bit that goes with a character.
    pub fn parity_bit(self, character: u8) -> bool {
        let is_even = self.0 & 0x20 != 0;
        let is_odd_character = character.count_ones() % 2 != 0;
        is_odd_character == is_even
    }

    /// Returns a character without its unused upper bits.
    pub fn truncate(self, character: u8) -> u8 {
        character & (0xFF >> (8 - self.character_length()))
    }

    /// Returns the number of clock periods by which stop bits exceed the length of a bit.
    ///
    /// Since characters start on a falling edge of the clock, 1.5 stop bits can only be rounded up
    /// with a clock factor of 1. The documents do not mention this, nor what happens with the
    /// invalid setting (00), which gives a single stop bit here.
    pub fn extra_stop_clocks(self) -> u8 {
        match self.0 >> 6 {
            _ if self.is_synchronous() => 0,
            2 => self.clock_factor().div_ceil(2),
            3 => self.clock_factor(),
            _ => 0,
        }
    }

    /// Returns whether character synchronization is indicated by the SYNDET pin (ESD bit).
    pub fn is_externally_synchronized(self) -> bool {
        self.is_synchronous() && self.0 & 0x40 != 0
    }

    /// Returns whether two SYNC characters are used rather than one (inverse of the SCS bit).
    pub fn has_double_sync(self) -> bool {
        self.is_synchronous() && self.0 & 0x80 == 0
    }
}

/// The properties of the chip that the transmitter and the receiver both depend on.
#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub(crate) struct Format {
    pub variant: Variant,
    pub mode: Mode,
    pub sync_characters: [u8; 2],
}

/// The bits of command instructions.
pub(crate) mod command {
    pub const TRANSMIT_ENABLE: u8 = 0x01;
    pub const DATA_TERMINAL_READY: u8 = 0x02;
    pub const RECEIVE_ENABLE: u8 = 0x04;
    pub const SEND_BREAK: u8 = 0x08;
    pub const ERROR_RESET: u8 = 0x10;
    pub const REQUEST_TO_SEND: u8 = 0x20;
    pub const INTERNAL_RESET: u8 = 0x40;
    pub const ENTER_HUNT: u8 = 0x80;
}

/// The bits of the status register.
pub(crate) mod status {
    pub const TRANSMITTER_READY: u8 = 0x01;
    pub const RECEIVER_READY: u8 = 0x02;
    pub const TRANSMITTER_EMPTY: u8 = 0x04;
    pub const PARITY_ERROR: u8 = 0x08;
    pub const OVERRUN_ERROR: u8 = 0x10;
    pub const FRAMING_ERROR: u8 = 0x20;
    pub const SYNC_OR_BREAK_DETECT: u8 = 0x40;
    pub const DATA_SET_READY: u8 = 0x80;
}
