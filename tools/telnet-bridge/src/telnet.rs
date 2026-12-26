//! The client side of the Telnet protocol (RFC 854).
//!
//! The options that a server proposes are refused, except these: it echoes what is typed (RFC 857), does not mark the
//! end of its output (RFC 858), and asks for the type of the terminal (RFC 1091). The client never starts a
//! negotiation, so it can also connect to a server that does not use Telnet.
//!
//! Some servers, such as those of GNU Inetutils and of Netkit, neither display anything nor read what is typed until
//! their options are answered.

use std::collections::BTreeSet;

/// The commands, which follow [`IAC`].
const SE: u8 = 240;
/// Data mark, which a server sends after it has discarded its output, as when a program is interrupted.
const DM: u8 = 242;
const SB: u8 = 250;
const WILL: u8 = 251;
const WONT: u8 = 252;
const DO: u8 = 253;
const DONT: u8 = 254;
/// Starts a command. Data with this value is sent twice.
const IAC: u8 = 255;

/// The options.
const ECHO: u8 = 1;
const SUPPRESS_GO_AHEAD: u8 = 3;
const TERMINAL_TYPE: u8 = 24;

/// The subnegotiation that asks for the type of the terminal, and the start of its answer.
const SEND_TERMINAL_TYPE: [u8; 2] = [TERMINAL_TYPE, 1];
const TERMINAL_TYPE_IS: [u8; 2] = [TERMINAL_TYPE, 0];
/// The type that Unix systems know for a terminal that has no escape sequences.
const TERMINAL_NAME: &[u8] = b"DUMB";

/// What the next byte is.
#[derive(Default)]
enum State {
    #[default]
    Data,
    Command,
    /// The option of a negotiation command.
    Option(u8),
    Subnegotiation,
    /// A command inside a subnegotiation.
    SubnegotiationCommand,
}

/// A connection to a server.
#[derive(Default)]
pub struct Telnet {
    state: State,
    /// The options in effect, each with the command that the server asked for it with, [`WILL`] or [`DO`].
    options: BTreeSet<(u8, u8)>,
    subnegotiation: Vec<u8>,
}

impl Telnet {
    /// Takes what the server sent, and returns the data in it and the answer to its commands.
    pub fn receive(&mut self, received: &[u8]) -> (Vec<u8>, Vec<u8>) {
        let (mut data, mut answer) = (Vec::new(), Vec::new());
        for &byte in received {
            self.state = match (&self.state, byte) {
                (State::Data, IAC) => State::Command,
                // The server of BSD and those that derive from it, like that of GNU Inetutils, send the IAC of a data
                // mark as urgent data, which the socket leaves out of the stream. The other byte does not occur in the
                // UTF-8 form of any assigned character.
                (State::Data, DM) => State::Data,
                (State::Data, _) | (State::Command, IAC) => {
                    data.push(byte);
                    State::Data
                }
                (State::Command, WILL | WONT | DO | DONT) => State::Option(byte),
                (State::Command, SB) => {
                    self.subnegotiation.clear();
                    State::Subnegotiation
                }
                (State::Command, _) => State::Data,
                (&State::Option(command), option) => {
                    answer.extend(self.negotiate(command, option));
                    State::Data
                }
                (State::Subnegotiation, IAC) => State::SubnegotiationCommand,
                (State::Subnegotiation, _) | (State::SubnegotiationCommand, IAC) => {
                    self.subnegotiation.push(byte);
                    State::Subnegotiation
                }
                (State::SubnegotiationCommand, _) => {
                    if self.subnegotiation == SEND_TERMINAL_TYPE {
                        answer.extend([IAC, SB]);
                        answer.extend(TERMINAL_TYPE_IS);
                        answer.extend(TERMINAL_NAME);
                        answer.extend([IAC, SE]);
                    }
                    State::Data
                }
            };
        }
        (data, answer)
    }

