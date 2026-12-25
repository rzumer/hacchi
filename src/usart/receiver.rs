//! The receiver, which converts a serial data stream to characters.

use super::registers::{status, Settings};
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
    /// The RxE bit of the last command.
    is_enabled: bool,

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
            is_enabled: false,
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

    /// Sets the RxE bit after a command.
    ///
    /// It only masks RxRDY on the 8251, which can therefore signal a character that was received
    /// beforehand once it is enabled (Smith, hint 2; NEC calls it a faulty RxRDY). On the 8251A,
    /// RxRDY is held in the reset state instead (Intel), although NEC maintains their warning.
    pub fn set_enabled(&mut self, is_enabled: bool, variant: Variant) {
        self.is_enabled = is_enabled;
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
    pub fn is_ready(&self) -> bool {
        self.is_full && self.is_enabled
    }

    /// Returns the error flags, at their positions in the status register.
    pub fn errors(&self) -> u8 {
        self.errors
    }

    /// Returns the sync detect or break detect bit of the status register, as applicable.
    pub fn has_detected(&self, settings: &Settings) -> bool {
        if !settings.mode.is_synchronous() {
            self.is_break_detected
        } else if settings.mode.is_externally_synchronized() && settings.variant == Variant::I8251 {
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
    pub fn falling_edge(&mut self, sync: bool, settings: &Settings) {
        let is_activated = sync && !self.sync_input;
        self.sync_input = sync;

        if is_activated && settings.mode.is_externally_synchronized() {
            self.sync_detected = true;
            if self.is_hunting {
                self.is_hunting = false;
                self.start_character(settings);
            }
        }
    }

    /// Samples the RxD pin.
    pub fn rising_edge(&mut self, data: bool, settings: &Settings) {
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
                if !data && (self.is_enabled || settings.variant == Variant::I8251) {
                    self.find_start_bit(settings);
                }
            }
            Phase::StartBit => {
                self.clocks -= 1;
                if self.clocks == 0 {
                    if data {
                        // This was noise, or the receiver started in the middle of a character.
                        self.phase = Phase::Idle;
                    } else {
                        self.start_character(settings);
                    }
                }
            }
            Phase::Character => {
                self.clocks -= 1;
                if self.clocks == 0 {
                    self.clocks = settings.mode.clock_factor();
                    self.shift(data);
                    self.remaining_bits -= 1;
                    if self.remaining_bits == 0 {
                        self.end_character(settings);
                    }
                }
            }
            Phase::Hunt => {
                self.shift(data);
                self.compare_bits(settings);
            }
        }
    }

    /// Shifts a bit in the converter.
    fn shift(&mut self, bit: bool) {
        self.converter = self.converter >> 1 | u16::from(bit) << 15;
    }

    /// Returns the bits received before the latest ones, as many as can fit in a character.
    fn bits_before(&self, latest_bits: u8, settings: &Settings) -> u8 {
        let length = settings.mode.character_length();
        settings.mode.truncate((self.converter >> (16 - latest_bits - length)) as u8)
    }

    /// Handles a low level on the line while waiting for a start bit.
    ///
    /// The level is what matters rather than the transition on the 8251 (Smith), so that a
    /// continuous break is received as a series of characters. This is assumed of the 8251A as
    /// well, although its documents mention a falling edge (Intel 1986; Mitsubishi, p. 9-42).
    ///
    /// The center of the start bit comes 8 clock periods after the transition with a clock factor of
    /// 16 (Intel; NEC). Since the line is only sampled on rising edges, they are counted from the
    /// edge that finds it low, which comes up to one period after the transition itself. This agrees
    /// with the lengths that Oki lists for a pulse: it is ignored below 7 periods, and taken for a
    /// start bit from 9 periods on.
    fn find_start_bit(&mut self, settings: &Settings) {
        match settings.mode.clock_factor() {
            // The start bit is only validated with a factor of 16 or 64 (Intel).
            1 => self.start_character(settings),
            clock_factor => {
                self.phase = Phase::StartBit;
                self.clocks = clock_factor / 2;
            }
        }
    }

    /// Starts to assemble a character, beginning with its first data bit.
    fn start_character(&mut self, settings: &Settings) {
        let mode = settings.mode;
        let stop_length = if mode.is_synchronous() { 0 } else { 1 };

        self.phase = Phase::Character;
        self.clocks = mode.clock_factor();
        self.remaining_bits = mode.character_length() + mode.parity_length() + stop_length;
    }

    /// Looks for the first SYNC character in the latest bits while in hunt mode.
    fn compare_bits(&mut self, settings: &Settings) {
        // The detection of SYNC characters is disabled by external synchronization on the 8251A.
        // Since this is one of its enhancements, we infer that both are active at once on the 8251.
        if settings.mode.is_externally_synchronized() && settings.variant == Variant::I8251A {
            return;
        }

        if self.bits_before(0, settings) == settings.mode.truncate(settings.sync_characters[0]) {
            // This is the end of a character, except for its parity bit.
            self.phase = Phase::Character;
            self.clocks = 1;
            self.remaining_bits = settings.mode.parity_length();
            if self.remaining_bits == 0 {
                self.end_character(settings);
            }
        }
    }

    /// Processes a character after its last bit was received.
    fn end_character(&mut self, settings: &Settings) {
        if settings.mode.is_synchronous() {
            self.end_synchronous_character(settings);
        } else {
            self.end_asynchronous_character(settings);
        }
    }

    fn end_asynchronous_character(&mut self, settings: &Settings) {
        let parity_length = settings.mode.parity_length();
        let framing_length = parity_length + 1;
        let has_stop_bit = self.converter & 0x8000 != 0;

        if !has_stop_bit {
            self.errors |= status::FRAMING_ERROR;
        }

        self.store(self.bits_before(framing_length, settings), 1, settings);

        // The search for a start bit is assumed to resume at once, in the center of the stop bit.
        // This only matters if the latter is low, as in a break.
        self.phase = Phase::Idle;

        // Receive breaks as characters with framing errors (Smith, hint 5). The 8251A also detects
        // them after two contiguous characters (Intel), or even just one according to NEC (1979).
        // NEC (1984) lists the latter as a defect of the µPD8251A, corrected in the µPD8251AF.
        if settings.variant == Variant::I8251A && !has_stop_bit {
            let received_bits = settings.mode.character_length() + framing_length;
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

    fn end_synchronous_character(&mut self, settings: &Settings) {
        let character = self.bits_before(settings.mode.parity_length(), settings);

        // The two SYNC characters must be contiguous (Smith; Intel). Intel also counts this rule
        // among the enhancements of the 8251A, as if the 8251 did otherwise, but no document says
        // what it would do instead, and Osborne describes the same rule for the 8251.
        let [first_sync, second_sync] = settings.sync_characters.map(|c| settings.mode.truncate(c));
        let is_detected = if settings.mode.has_double_sync() {
            self.has_first_sync && character == second_sync
        } else {
            character == first_sync
        };
        self.has_first_sync = character == first_sync;

        // SYNC characters are still detected once synchronized, but only at character boundaries.
        self.sync_detected |= is_detected && !settings.mode.is_externally_synchronized();

        if !self.is_hunting {
            self.store(character, 0, settings);
        } else if is_detected {
            // The SYNC characters that end hunt mode do not go to the buffer (Smith).
            self.is_hunting = false;
        } else if !self.has_first_sync {
            self.phase = Phase::Hunt;
            return;
        }

        self.start_character(settings);
    }

    /// Stores a character in the buffer and updates the parity and overrun error flags.
    fn store(&mut self, character: u8, stop_length: u8, settings: &Settings) {
        let parity_bit = self.converter >> (15 - stop_length) & 1 != 0;
        if settings.mode.parity().is_some_and(|parity| parity_bit != parity.bit(character)) {
            self.errors |= status::PARITY_ERROR;
        }

        if self.is_full {
            self.errors |= status::OVERRUN_ERROR;
        }

        self.buffer = character;
        self.is_full = self.is_enabled || settings.variant == Variant::I8251;
    }
}
