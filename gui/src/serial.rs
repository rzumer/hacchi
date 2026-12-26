//! The connections of the serial ports of the machine to other programs, over TCP.
//!
//! A connection carries the bytes that a link exchanges with the machine as they are, so that it suits two copies of
//! the emulator, or a server that does not negotiate options. Telnet servers usually start with such negotiations,
//! which the machine then receives as characters, since the Telnet protocol is not implemented.

use hacchi::pc8001::SerialRate;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::io::{ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc::{self, Receiver, TryRecvError};

/// The serial ports that a connection can be made through.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SerialPort {
    /// The serial connector of the machine.
    Machine,
    /// A channel of a PC-8011, from 0.
    Pc8011(usize),
}

impl SerialPort {
    pub const ALL: [Self; 3] = [Self::Machine, Self::Pc8011(0), Self::Pc8011(1)];

    /// Returns the position of the port in [`Self::ALL`].
    pub fn index(self) -> usize {
        match self {
            Self::Machine => 0,
            Self::Pc8011(channel) => 1 + channel,
        }
    }

    /// Returns the rates that the port can be set to on the PC-8001mkII and the PC-8001mkIISR, or on the PC-8001.
    pub fn rates(self, is_mk2: bool) -> &'static [SerialRate] {
        if is_mk2 && self == Self::Machine {
            SerialRate::PC8001_MK2
        } else {
            SerialRate::PC8001
        }
    }
}

impl fmt::Display for SerialPort {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Machine => write!(f, "Serial port"),
            // The manual of the PC-8011 numbers its channels from 1.
            Self::Pc8011(channel) => write!(f, "PC-8011 channel {}", channel + 1),
        }
    }
}

/// The rates of the serial ports, with their names.
pub const RATES: [(SerialRate, &str); 8] = [
    (SerialRate::Baud75, "75 baud"),
    (SerialRate::Baud150, "150 baud"),
    (SerialRate::Baud300, "300 baud"),
    (SerialRate::Baud600, "600 baud"),
    (SerialRate::Baud1200, "1200 baud"),
    (SerialRate::Baud2400, "2400 baud"),
    (SerialRate::Baud4800, "4800 baud"),
    (SerialRate::Baud9600, "9600 baud"),
];

/// Whether a port connects to another program, or waits for one to connect to it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub enum Mode {
    #[default]
    Connect,
    Listen,
}

/// The settings of a connection.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct Settings {
    pub mode: Mode,
    /// The address to connect to or to listen on, as a host and a port. A port alone stands for the host itself,
    /// so that other computers cannot connect unless the user asks for it.
    pub address: String,
}

impl Settings {
    /// Returns the address, with the host itself if it only has a port.
    fn socket_address(&self) -> String {
        let address = self.address.trim();
        match address.parse::<u16>() {
            Ok(port) => format!("127.0.0.1:{port}"),
            Err(_) => address.to_string(),
        }
    }
}

/// The state of a connection.
enum State {
    Closed,
    /// The connection is being made in a separate thread, since finding the host and reaching it can take a while.
    Connecting(Receiver<std::io::Result<TcpStream>>),
    Listening(TcpListener),
    Connected {
        stream: TcpStream,
        /// The address of the other program.
        peer: String,
        /// The bytes that the machine has sent, which the connection could not take yet.
        unsent: Vec<u8>,
        /// The socket that the connection came from, which waits for another one once it is over.
        listener: Option<TcpListener>,
    },
}

/// A connection of a serial port, which is only made when the user asks for it.
pub struct Connection {
    pub settings: Settings,
    state: State,
}

impl Connection {
    pub fn new(settings: Settings) -> Self {
        Self { settings, state: State::Closed }
    }

    /// Connects to the address of the settings, or listens on it.
    pub fn open(&mut self) -> Result<(), String> {
        self.close();
        let address = self.settings.socket_address();
        match self.settings.mode {
            Mode::Connect => {
                let (sender, receiver) = mpsc::channel();
                std::thread::spawn(move || {
                    // The connection is closed if it is no longer wanted when it is made.
                    let _ = sender.send(TcpStream::connect(address));
                });
                self.state = State::Connecting(receiver);
            }
            Mode::Listen => {
                let listener = TcpListener::bind(&address)
                    .and_then(|listener| listener.set_nonblocking(true).map(|()| listener))
                    .map_err(|error| format!("Cannot listen on {address}: {error}."))?;
                self.state = State::Listening(listener);
            }
        }
        Ok(())
    }

