//! A bridge between the terminal mode of N-BASIC, on a PC-8001 whose serial port is connected over TCP, and a Telnet
//! server.

mod characters;
mod telnet;
mod terminal;

use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, Shutdown, TcpListener, TcpStream};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use telnet::Telnet;
use terminal::{convert_key, Display};

/// The port that the bridge listens on by default.
const DEFAULT_PORT: u16 = 8001;
/// The port of Telnet servers.
const TELNET_PORT: u16 = 23;

fn main() -> ExitCode {
    let mut arguments = std::env::args().skip(1);
    let server = arguments.next();
    let port = arguments.next().map_or(Some(DEFAULT_PORT), |port| port.parse().ok());
    let (Some(server), Some(port), None) = (server, port, arguments.next()) else {
        eprintln!("Usage: telnet-bridge <server>[:port] [port]");
        return ExitCode::FAILURE;
    };
    // An IPv6 address has colons as well, and is in brackets if a port follows it.
    let has_port =
        server.rsplit_once(':').is_some_and(|(host, _)| !host.contains(':') || host.ends_with(']'));
    let address = if has_port { server } else { format!("{server}:{TELNET_PORT}") };
    match listen(&address, port) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Cannot listen on port {port}: {error}.");
            ExitCode::FAILURE
        }
    }
}

/// Connects each program that connects to the port to the server, one after another. Only programs on the same computer
/// can connect.
fn listen(address: &str, port: u16) -> io::Result<()> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))?;
    println!("Connect the serial port to port {port} to reach {address}.");
    loop {
        let (stream, _) = listener.accept()?;
        println!("Connected.");
        match connect(address, &stream) {
            Ok(()) => println!("Disconnected."),
            Err(error) => println!("Disconnected: {error}."),
        }
    }
}

/// Connects the PC-8001 to a Telnet server, until one of them closes the connection.
fn connect(address: &str, mut pc8001: &TcpStream) -> io::Result<()> {
    let server = match TcpStream::connect(address) {
        Ok(server) => server,
        Err(error) => {
            write!(pc8001, "Cannot connect to {address}.\r\n")?;
            return Err(error);
        }
    };
    // Characters are sent one by one, instead of waiting for others to fill a packet.
    server.set_nodelay(true)?;
    pc8001.set_nodelay(true)?;
    let is_interrupted = AtomicBool::new(false);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let _ = send_keys(pc8001, &server, &is_interrupted);
            let _ = server.shutdown(Shutdown::Both);
        });
        let _ = display_output(&server, pc8001, &is_interrupted);
        // The PC-8001 still receives what was sent before, then closes the connection.
        pc8001.shutdown(Shutdown::Write)
    })
}

/// Sends what is typed on the PC-8001 to the server, until the connection is closed. CTRL+C and INS DEL, which send
/// the characters that interrupt a program on Unix, set `is_interrupted`.
fn send_keys(
    mut pc8001: &TcpStream,
    mut server: &TcpStream,
    is_interrupted: &AtomicBool,
) -> io::Result<()> {
    let mut buffer = [0; 1024];
    loop {
        let length = pc8001.read(&mut buffer)?;
        if length == 0 {
            return Ok(());
        }
        let text: String = buffer[..length].iter().map(|&code| convert_key(code)).collect();
        server.write_all(&telnet::encode(&text))?;
        if text.contains(['\x03', '\x7F']) {
            is_interrupted.store(true, Ordering::Relaxed);
        }
    }
}

