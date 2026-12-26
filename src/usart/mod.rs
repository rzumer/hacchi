//! An emulator of the Intel 8251 universal synchronous/asynchronous receiver/transmitter (USART),
//! its enhanced version the 8251A, and their NEC equivalents µPD8251 and µPD8251A.
//!
//! The two versions differ in ways that software can observe, as listed under [`Variant`]. The "C"
//! in the names of parts such as the µPD8251C of the PC-8001 stands for a plastic package (NEC 1979),
//! so that they are equivalent to the 8251, whereas the µPD8251AC is equivalent to the 8251A.
//!
//! Comments refer to the following documents by the name of their author, with the year if needed:
//! - Lionel Smith, "Using the 8251 Universal Synchronous/Asynchronous Receiver/Transmitter", Intel
//!   application note reprinted in the 1979 Peripheral Design Handbook, pp. 2-84 to 2-113.
//!   It describes the 8251 in detail. Its appendix A, "8251 design hints", lists its pitfalls.
//! - NEC, "µPD8251", 1977 Microcomputer Catalog, pp. 215 to 230.
//! - NEC, "µPD8251, µPD8251A", 1979 Microcomputer Catalog, pp. 331 to 348.
//! - NEC, "µPD8251A, µPD8251AF", 1984 Microcomputer Catalog, p. 6-187 and following.
//!   It lists defects of the µPD8251A along with the corrected behavior of the µPD8251AF.
//! - Intel, "8251A", 1979 Peripheral Design Handbook, pp. 1-25 to 1-40.
//! - Intel, "8251A", November 1986, order number 205222-002.
//! - Adam Osborne, "An Introduction to Microcomputers", volume II, 1977, pp. 4-65 to 4-84, on the 8251.
//! - AMD, "Am8251, Am9551", 1980 MOS/LSI Data Book, pp. 7-36 to 7-42, Oki, "MSM82C51A-2", January
//!   1998, Mitsubishi, "M5L8251AP", 1980 LSI Data Book, pp. 9-39 to 9-46, and NEC, "µPD71051",
//!   pp. 5C-1 to 5C-19. These are compatible chips, which are only referred to where Intel and NEC
//!   are silent on the original ones.
//!
//! The transmitter and the receiver each have their own clock, whose edges the system signals by
//! calling one of the methods of [`I8251`] after which the outputs reflect the effects of the edge:
//!
//! | Edge        | Method                      | Effect                                             |
//! |-------------|-----------------------------|----------------------------------------------------|
//! | TxC falling | [`I8251::txc_falling_edge`] | Shifts data out to TxD                             |
//! | TxC rising  | [`I8251::txc_rising_edge`]  | Marks the center of a bit with a clock factor of 1 |
//! | RxC rising  | [`I8251::rxc_rising_edge`]  | Samples RxD                                        |
//! | RxC falling | [`I8251::rxc_falling_edge`] | Samples SYNDET when it is an input                 |
//!
//! The following aspects are left out:
//! - The CLK input, which only serves internal timing. No input or output is referenced to it, but
//!   it delays the outputs by up to 25 periods (NEC 1979, p. 334) and the status by up to 16
//!   periods on the µPD8251 and 28 periods on the µPD8251A (p. 345), and bounds the minimum time
//!   between writes. The delays are only documented as maximums by every manufacturer, without
//!   their actual values or what they depend on, and are nil here.
//! - The defects that NEC (1984) lists for the µPD8251A, which is taken to work as Intel documents it.
//! - The disturbances that commands can cause while the 8251 sends SYNC characters (Smith, hint 1),
//!   and the glitches of its TxEMPTY output (Smith, hint 4), since they are not specified further.

mod receiver;
mod registers;
mod transmitter;

use receiver::Receiver;
use registers::*;
use transmitter::Transmitter;

/// The version of the chip.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub enum Variant {
    /// The original version, such as the NEC µPD8251C used in the PC-8001. Contrary to the 8251A:
    /// - Commands share a register with the data to transmit, and overwrite a character that waits
    ///   in it.
    /// - Disabling the transmitter clamps the data output at once, even during a character.
    /// - TxEMPTY only pulses before the SYNC characters that are inserted for lack of data.
    /// - The receiver always runs. Enabling it merely unmasks RxRDY, possibly for an old character.
    /// - Breaks are not detected, and come out as characters with framing errors.
    /// - A line that is spacing after a reset is received as a break.
    /// - Hunting for SYNC characters does not clear the bits that were received previously.
    /// - The detection of SYNC characters remains active with external synchronization, whose
    ///   status is the level of the SYNDET pin instead of a flip-flop.
    I8251,
    /// The enhanced version, such as the NEC µPD8251AC.
    I8251A,
}

/// The parity bit of a character, which makes its number of ones odd or even.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub enum Parity {
    Odd,
    Even,
}

impl Parity {
    /// Returns the parity bit that goes with a character.
    pub fn bit(self, character: u8) -> bool {
        (character.count_ones() % 2 != 0) == (self == Parity::Even)
    }
}

