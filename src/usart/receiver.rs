//! The receiver, which converts a serial data stream to characters.

use super::registers::{status, Format};
use super::Variant;

/// What the receiver does with the next bit.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
enum Phase {
    /// Wait for the line to be marking (high), before any start bit can be recognized.
    Initialization,
    /// Wait for a start bit.
    Idle,
    /// Wait for the center of a start bit to validate it.
    StartBit,
    /// Assemble a character.
    Character,
    /// Compare the last bits to the first SYNC character after each bit.
    Hunt,
}

/// The receiver: a serial-to-parallel converter followed by a data buffer.
#[derive(Clone, Debug)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub(crate) struct Receiver {
    phase: Phase,
    /// The number of clock periods that remain until the next bit is sampled.
    clocks: u8,
    /// The number of bits that remain in the character being assembled, including framing bits.
    remaining_bits: u8,
    /// The last bits received, the latest one being the most significant.
    converter: u16,

    /// The last character received.
    buffer: u8,
    /// Whether the CPU has yet to read the character in the buffer.
    is_full: bool,
    /// The error flags, at their positions in the status register.
    errors: u8,

    /// Whether character boundaries are unknown in synchronous mode.
    is_hunting: bool,
    /// Whether the last character was the first SYNC character.
    has_first_sync: bool,
    /// The sync detect flip-flop.
    sync_detected: bool,
    /// The last level sampled on the SYNDET pin when it is an input.
    sync_input: bool,

    /// Whether the line has remained spacing (low) since the beginning of the last character.
    is_break_suspected: bool,
    /// Whether the line has remained spacing for two characters.
    is_break_detected: bool,
}

impl Receiver {
    /// Returns the state of the receiver following a reset.
    ///
    /// The 8251A does not mistake an unused input for a break, as it must first find the line in the
    /// marking state. This is one of its enhancements over the 8251.
    pub fn new(variant: Variant) -> Self {
        Self {
            phase: match variant {
                Variant::I8251 => Phase::Idle,
                Variant::I8251A => Phase::Initialization,
            },
            clocks: 0,
            remaining_bits: 0,
            converter: 0xFFFF,
            buffer: 0,
            is_full: false,
            errors: 0,
            is_hunting: false,
            has_first_sync: false,
            sync_detected: false,
            sync_input: false,
            is_break_suspected: false,
            is_break_detected: false,
        }
    }

    /// Starts to receive characters in the format that was just set.
    ///
    /// The receiver hunts for SYNC characters from this point on in synchronous mode (Smith). Intel
    /// advises to include the enter hunt bit in the first command of the 8251A anyway.
    pub fn initialize(&mut self, format: &Format) {
        if format.mode.is_synchronous() {
            self.hunt(format.variant);
        }
    }

    /// Starts looking for SYNC characters at every bit boundary.
    pub fn hunt(&mut self, variant: Variant) {
        self.phase = Phase::Hunt;
        self.is_hunting = true;
        self.has_first_sync = false;

        // The 8251A discards previous bits, so that they cannot be part of a false SYNC character.
        if variant == Variant::I8251A {
            self.converter = 0xFFFF;
        }
    }

    /// Clears the error flags.
    pub fn reset_errors(&mut self) {
        self.errors = 0;
    }

    /// Takes note of the current state of the RxE bit after a command.
    ///
    /// It only masks RxRDY on the 8251, which can therefore signal a character that was received
    /// beforehand once it is enabled (Smith, hint 2; NEC calls it a faulty RxRDY). On the 8251A,
    /// RxRDY is held in the reset state instead (Intel), although NEC maintains their warning.
    pub fn update(&mut self, is_enabled: bool, variant: Variant) {
        if !is_enabled && variant == Variant::I8251A {
            self.is_full = false;
        }
    }

    /// Reads the last character received.
    pub fn read(&mut self) -> u8 {
        self.is_full = false;
        self.buffer
    }

    /// Returns whether a character is ready to be read, which is the state of the RxRDY pin.
    pub fn is_ready(&self, is_enabled: bool) -> bool {
        self.is_full && is_enabled
    }

    /// Returns the error flags, at their positions in the status register.
    pub fn errors(&self) -> u8 {
        self.errors
    }

