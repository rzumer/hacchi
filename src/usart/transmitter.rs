//! The transmitter, which converts characters to a serial data stream.

use super::registers::{Mode, Settings};
use super::Variant;

/// The transmitter: a data buffer followed by a parallel-to-serial converter.
#[derive(Clone, Debug)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub(crate) struct Transmitter {
    /// The character written by the CPU that waits for the converter to be available.
    buffer: Option<u8>,
    /// Whether the buffered character is to be sent even if the transmitter is disabled.
    released: bool,

    /// The remaining bits to send, from the least significant one, including framing bits.
    converter: u16,
    /// The number of bits that remain in the converter.
    converter_length: u8,
    /// Whether the converter has run out of characters, which is what the TxEMPTY pin indicates.
    converter_empty: bool,

    /// The level of the bit being sent.
    level: bool,
    /// The number of clock periods that remain in the bit being sent, or 0 if there is none.
    clocks: u8,
    /// Whether the bit being sent is the last one of a character, and its center is yet to come.
    is_last_bit: bool,

    /// Whether a character was sent since the last reset.
    has_started: bool,
    /// Whether the second SYNC character of a pair must come next.
    is_sync_pending: bool,
}

impl Default for Transmitter {
    /// Returns the state of the transmitter following a reset, which is marking and empty.
    fn default() -> Self {
        Self {
            buffer: None,
            released: false,
            converter: 0,
            converter_length: 0,
            converter_empty: true,
            level: true,
            clocks: 0,
            is_last_bit: false,
            has_started: false,
            is_sync_pending: false,
        }
    }
}

impl Transmitter {
    /// Puts a character in the buffer, replacing the previous one if it is still there.
    pub fn write(&mut self, character: u8) {
        self.buffer = Some(character);
    }

    /// Replaces the character in the buffer, if any.
    pub fn overwrite(&mut self, value: u8) {
        if let Some(character) = &mut self.buffer {
            *character = value;
        }
    }

    /// Takes note of the current state of the transmitter enable signal, the combination of the
    /// TxEN bit and the CTS pin, after a change to it or to the buffer.
    ///
    /// The 8251A does not stop until it has sent all of the data that was written before it was
    /// disabled, whereas the 8251 only sends data for as long as it is enabled.
    pub fn update(&mut self, is_enabled: bool, variant: Variant) {
        if is_enabled && variant == Variant::I8251A && self.buffer.is_some() {
            self.released = true;
        }
    }

    /// Returns the level of the serial data, not considering breaks.
    pub fn level(&self, is_enabled: bool, settings: &Settings) -> bool {
        if is_enabled || settings.variant == Variant::I8251A {
            return self.level;
        }

        // Disabling the 8251 clamps its output immediately, even in the middle of a character.
        // It is marking in asynchronous mode, but spacing in synchronous mode (Smith, hint 3).
        // We take it that the clamp does not stop the converter, since the TxEN bit does not affect
        // TxEMPTY (NEC 1977), and that it requires a transmission to have taken place in synchronous
        // mode, since the line is marking until then (NEC 1977).
        !(settings.mode.is_synchronous() && self.has_started)
    }

    /// Returns whether the buffer can accept a character.
    pub fn is_ready(&self) -> bool {
        self.buffer.is_none()
    }

    /// Returns whether there is nothing to send, which is the state of the TxEMPTY pin.
    ///
    /// It remains active when a character is written while the transmitter is disabled. NEC and Intel
    /// (1979) state that it is reset by any character regardless of the TxEN bit, but their diagrams
    /// contradict it in this case, as does the text of Intel (1986).
    pub fn is_empty(&self, is_enabled: bool) -> bool {
        let is_loading = self.buffer.is_some() && self.can_load(is_enabled);
        self.converter_empty && !is_loading
    }

    /// Advances to the center of a bit if it is as long as a clock period.
    pub fn rising_edge(&mut self, is_enabled: bool, settings: &Settings) {
        if self.is_last_bit && settings.mode.clock_factor() == 1 {
            self.reach_last_center(is_enabled, settings.mode);
        }
    }