/// The format of characters in asynchronous mode, which the mode instruction sets.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct CharacterFormat {
    /// The number of clock periods in a bit: 1, 16 or 64.
    pub clock_factor: u8,
    /// The number of data bits, from 5 to 8.
    pub data_bits: u8,
    pub parity: Option<Parity>,
    /// The number of clock periods that the stop bits last, from the beginning of the first one.
    pub stop_clocks: u8,
}

impl CharacterFormat {
    /// Returns the number of bits in a character, including its start bit, its parity bit, if any,
    /// and one stop bit.
    pub fn frame_length(&self) -> u8 {
        1 + self.data_bits + u8::from(self.parity.is_some()) + 1
    }
}

/// What the next write to the control register stands for.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
enum ControlWord {
    Mode,
    FirstSync,
    SecondSync,
    Command,
}

/// An Intel 8251 or 8251A USART.
///
/// The RxD and TxD signals are `true` when they are at the high level, which represents a one and is
/// also called a mark, as opposed to a space. Other signals are `true` when they are active.
#[derive(Clone, Debug)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct I8251 {
    settings: Settings,
    next_control_word: ControlWord,
    command: u8,
    transmitter: Transmitter,
    receiver: Receiver,
    clear_to_send: bool,
    data_set_ready: bool,
}

impl I8251 {
    /// Returns a chip in the state that follows a reset.
    ///
    /// Real ones power on in an unknown state, which is the purpose of initialization sequences
    /// such as writing three zeros then 40h to the control register (Intel 1986; NEC). The status
    /// of a PC-8801FH reads 00 from power-on until the first command
    /// (<https://github.com/MiSTer-devel/PC88_MiSTer/pull/235>). This is left out, since this
    /// machine may not have either version of the chip.
    pub fn new(variant: Variant) -> Self {
        Self {
            settings: Settings { variant, mode: Mode::RESET, sync_characters: [0; 2] },
            next_control_word: ControlWord::Mode,
            command: 0,
            transmitter: Transmitter::default(),
            receiver: Receiver::new(variant),
            clear_to_send: false,
            data_set_ready: false,
        }
    }

    /// Activates the RESET input, or performs the equivalent internal reset.
    ///
    /// The chip remains idle until it is programmed with a mode instruction and, in synchronous
    /// mode, SYNC characters. The internal reset is assumed to deactivate DTR and RTS as well, like
    /// that of the µPD71051 (p. 5C-19).
    pub fn reset(&mut self) {
        *self = Self {
            clear_to_send: self.clear_to_send,
            data_set_ready: self.data_set_ready,
            ..Self::new(self.settings.variant)
        };
    }

    /// Reads a register, as selected by the C/D input (A0): received data (0) or status (1).
    ///
    /// This must be called once per read, since reading data deactivates RxRDY, and reading the
    /// status clears the sync detect flip-flop.
    pub fn read(&mut self, address: u8) -> u8 {
        if address & 1 == 0 {
            self.receiver.read()
        } else {
            let status = self.status();
            self.receiver.acknowledge_sync();
            status
        }
    }

    /// Writes to a register, as selected by the C/D input (A0): data to transmit (0) or control (1).
    pub fn write(&mut self, address: u8, value: u8) {
        if address & 1 == 0 {
            self.transmitter.write(value);
        } else {
            self.write_control(value);
        }

        self.update_transmitter();
    }

    /// Sets the clear to send (CTS) input, which the transmitter requires.
    pub fn set_cts(&mut self, is_active: bool) {
        self.clear_to_send = is_active;
        self.update_transmitter();
    }

    /// Sets the data set ready (DSR) input, which only appears in the status register.
    pub fn set_dsr(&mut self, is_active: bool) {
        self.data_set_ready = is_active;
    }

    /// Advances the transmitter clock (TxC) to its rising edge.
    pub fn txc_rising_edge(&mut self) {
        if self.is_programmed() {
            self.transmitter.rising_edge(&self.settings);
        }
    }

    /// Advances the transmitter clock (TxC) to its falling edge, which shifts data out.
    pub fn txc_falling_edge(&mut self) {
        if self.is_programmed() {
            self.transmitter.falling_edge(&self.settings);
        }
    }

    /// Advances the receiver clock (RxC) to its rising edge, given the level of the RxD input before
    /// that edge.
    pub fn rxc_rising_edge(&mut self, rxd: bool) {
        if self.is_programmed() {
            self.receiver.rising_edge(rxd, &self.settings);
        }
    }

    /// Advances the receiver clock (RxC) to its falling edge, given the state of the SYNDET pin
    /// before that edge. It is ignored unless the pin is programmed as an input.
    pub fn rxc_falling_edge(&mut self, syndet: bool) {
        if self.is_programmed() {
            self.receiver.falling_edge(syndet, &self.settings);
        }
    }

    /// Returns the level of the transmitted data (TxD) output.
    pub fn txd(&self) -> bool {
        // Sending a break takes effect immediately, whether or not the transmitter is enabled.
        !self.has_command(command::SEND_BREAK) && self.transmitter.level(&self.settings)
    }

    /// Returns the state of the data terminal ready (DTR) output.
    pub fn dtr(&self) -> bool {
        self.has_command(command::DATA_TERMINAL_READY)
    }