    /// Returns the sync detect or break detect bit of the status register, as applicable.
    pub fn has_detected(&self, format: &Format) -> bool {
        if !format.mode.is_synchronous() {
            self.is_break_detected
        } else if format.mode.is_externally_synchronized() && format.variant == Variant::I8251 {
            // The flip-flop for external synchronization is an enhancement of the 8251A. We infer
            // that the status of the 8251 is the level of the pin, as NEC (1977) defines it.
            self.sync_input
        } else {
            self.sync_detected
        }
    }

    /// Clears the sync detect flip-flop. Breaks only end with the line returning to a mark.
    pub fn acknowledge_sync(&mut self) {
        self.sync_detected = false;
    }

    /// Samples the SYNDET pin.
    ///
    /// When it is an input, its activation sets the sync detect flip-flop and, in hunt mode, marks
    /// the beginning of the first character, whose first bit is sampled on the next rising edge.
    pub fn falling_edge(&mut self, sync: bool, format: &Format) {
        let is_activated = sync && !self.sync_input;
        self.sync_input = sync;

        if is_activated && format.mode.is_externally_synchronized() {
            self.sync_detected = true;
            if self.is_hunting {
                self.is_hunting = false;
                self.start_character(format);
            }
        }
    }

    /// Samples the RxD pin.
    pub fn rising_edge(&mut self, data: bool, is_enabled: bool, format: &Format) {
        if data {
            self.is_break_suspected = false;
            self.is_break_detected = false;
        }

        match self.phase {
            Phase::Initialization => {
                if data {
                    self.phase = Phase::Idle;
                }
            }
            Phase::Idle => {
                // The 8251 receives characters even if it is disabled (Smith), but the 8251A must
                // be enabled to recognize a start bit (Intel).
                if !data && (is_enabled || format.variant == Variant::I8251) {
                    self.find_start_bit(format);
                }
            }
            Phase::StartBit => {
                self.clocks -= 1;
                if self.clocks == 0 {
                    if data {
                        // This was noise, or the receiver started in the middle of a character.
                        self.phase = Phase::Idle;
                    } else {
                        self.start_character(format);
                    }
                }
            }
            Phase::Character => {
                self.clocks -= 1;
                if self.clocks == 0 {
                    self.clocks = format.mode.clock_factor();
                    self.shift(data);
                    self.remaining_bits -= 1;
                    if self.remaining_bits == 0 {
                        self.end_character(is_enabled, format);
                    }
                }
            }
            Phase::Hunt => {
                self.shift(data);
                self.compare_bits(is_enabled, format);
            }
        }
    }

    /// Shifts a bit in the converter.
    fn shift(&mut self, bit: bool) {
        self.converter = self.converter >> 1 | u16::from(bit) << 15;
    }

    /// Returns the bits received before the latest ones, as many as can fit in a character.
    fn bits_before(&self, latest_bits: u8, format: &Format) -> u8 {
        let length = format.mode.character_length();
        format.mode.truncate((self.converter >> (16 - latest_bits - length)) as u8)
    }

    /// Handles a low level on the line while waiting for a start bit.
    ///
    /// The level is what matters rather than the transition (Smith), so that a continuous break
    /// is received as a series of characters.
    ///
    /// The center of the start bit comes 8 clock periods after the transition with a clock factor of
    /// 16 (Intel; NEC). Since the line is only sampled on rising edges, they are counted from the
    /// edge that finds it low, which comes up to one period after the transition itself. This agrees
    /// with the lengths that Oki lists for a pulse: it is ignored below 7 periods, and taken for a
    /// start bit from 9 periods on.
    fn find_start_bit(&mut self, format: &Format) {
        match format.mode.clock_factor() {
            // The start bit is only validated with a factor of 16 or 64 (Intel).
            1 => self.start_character(format),
            clock_factor => {
                self.phase = Phase::StartBit;
                self.clocks = clock_factor / 2;
            }
        }
    }

    /// Starts to assemble a character, beginning with its first data bit.
    fn start_character(&mut self, format: &Format) {
        let mode = format.mode;
        let stop_length = if mode.is_synchronous() { 0 } else { 1 };

        self.phase = Phase::Character;
        self.clocks = mode.clock_factor();
        self.remaining_bits = mode.character_length() + mode.parity_length() + stop_length;
    }