    /// Closes the connection, or stops making it.
    pub fn close(&mut self) {
        self.state = State::Closed;
    }

    /// Returns whether the connection is made, or being made.
    pub fn is_open(&self) -> bool {
        !matches!(self.state, State::Closed)
    }

    /// Returns whether another program is connected.
    pub fn is_connected(&self) -> bool {
        matches!(self.state, State::Connected { .. })
    }

    /// Describes the state of the connection.
    pub fn status(&self) -> String {
        match &self.state {
            State::Closed => "Not connected".to_string(),
            State::Connecting(_) => format!("Connecting to {}…", self.settings.socket_address()),
            State::Listening(_) => format!("Listening on {}", self.settings.socket_address()),
            State::Connected { peer, .. } => format!("Connected to {peer}"),
        }
    }

    /// Sends the bytes of the machine to the other program, and returns those that this program has sent, up to the
    /// given number. The connection is made when it is ready, and a listening one waits for another program once the
    /// current one has gone. Returns a message for the user if the connection fails or breaks.
    pub fn update(&mut self, sent: &[u8], max_received: usize) -> Result<Vec<u8>, String> {
        self.accept()?;
        let State::Connected { stream, peer, unsent, .. } = &mut self.state else {
            return Ok(Vec::new());
        };

        unsent.extend(sent);
        let mut received = vec![0; max_received];
        let result = write_some(stream, unsent).and_then(|()| read_some(stream, &mut received));
        match result {
            Ok(Some(length)) => {
                received.truncate(length);
                Ok(received)
            }
            // The other program has closed the connection.
            Ok(None) => {
                self.end();
                Ok(Vec::new())
            }
            Err(error) => {
                let message = format!("The connection to {peer} was lost: {error}.");
                self.end();
                Err(message)
            }
        }
    }

    /// Takes the connection that is ready, if any.
    fn accept(&mut self) -> Result<(), String> {
        // The connection is closed if there is an error.
        let (stream, listener) = match std::mem::replace(&mut self.state, State::Closed) {
            State::Connecting(receiver) => match receiver.try_recv() {
                Ok(Ok(stream)) => (stream, None),
                Ok(Err(error)) => {
                    let address = self.settings.socket_address();
                    return Err(format!("Cannot connect to {address}: {error}."));
                }
                Err(TryRecvError::Empty) => {
                    self.state = State::Connecting(receiver);
                    return Ok(());
                }
                Err(TryRecvError::Disconnected) => return Ok(()),
            },
            State::Listening(listener) => match listener.accept() {
                Ok((stream, _)) => (stream, Some(listener)),
                Err(error) if error.kind() == ErrorKind::WouldBlock => {
                    self.state = State::Listening(listener);
                    return Ok(());
                }
                Err(error) => {
                    let address = self.settings.socket_address();
                    return Err(format!("Cannot listen on {address}: {error}."));
                }
            },
            state => {
                self.state = state;
                return Ok(());
            }
        };
        let peer = stream.peer_addr().map_or_else(|_| "?".to_string(), |peer| peer.to_string());
        // The serial ports send characters one by one, so Nagle's algorithm is disabled, as it would hold them back to
        // fill packets.
        stream
            .set_nonblocking(true)
            .and_then(|()| stream.set_nodelay(true))
            .map_err(|error| format!("The connection to {peer} cannot be used: {error}."))?;
        self.state = State::Connected { stream, peer, unsent: Vec::new(), listener };
        Ok(())
    }

    /// Ends the current connection, and waits for another one if it came from listening.
    fn end(&mut self) {
        self.state = match std::mem::replace(&mut self.state, State::Closed) {
            State::Connected { listener: Some(listener), .. } => State::Listening(listener),
            _ => State::Closed,
        };
    }
}