    /// Returns the state of the request to send (RTS) output.
    pub fn rts(&self) -> bool {
        self.has_command(command::REQUEST_TO_SEND)
    }

    /// Returns the state of the transmitter ready (TxRDY) output. Unlike the bit of the same name in
    /// the status register, it is only active when the transmitter is enabled and cleared to send.
    pub fn txrdy(&self) -> bool {
        self.transmitter.is_ready() && self.is_transmitter_enabled()
    }

    /// Returns the state of the transmitter empty (TxEMPTY) output.
    pub fn txempty(&self) -> bool {
        self.transmitter.is_empty()
    }

    /// Returns the state of the receiver ready (RxRDY) output.
    pub fn rxrdy(&self) -> bool {
        self.receiver.is_ready()
    }

    /// Returns the state of the sync detect or, on the 8251A, break detect (SYNDET/BRKDET) output.
    /// It is inactive when the pin is programmed as an input.
    pub fn syndet(&self) -> bool {
        !self.settings.mode.is_externally_synchronized()
            && self.receiver.has_detected(&self.settings)
    }

    /// Returns the format of characters, if the chip is programmed for the asynchronous mode.
    pub fn character_format(&self) -> Option<CharacterFormat> {
        let mode = self.settings.mode;
        if !self.is_programmed() || mode.is_synchronous() {
            return None;
        }
        Some(CharacterFormat {
            clock_factor: mode.clock_factor(),
            data_bits: mode.character_length(),
            parity: mode.parity(),
            stop_clocks: mode.clock_factor() + mode.extra_stop_clocks(),
        })
    }

    /// Returns the contents of the status register.
    fn status(&self) -> u8 {
        let flags = [
            (status::TRANSMITTER_READY, self.transmitter.is_ready()),
            (status::RECEIVER_READY, self.rxrdy()),
            (status::TRANSMITTER_EMPTY, self.txempty()),
            (status::SYNC_OR_BREAK_DETECT, self.receiver.has_detected(&self.settings)),
            (status::DATA_SET_READY, self.data_set_ready),
        ];

        flags
            .iter()
            .filter(|(_, is_set)| *is_set)
            .fold(self.receiver.errors(), |status, (flag, _)| status | flag)
    }

    /// Writes a control word, which is interpreted based on the preceding ones.
    fn write_control(&mut self, value: u8) {
        // Anything that the CPU writes goes through a single register on the 8251 (Smith, hint 1).
        if self.settings.variant == Variant::I8251 {
            self.transmitter.overwrite(value);
        }

        self.next_control_word = match self.next_control_word {
            ControlWord::Mode => {
                self.settings.mode = Mode(value);
                if self.settings.mode.is_synchronous() {
                    ControlWord::FirstSync
                } else {
                    ControlWord::Command
                }
            }
            ControlWord::FirstSync => {
                self.settings.sync_characters[0] = value;
                if self.settings.mode.has_double_sync() {
                    ControlWord::SecondSync
                } else {
                    ControlWord::Command
                }
            }
            ControlWord::SecondSync => {
                self.settings.sync_characters[1] = value;
                ControlWord::Command
            }
            ControlWord::Command => return self.execute_command(value),
        };

        // The receiver hunts for SYNC characters from this point on in synchronous mode (Smith). Intel
        // advises to include the enter hunt bit in the first command of the 8251A anyway.
        if self.is_programmed() && self.settings.mode.is_synchronous() {
            self.receiver.hunt(self.settings.variant);
        }
    }

    /// Executes a command instruction.
    fn execute_command(&mut self, value: u8) {
        if value & command::INTERNAL_RESET != 0 {
            return self.reset();
        }

        self.command = value;
        let is_receiver_enabled = self.has_command(command::RECEIVE_ENABLE);
        self.receiver.set_enabled(is_receiver_enabled, self.settings.variant);

        if self.has_command(command::ERROR_RESET) {
            self.receiver.reset_errors();
        }

        // This has no effect in asynchronous mode. In synchronous mode, it sets a flag that lasts
        // until the SYNC characters are detected (Osborne, p. 4-84), so further commands do not
        // interrupt the hunt if they omit it, unlike in MAME.
        if self.has_command(command::ENTER_HUNT) && self.settings.mode.is_synchronous() {
            self.receiver.hunt(self.settings.variant);
        }
    }

    /// Returns whether a command instruction bit is set.
    fn has_command(&self, flag: u8) -> bool {
        self.command & flag != 0
    }

    /// Returns whether the mode and SYNC characters were set since the last reset.
    fn is_programmed(&self) -> bool {
        self.next_control_word == ControlWord::Command
    }

    /// Returns whether the transmitter is both enabled by the CPU and cleared to send.
    fn is_transmitter_enabled(&self) -> bool {
        self.has_command(command::TRANSMIT_ENABLE) && self.clear_to_send
    }

    /// Updates the transmitter following a write, or a change to the CTS input.
    fn update_transmitter(&mut self) {
        self.transmitter.set_enabled(self.is_transmitter_enabled(), self.settings.variant);
    }
}