    /// Looks for the first SYNC character in the latest bits while in hunt mode.
    fn compare_bits(&mut self, is_enabled: bool, format: &Format) {
        // The detection of SYNC characters is disabled by external synchronization on the 8251A.
        // Since this is one of its enhancements, we infer that both are active at once on the 8251.
        if format.mode.is_externally_synchronized() && format.variant == Variant::I8251A {
            return;
        }

        if self.bits_before(0, format) == format.mode.truncate(format.sync_characters[0]) {
            // This is the end of a character, except for its parity bit.
            self.phase = Phase::Character;
            self.clocks = 1;
            self.remaining_bits = format.mode.parity_length();
            if self.remaining_bits == 0 {
                self.end_character(is_enabled, format);
            }
        }
    }

    /// Processes a character after its last bit was received.
    fn end_character(&mut self, is_enabled: bool, format: &Format) {
        if format.mode.is_synchronous() {
            self.end_synchronous_character(is_enabled, format);
        } else {
            self.end_asynchronous_character(is_enabled, format);
        }
    }

    fn end_asynchronous_character(&mut self, is_enabled: bool, format: &Format) {
        let parity_length = format.mode.parity_length();
        let framing_length = parity_length + 1;
        let has_stop_bit = self.converter & 0x8000 != 0;

        if !has_stop_bit {
            self.errors |= status::FRAMING_ERROR;
        }

        self.store(self.bits_before(framing_length, format), 1, is_enabled, format);

        // Receive breaks as characters with framing errors (Smith, hint 5). The 8251A also detects
        // them after two contiguous characters (Intel), or even just one according to NEC (1979).
        // NEC (1984) lists the latter as a defect of the µPD8251A, corrected in the µPD8251AF.
        self.phase = Phase::Idle;
        if format.variant == Variant::I8251A && !has_stop_bit {
            let received_bits = format.mode.character_length() + framing_length;
            let is_spacing = self.converter >> (16 - received_bits) == 0;

            if is_spacing && self.is_break_suspected {
                // The 8251A handles breaks by itself, relieving the CPU of this task (Intel), and a
                // character at the end of a break is a defect (NEC 1984, item 16). Both suggest that
                // the receiver is inactive from here until the line returns to a mark, which is
                // assumed. Mitsubishi describes the opposite for its own chip, which keeps activating
                // RxRDY during a break.
                self.is_break_detected = true;
                self.phase = Phase::Initialization;
            }

            self.is_break_suspected = is_spacing;
        }
    }

    fn end_synchronous_character(&mut self, is_enabled: bool, format: &Format) {
        let character = self.bits_before(format.mode.parity_length(), format);

        // The two SYNC characters must be contiguous (Smith; Intel). Intel also counts this rule
        // among the enhancements of the 8251A, as if the 8251 did otherwise, but no document says
        // what it would do instead, and Osborne describes the same rule for the 8251.
        let [first_sync, second_sync] = format.sync_characters.map(|c| format.mode.truncate(c));
        let is_detected = if format.mode.has_double_sync() {
            self.has_first_sync && character == second_sync
        } else {
            character == first_sync
        };
        self.has_first_sync = character == first_sync;

        // SYNC characters are still detected once synchronized, but only at character boundaries.
        self.sync_detected |= is_detected && !format.mode.is_externally_synchronized();

        if !self.is_hunting {
            self.store(character, 0, is_enabled, format);
        } else if is_detected {
            // The SYNC characters that end hunt mode do not go to the buffer (Smith).
            self.is_hunting = false;
        } else if !self.has_first_sync {
            self.phase = Phase::Hunt;
            return;
        }

        self.start_character(format);
    }

    /// Stores a character in the buffer and updates the parity and overrun error flags.
    fn store(&mut self, character: u8, stop_length: u8, is_enabled: bool, format: &Format) {
        if format.mode.parity_length() != 0 {
            let parity_bit = self.converter >> (15 - stop_length) & 1 != 0;
            if parity_bit != format.mode.parity_bit(character) {
                self.errors |= status::PARITY_ERROR;
            }
        }

        if self.is_full {
            self.errors |= status::OVERRUN_ERROR;
        }

        self.buffer = character;
        self.is_full = is_enabled || format.variant == Variant::I8251;
    }
}