/// Displays what the server sends on the PC-8001, until the connection is closed.
///
/// The connection can hold hundreds of kilobytes of output, which take hours to display. When a program is interrupted
/// while its output is displayed, the rest is skipped, or the interrupt would seem to have no effect.
fn display_output(
    mut server: &TcpStream,
    mut pc8001: &TcpStream,
    is_interrupted: &AtomicBool,
) -> io::Result<()> {
    let mut telnet = Telnet::default();
    let mut display = Display::default();
    let mut buffer = [0; 1024];
    loop {
        let length = server.read(&mut buffer)?;
        if length == 0 {
            return Ok(());
        }
        let (output, answer) = telnet.receive(&buffer[..length]);
        server.write_all(&answer)?;
        is_interrupted.store(false, Ordering::Relaxed);
        let mut codes = VecDeque::from(display.convert(&output));
        while !is_interrupted.load(Ordering::Relaxed) {
            let Some(code) = codes.pop_front() else { break };
            pc8001.write_all(&[code])?;
            // The duration of a character of 11 bits at 600 baud. Output that is sent faster than the PC-8001 receives
            // it could not be skipped anymore.
            std::thread::sleep(Duration::from_secs(11) / 600);
        }
        if !is_interrupted.load(Ordering::Relaxed) {
            continue;
        }

        // Skips the output until the server pauses, except the last line, which is usually a prompt.
        server.set_read_timeout(Some(Duration::from_millis(300)))?;
        let mut is_skipped = false;
        loop {
            if let Some(end) = codes.iter().rposition(|&code| code == b'\n') {
                codes.drain(..=end);
                is_skipped = true;
            }
            let Ok(length @ 1..) = server.read(&mut buffer) else { break };
            let (output, answer) = telnet.receive(&buffer[..length]);
            server.write_all(&answer)?;
            codes.extend(display.convert(&output));
        }
        server.set_read_timeout(None)?;
        // If no line was skipped, the last one goes on where it was, as when INS DEL corrects what is typed.
        if is_skipped {
            pc8001.write_all(b"\r\n")?;
        }
        pc8001.write_all(codes.make_contiguous())?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Returns both ends of a connection.
    fn connection() -> (TcpStream, TcpStream) {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let stream = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        (stream, listener.accept().unwrap().0)
    }

    /// What the server sends is displayed without the commands of Telnet, which are answered, and what is typed is sent
    /// to it. The PC-8001 is disconnected when the server closes the connection.
    #[test]
    fn telnet_server() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let (mut pc8001, stream) = connection();
        std::thread::scope(|scope| {
            let service = scope.spawn(|| connect(&address, &stream));
            let (mut server, _) = listener.accept().unwrap();
            // The server offers to echo what is typed.
            server.write_all(b"\xFF\xFB\x01login: ").unwrap();
            let mut displayed = [0; 7];
            pc8001.read_exact(&mut displayed).unwrap();
            assert_eq!(b"login: ", &displayed);

            pc8001.write_all(b"root\r").unwrap();
            let mut received = [0; 9];
            server.read_exact(&mut received).unwrap();
            assert_eq!(b"\xFF\xFD\x01root\r\0", &received);

            server.write_all(b"\tbye").unwrap();
            drop(server);
            let mut displayed = String::new();
            pc8001.read_to_string(&mut displayed).unwrap();
            assert_eq!(" bye", displayed);
            drop(pc8001);
            service.join().unwrap().unwrap();
        });
    }

    /// An interrupt skips the output that was not displayed yet, up to the prompt of the server.
    #[test]
    fn interrupt() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let (mut pc8001, stream) = connection();
        std::thread::scope(|scope| {
            scope.spawn(|| connect(&address, &stream));
            let (mut server, _) = listener.accept().unwrap();
            scope.spawn(move || {
                server.write_all(&b"output\r\n".repeat(10_000)).unwrap();
                server.read_exact(&mut [0]).unwrap();
                server.write_all(b"\r\n$ ").unwrap();
            });
            pc8001.read_exact(&mut [0; 8]).unwrap();
            pc8001.write_all(b"\x03").unwrap();
            let mut displayed = String::new();
            pc8001.read_to_string(&mut displayed).unwrap();
            assert!(displayed.ends_with("\r\n$ "));
            assert!(displayed.len() < 100);
            drop(pc8001);
        });
    }

    /// A line that is corrected while a part of it is still being displayed is not cut in two.
    #[test]
    fn correction() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let (mut pc8001, stream) = connection();
        std::thread::scope(|scope| {
            scope.spawn(|| connect(&address, &stream));
            let (mut server, _) = listener.accept().unwrap();
            server.write_all(b"login: rook").unwrap();
            pc8001.read_exact(&mut [0; 4]).unwrap();
            // INS DEL
            pc8001.write_all(b"\x08").unwrap();
            server.read_exact(&mut [0]).unwrap();
            server.write_all(b"\x08 \x08").unwrap();
            drop(server);
            let mut displayed = String::new();
            pc8001.read_to_string(&mut displayed).unwrap();
            assert_eq!("n: rook\x1D \x1D", displayed);
            drop(pc8001);
        });
    }

    #[test]
    fn unreachable_server() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let address = listener.local_addr().unwrap().to_string();
        drop(listener);
        let (mut pc8001, stream) = connection();
        assert!(connect(&address, &stream).is_err());
        drop(stream);
        let mut displayed = String::new();
        pc8001.read_to_string(&mut displayed).unwrap();
        assert_eq!(format!("Cannot connect to {address}.\r\n"), displayed);
    }
}