/// Writes as many of the given bytes as the connection takes without waiting, and removes them.
fn write_some(stream: &mut TcpStream, bytes: &mut Vec<u8>) -> std::io::Result<()> {
    while !bytes.is_empty() {
        match stream.write(bytes) {
            Ok(length) => drop(bytes.drain(..length)),
            Err(error) if error.kind() == ErrorKind::WouldBlock => break,
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

/// Reads the bytes that have arrived, up to the size of the buffer. Returns their number, or `None` once the other
/// program has closed the connection.
fn read_some(stream: &mut TcpStream, buffer: &mut [u8]) -> std::io::Result<Option<usize>> {
    if buffer.is_empty() {
        return Ok(Some(0));
    }
    loop {
        match stream.read(buffer) {
            Ok(0) => return Ok(None),
            Ok(length) => return Ok(Some(length)),
            Err(error) if error.kind() == ErrorKind::WouldBlock => return Ok(Some(0)),
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    impl Connection {
        /// Returns the port that the connection listens on, which the host chooses if that of the settings is 0.
        pub fn listening_port(&self) -> Option<u16> {
            match &self.state {
                State::Listening(listener) => Some(listener.local_addr().unwrap().port()),
                _ => None,
            }
        }
    }

    /// Updates a connection until the given condition holds, and returns what it has received.
    fn update_until(
        connection: &mut Connection,
        sent: &[u8],
        mut condition: impl FnMut(&Connection, &[u8]) -> bool,
    ) -> Vec<u8> {
        let start = Instant::now();
        let mut received = connection.update(sent, 16).unwrap();
        while !condition(connection, &received) {
            assert!(start.elapsed() < Duration::from_secs(5), "{}", connection.status());
            std::thread::sleep(Duration::from_millis(1));
            received.extend(connection.update(&[], 16).unwrap());
        }
        received
    }

    /// A connection to another program exchanges bytes with it, and ends when that program closes it.
    #[test]
    fn connect() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let settings = Settings { mode: Mode::Connect, address: port.to_string() };
        let mut connection = Connection::new(settings);
        assert_eq!("Not connected", connection.status());
        connection.open().unwrap();
        assert!(connection.is_open());

        let (mut other, _) = listener.accept().unwrap();
        update_until(&mut connection, &[], |connection, _| connection.is_connected());
        assert!(connection.status().starts_with("Connected to 127.0.0.1:"));

        other.write_all(b"login: ").unwrap();
        let received = update_until(&mut connection, b"guest\r", |_, received| received.len() == 7);
        assert_eq!(b"login: ", &received[..]);
        let mut sent = [0; 6];
        other.read_exact(&mut sent).unwrap();
        assert_eq!(b"guest\r", &sent);

        // No more bytes than asked for are taken at once.
        other.write_all(&[0x55; 40]).unwrap();
        let received = update_until(&mut connection, &[], |_, received| received.len() == 40);
        assert_eq!(vec![0x55; 40], received);

        drop(other);
        update_until(&mut connection, &[], |connection, _| !connection.is_open());
        assert_eq!("Not connected", connection.status());
    }

    /// A listening port takes a connection from another program, and waits for another one when it is over.
    #[test]
    fn listen() {
        let settings = Settings { mode: Mode::Listen, address: "127.0.0.1:0".to_string() };
        let mut connection = Connection::new(settings);
        connection.open().unwrap();
        assert_eq!("Listening on 127.0.0.1:0", connection.status());
        let port = connection.listening_port().unwrap();

        for _ in 0..2 {
            let mut other = TcpStream::connect(("127.0.0.1", port)).unwrap();
            update_until(&mut connection, &[], |connection, _| connection.is_connected());
            let received = update_until(&mut connection, b"ok", |_, _| true);
            assert!(received.is_empty());
            let mut sent = [0; 2];
            other.read_exact(&mut sent).unwrap();
            assert_eq!(b"ok", &sent);
            drop(other);
            update_until(&mut connection, &[], |connection, _| !connection.is_connected());
            assert!(connection.is_open());
        }

        // Another program cannot listen on the same port.
        let settings = Settings { mode: Mode::Listen, address: port.to_string() };
        let mut other = Connection::new(settings);
        assert!(other.open().unwrap_err().starts_with("Cannot listen on"));
        connection.close();
        assert!(!connection.is_open());
    }

    /// A connection that cannot be made is reported.
    #[test]
    fn unreachable() {
        // The port of a socket that is connected to another one takes no connections. No other test can listen on it
        // either, whereas a port that is free could be given to one of them.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let stream = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let port = stream.local_addr().unwrap().port();
        let mut connection =
            Connection::new(Settings { mode: Mode::Connect, address: port.to_string() });
        connection.open().unwrap();
        let start = Instant::now();
        let error = loop {
            match connection.update(&[], 16) {
                Ok(_) => assert!(start.elapsed() < Duration::from_secs(10)),
                Err(error) => break error,
            }
        };
        assert!(error.starts_with(&format!("Cannot connect to 127.0.0.1:{port}: ")), "{error}");
        assert!(!connection.is_open());
    }
}