    /// Advances to the next bit or, if it is longer than a clock period, possibly to its center.
    pub fn falling_edge(&mut self, is_enabled: bool, settings: &Settings) {
        let half_bit = settings.mode.clock_factor() / 2;

        self.clocks = self.clocks.saturating_sub(1);
        if self.clocks == 0 {
            self.start_bit(is_enabled, settings);
        } else if self.is_last_bit && self.clocks == half_bit + settings.mode.extra_stop_clocks() {
            self.reach_last_center(is_enabled, settings.mode);
        }
    }

    /// Outputs the next bit, if any.
    ///
    /// An idle transmitter gets here on every falling edge, so that a character starts on the first
    /// falling edge after it is written, regardless of the clock factor. NEC (1984, item 14) only
    /// states this for the first character that follows a reset, which may also start on the second
    /// edge on the µPD8251A. Later characters are assumed to do the same. MAME instead makes them
    /// wait for the next bit boundary of the previous character.
    fn start_bit(&mut self, is_enabled: bool, settings: &Settings) {
        if self.converter_length == 0 && !self.load_character(is_enabled, settings.mode) {
            self.load_sync(is_enabled, settings);
        }

        self.is_last_bit = self.converter_length == 1;
        if self.converter_length == 0 {
            self.level = true;
            return;
        }

        self.level = self.converter & 1 != 0;
        self.converter >>= 1;
        self.converter_length -= 1;
        self.clocks = settings.mode.clock_factor();
        if self.is_last_bit {
            self.clocks += settings.mode.extra_stop_clocks();
        }
    }

    /// Makes the converter available at the center of the last bit of a character.
    ///
    /// In the diagrams of Intel and NEC, which feature two stop bits, this is the center of the
    /// first one. The second one merely delays the next character.
    fn reach_last_center(&mut self, is_enabled: bool, mode: Mode) {
        self.is_last_bit = false;
        if !self.load_character(is_enabled, mode) {
            self.converter_empty = true;
        }
    }

    /// Returns whether the buffered character can be sent.
    fn can_load(&self, is_enabled: bool) -> bool {
        is_enabled || self.released
    }

    /// Moves the buffered character to the converter if possible, and returns whether it was.
    fn load_character(&mut self, is_enabled: bool, mode: Mode) -> bool {
        // A pair of SYNC characters must be complete before data can resume.
        if self.is_sync_pending || !self.can_load(is_enabled) {
            return false;
        }

        let Some(character) = self.buffer.take() else {
            return false;
        };

        self.load_converter(character, mode);
        self.converter_empty = false;
        self.has_started = true;
        self.released = false;
        true
    }

    /// Fills a gap between characters in synchronous mode with SYNC characters.
    ///
    /// They are not sent before the first character (Smith). It is not known whether they resume
    /// along with the transmitter if it is disabled then enabled again without further data. We
    /// assume that they do.
    fn load_sync(&mut self, is_enabled: bool, settings: &Settings) {
        if self.is_sync_pending {
            self.is_sync_pending = false;
            self.load_converter(settings.sync_characters[1], settings.mode);
        } else if settings.mode.is_synchronous() && self.has_started && is_enabled {
            self.is_sync_pending = settings.mode.has_double_sync();
            self.load_converter(settings.sync_characters[0], settings.mode);
        } else {
            return;
        }

        // TxEMPTY pulses before each SYNC character on the 8251 (NEC 1977), but remains active
        // until the next data character on the 8251A (Intel).
        if settings.variant == Variant::I8251 {
            self.converter_empty = false;
        }
    }

    /// Loads a character in the converter along with its parity bit and framing bits.
    fn load_converter(&mut self, character: u8, mode: Mode) {
        let character = mode.truncate(character);
        self.converter = u16::from(character);
        self.converter_length = mode.character_length();

        if let Some(parity) = mode.parity() {
            self.converter |= u16::from(parity.bit(character)) << self.converter_length;
            self.converter_length += 1;
        }

        if !mode.is_synchronous() {
            // Add a start bit and a stop bit. Further stop bits only extend the latter.
            self.converter |= 1 << self.converter_length;
            self.converter <<= 1;
            self.converter_length += 2;
        }
    }
}
