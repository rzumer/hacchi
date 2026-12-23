//! 8Transfer serves the files of a folder to 8TX, a program for the PC-8001 whose serial port is connected over TCP.

use hacchi_8tx::Server;
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::ExitCode;

/// The port that the application listens on by default.
const DEFAULT_PORT: u16 = 8001;

fn main() -> ExitCode {
    let mut arguments = std::env::args_os().skip(1);
    let folder = arguments.next().map(PathBuf::from);
    let port = arguments.next().map_or(Some(DEFAULT_PORT), |port| port.to_str()?.parse().ok());
    let (Some(folder), Some(port), None) = (folder, port, arguments.next()) else {
        eprintln!("Usage: 8tx <folder> [port]");
        return ExitCode::FAILURE;
    };
    if !folder.is_dir() {
        eprintln!("{} is not a folder.", folder.display());
        return ExitCode::FAILURE;
    }
    match listen(folder, port) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Cannot listen on port {port}: {error}.");
            ExitCode::FAILURE
        }
    }
}

/// Serves the folder to one connection after another. Only programs on the same computer can connect.
fn listen(folder: PathBuf, port: u16) -> io::Result<()> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))?;
    println!("Serving {} on port {port}.", folder.display());
    loop {
        let (stream, _) = listener.accept()?;
        println!("Connected.");
        match serve(Server::new(folder.clone()), stream) {
            Ok(()) => println!("Disconnected."),
            Err(error) => println!("Disconnected: {error}."),
        }
    }
}

/// Passes what the PC-8001 sends to the server, and its answers back, until the connection is closed.
fn serve(mut server: Server, mut stream: TcpStream) -> io::Result<()> {
    let mut buffer = [0; 1024];
    loop {
        let length = stream.read(&mut buffer)?;
        if length == 0 {
            return Ok(());
        }
        for &byte in &buffer[..length] {
            stream.write_all(&server.receive(byte))?;
        }
    }
}