    /// Returns the answer to a negotiation command. A command that changes nothing has none, so that both sides do not
    /// answer each other forever.
    fn negotiate(&mut self, command: u8, option: u8) -> Vec<u8> {
        let (request, accepted, acceptance, refusal) = match command {
            WILL | WONT => (WILL, [ECHO, SUPPRESS_GO_AHEAD], DO, DONT),
            _ => (DO, [TERMINAL_TYPE, SUPPRESS_GO_AHEAD], WILL, WONT),
        };
        let is_request = command == request;
        if is_request && accepted.contains(&option) {
            let is_new = self.options.insert((request, option));
            return if is_new { vec![IAC, acceptance, option] } else { Vec::new() };
        }
        let is_removed = self.options.remove(&(request, option));
        if is_request || is_removed {
            vec![IAC, refusal, option]
        } else {
            Vec::new()
        }
    }
}

/// Returns text as it is sent to a server. A carriage return must be followed by a line feed or a null character. Text
/// in UTF-8 never contains the byte that starts a command.
pub fn encode(text: &str) -> Vec<u8> {
    text.replace('\r', "\r\0").into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a PDP-11 in SIMH sends first: it offers line mode, no go-ahead, echo and binary data, and asks for the
    /// latter.
    const SIMH: [u8; 15] =
        [IAC, WILL, 34, IAC, WILL, SUPPRESS_GO_AHEAD, IAC, WILL, ECHO, IAC, WILL, 0, IAC, DO, 0];

    #[test]
    fn options() {
        let mut telnet = Telnet::default();
        let answer =
            [IAC, DONT, 34, IAC, DO, SUPPRESS_GO_AHEAD, IAC, DO, ECHO, IAC, DONT, 0, IAC, WONT, 0];
        let received = [&SIMH[..], b"\r\nlogin: "].concat();
        assert_eq!((b"\r\nlogin: ".to_vec(), answer.to_vec()), telnet.receive(&received));

        // An option that is in effect is only answered when the server ends it.
        assert!(telnet.receive(&[IAC, WILL, ECHO]).1.is_empty());
        assert_eq!(vec![IAC, DONT, ECHO], telnet.receive(&[IAC, WONT, ECHO]).1);
        assert!(telnet.receive(&[IAC, WONT, ECHO]).1.is_empty());
        assert!(telnet.receive(&[IAC, DONT, 0]).1.is_empty());
    }

    #[test]
    fn terminal_type() {
        let mut telnet = Telnet::default();
        assert_eq!(vec![IAC, WILL, TERMINAL_TYPE], telnet.receive(&[IAC, DO, TERMINAL_TYPE]).1);
        let answer = [&[IAC, SB, TERMINAL_TYPE, 0][..], b"DUMB", &[IAC, SE]].concat();
        assert_eq!(answer, telnet.receive(&[IAC, SB, TERMINAL_TYPE, 1, IAC, SE]).1);
        // Other subnegotiations are ignored, along with doubled bytes in them.
        let received = [IAC, SB, 31, IAC, IAC, SE, IAC, SE, b'$'];
        assert_eq!((b"$".to_vec(), Vec::new()), telnet.receive(&received));
    }

    /// What the server of GNU Inetutils 2.2 sends when CTRL+C interrupts a program, with and without the urgent data.
    #[test]
    fn data_mark() {
        for received in [&b"\xF2^C\r\n$ "[..], b"\xFF\xF2^C\r\n$ "] {
            let mut telnet = Telnet::default();
            assert_eq!((b"^C\r\n$ ".to_vec(), Vec::new()), telnet.receive(received));
        }
    }

    /// Commands can be cut anywhere by the packets of the connection.
    #[test]
    fn packets() {
        let mut telnet = Telnet::default();
        // The command 249 is a go-ahead.
        let received = [b'a', IAC, IAC, IAC, 249, b'b', IAC, WILL, ECHO, b'c'];
        let (data, answer): (Vec<_>, Vec<_>) =
            received.iter().map(|&byte| telnet.receive(&[byte])).unzip();
        assert_eq!([b'a', IAC, b'b', b'c'][..], data.concat());
        assert_eq!([IAC, DO, ECHO][..], answer.concat());
        assert_eq!(b"ls\r\0"[..], encode("ls\r"));
    }
}
