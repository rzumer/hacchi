//! Tests with the firmware of the unit, which must be given in the `DISK_UNIT_ROM` environment variable.

use hacchi::cpu::register::RegisterPairType;
use hacchi::disk::{Density, Disk, Id, Sector, Track};
use hacchi::disk_unit::{Model, Pc8031};
use hacchi::ppi::Port;
use hacchi::printer::{Pc8023, Shape};

/// The host's side of the cable, which talks to the firmware of a unit with the handshake of its 8255s, as the
/// firmware of the PC-8031-2W receives bytes (06D9) and sends them (070F).
struct Host {
    unit: Pc8031,
    /// The levels that the host drives on port B, the data, and on the upper half of port C: DAV, RFD, DAC and ATN.
    data: u8,
    signals: u8,
}

impl Host {
    const DAV: u8 = 1 << 0;
    const RFD: u8 = 1 << 1;
    const DAC: u8 = 1 << 2;
    const ATN: u8 = 1 << 3;

    /// Connects the host to a PC-8031-2W, and runs the unit until it takes commands.
    fn new() -> Self {
        let path = std::env::var("DISK_UNIT_ROM").expect("DISK_UNIT_ROM must be set");
        let rom = std::fs::read(path).unwrap();
        let unit = Pc8031::new(&rom.try_into().unwrap(), Model::Pc8031_2W, false);
        let mut host = Self { unit, data: 0xFF, signals: 0 };
        host.set(0, false);
        host.wait_until_idle();
        host
    }

    /// Runs the unit until its firmware is in the loop that waits for commands, at 00CC, for at most 10 seconds.
    fn wait_until_idle(&mut self) {
        for _ in 0..80_000_000 {
            self.unit.clock_edge();
            let cpu = self.unit.cpu();
            if !cpu.is_running() && cpu.registers[RegisterPairType::PC] == 0x00CC {
                return;
            }
        }
        panic!("the unit did not become idle");
    }

    /// Sets one of the host's signals, and lets the unit see it.
    fn set(&mut self, signal: u8, is_high: bool) {
        self.signals = if is_high { self.signals | signal } else { self.signals & !signal };
        self.unit.set_cable_inputs(Port::A, self.data);
        self.unit.set_cable_inputs(Port::C, self.signals | 0xF0);
    }

    /// Runs the unit until one of its signals has the given level, for at most 10 seconds.
    fn wait(&mut self, signal: u8, is_high: bool) {
        for _ in 0..80_000_000 {
            if (self.unit.cable_outputs(Port::C) >> 4 & signal != 0) == is_high {
                return;
            }
            self.unit.clock_edge();
        }
        panic!("the unit did not answer");
    }

    /// Sends a byte, after a command if `is_command`, with ATN.
    fn send(&mut self, byte: u8, is_command: bool) {
        if is_command {
            self.set(Self::ATN, true);
            self.wait(Self::RFD, true);
            self.set(Self::ATN, false);
        }
        self.data = byte;
        self.set(Self::DAV, true);
        self.wait(Self::DAC, true);
        self.set(Self::DAV, false);
        self.wait(Self::DAC, false);
    }

    /// Receives a byte.
    fn receive(&mut self) -> u8 {
        self.set(Self::RFD, true);
        self.wait(Self::DAV, true);
        self.set(Self::RFD, false);
        let byte = self.unit.cable_outputs(Port::B);
        self.set(Self::DAC, true);
        self.wait(Self::DAV, false);
        self.set(Self::DAC, false);
        byte
    }
}

/// NEC gave no software for the printer port of the PC-8031, and its firmware never strobes it, but a host can load a
/// program into the RAM of the unit and run it with commands of the firmware: 0C writes memory from an address and a
/// length (053B), and 0D jumps to an address (056C), each given with its higher byte first. The program prints a line
/// through the port, then sends 5A to the host and goes back to the loop of the firmware that waits for commands.
#[test]
#[ignore]
fn printer_from_the_host() {
    let mut host = Host::new();
    host.unit.connect_printer(Pc8023::new(Default::default()));

    #[rustfmt::skip]
    let mut program = vec![
        0x21, 0x21, 0x60, // LD HL, 0x6021
        0x7E,             // LD A, (HL)
        0xB7,             // OR A
        0x28, 0x14,       // JR Z, 0x601B
        0xDB, 0xF7,       // IN A, (0xF7)
        0x0F,             // RRCA
        0x38, 0xFB,       // JR C, 0x6007: wait until the printer is not busy
        0x7E,             // LD A, (HL)
        0xD3, 0xF7,       // OUT (0xF7), A
        0xD3, 0xF6,       // OUT (0xF6), A: strobe
        0xDB, 0xF7,       // IN A, (0xF7)
        0x0F,             // RRCA
        0x30, 0xFB,       // JR NC, 0x6011: wait until it takes the byte
        0xD3, 0xF6,       // OUT (0xF6), A: end of the strobe
        0x23,             // INC HL
        0x18, 0xE8,       // JR 0x6003
        0x3E, 0x5A,       // LD A, 0x5A
        0xDF,             // RST 0x18: send A to the host
        0xC3, 0xC1, 0x00, // JP 0x00C1: back to the firmware
    ];
    program.extend_from_slice(b"HACCHI\r\0");

    host.send(0x0C, true);
    let length = program.len() as u16;
    for byte in [0x60, 0x00, (length >> 8) as u8, length as u8].into_iter().chain(program) {
        host.send(byte, false);
    }
    host.send(0x0D, true);
    host.send(0x60, false);
    host.send(0x00, false);
    assert_eq!(0x5A, host.receive());

    // The printer prints the line as its head moves across it, in well under a second.
    let mut shapes = Vec::new();
    for _ in 0..8_000_000 {
        host.unit.clock_edge();
        let marks = host.unit.printer().unwrap().take_output().marks;
        shapes.extend(marks.iter().map(|mark| mark.shape));
    }
    assert_eq!(b"HACCHI".map(Shape::Character).to_vec(), shapes);
}

/// Command 00 of the firmware sets up the disk controller and recalibrates the drives (015D), and command 01 writes
/// sectors (045E), from their number, the drive, the track and the first sector. The firmware ends the transfer with TC
/// before the controller records the last byte (03C2), which must still be written.
#[test]
#[ignore]
fn write_from_the_host() {
    let sectors: Vec<Sector> = (1..=16)
        .map(|r| Sector {
            id: Id { c: 0, h: 0, r, n: 1 },
            density: Density::Mfm,
            is_deleted: false,
            has_id_error: false,
            data: Some((vec![0xE5; 256], false)),
        })
        .collect();
    let mut disk = Disk::unformatted(80);
    disk.tracks[0] = Some(Track::new(Density::Mfm, &sectors));
    let mut host = Host::new();
    host.unit.drive(0).unwrap().insert(disk);

    let data: Vec<u8> = (0..512).map(|index| (index % 255 + 1) as u8).collect();
    host.send(0x00, true);
    host.send(0x01, true);
    for byte in [2, 0, 0, 3].into_iter().chain(data.iter().copied()) {
        host.send(byte, false);
    }
    host.wait_until_idle();

    let sectors = host.unit.drive(0).unwrap().disk().unwrap().track(0, 0).unwrap().sectors();
    let written: Vec<u8> =
        sectors[2..4].iter().flat_map(|sector| sector.data.clone().unwrap().0).collect();
    assert_eq!(data, written);
}
