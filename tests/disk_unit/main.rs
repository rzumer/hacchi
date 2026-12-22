use hacchi::cpu::register::{RegisterPairType, SingleRegisterType};
use hacchi::disk_unit::{Model, Pc8031, ROM_SIZE};
use hacchi::ppi::Port;
use hacchi::printer::{self, Shape};

/// Returns a unit that runs the given program from address 0, until it reaches the end of it.
fn run(program: &[u8]) -> Pc8031 {
    let mut rom = [0xFF; ROM_SIZE];
    rom[..program.len()].copy_from_slice(program);
    let mut unit = Pc8031::new(&rom, Model::default(), false);
    for _ in 0..10_000 {
        unit.clock_edge();
        let has_ended = unit
            .cpu()
            .is_some_and(|cpu| usize::from(cpu.registers[RegisterPairType::PC]) == program.len());
        if has_ended {
            return unit;
        }
    }
    panic!("the program did not end");
}

/// The firmware is at 0000-07FF, the RAM at 4000-7FFF, and nothing answers elsewhere.
#[test]
fn memory_map() {
    #[rustfmt::skip]
    let program = [
        0x3E, 0x5A,       // LD A, 0x5A
        0x32, 0x00, 0x40, // LD (0x4000), A
        0x32, 0xFF, 0x7F, // LD (0x7FFF), A
        0x32, 0x00, 0x80, // LD (0x8000), A
        0x3A, 0xFF, 0x7F, // LD A, (0x7FFF)
        0x47,             // LD B, A
        0x3A, 0x00, 0x80, // LD A, (0x8000)
        0x4F,             // LD C, A
        0x3A, 0x00, 0x00, // LD A, (0x0000)
    ];
    let unit = run(&program);
    let cpu = unit.cpu().unwrap();
    let registers = &cpu.registers;
    assert_eq!(0x5A, registers[SingleRegisterType::B]);
    assert_eq!(0xFF, registers[SingleRegisterType::C]);
    assert_eq!(0x3E, registers[SingleRegisterType::A]);
}

/// Port FA is the main status register of the disk controller, which is ready for a command once it is reset.
#[test]
fn disk_controller() {
    let program = [0xDB, 0xFA]; // IN A, (0xFA)
    let unit = run(&program);
    assert_eq!(0x80, unit.cpu().unwrap().registers[SingleRegisterType::A]);
}

/// The 8255 starts with every port as an input, which the host pulls up without a cable, and port B follows the mode
/// that the firmware sets.
#[test]
fn ppi() {
    #[rustfmt::skip]
    let program = [
        0x3E, 0x91, // LD A, 0x91
        0xD3, 0xFF, // OUT (0xFF), A
        0x3E, 0xA5, // LD A, 0xA5
        0xD3, 0xFD, // OUT (0xFD), A
        0xDB, 0xFC, // IN A, (0xFC)
    ];
    let unit = run(&program);
    assert_eq!(0xA5, unit.cable_outputs(hacchi::ppi::Port::B));
    assert_eq!(0xFF, unit.cpu().unwrap().registers[SingleRegisterType::A]);
}

/// The unit prints through ports F6 and F7. Each write of port F6 gives /PSTB the level of BUSY, so a program that
/// waits for the printer to be ready, then for it to be busy, sends a byte with two writes.
#[test]
fn printer() {
    let mut program = Vec::new();
    for &byte in b"A\r" {
        #[rustfmt::skip]
        program.extend_from_slice(&[
            0xDB, 0xF7,       // IN A, (0xF7)
            0x0F,             // RRCA
            0x38, 0xFB,       // JR C, -5
            0x3E, byte,       // LD A, byte
            0xD3, 0xF7,       // OUT (0xF7), A
            0xD3, 0xF6,       // OUT (0xF6), A
            0xDB, 0xF7,       // IN A, (0xF7)
            0x0F,             // RRCA
            0x30, 0xFB,       // JR NC, -5
            0xD3, 0xF6,       // OUT (0xF6), A
        ]);
    }
    program.extend_from_slice(&[0x18, 0xFE]); // JR -2
    let mut rom = [0xFF; ROM_SIZE];
    rom[..program.len()].copy_from_slice(&program);
    let mut unit = Pc8031::new(&rom, Model::default(), false);
    unit.connect_printer(printer::Configuration::default());
    let mut shapes = Vec::new();
    // Printing the line takes well under a second.
    for _ in 0..8_000_000 {
        unit.clock_edge();
        shapes.extend(unit.printer().unwrap().take_output().iter().map(|mark| mark.shape));
    }
    assert_eq!(vec![Shape::Character(b'A')], shapes);
}

/// The models have one or two drives of their own, with one head except the PC-8031-2W, and their expansions add a
/// drive to the PC-8031-1V and two to the others.
#[test]
fn models() {
    let rom = [0xFF; ROM_SIZE];
    for (model, drives, heads) in [
        (Model::Pc8031, [2, 4], 1),
        (Model::Pc8031_1V, [1, 2], 1),
        (Model::Pc8031_1W, [2, 4], 1),
        (Model::Pc8031_2W, [2, 4], 2),
    ] {
        for (has_expansion, drives) in [false, true].into_iter().zip(drives) {
            let mut unit = Pc8031::new(&rom, model, has_expansion);
            assert_eq!(drives, unit.drive_count());
            assert_eq!(heads, unit.drive(0).unwrap().heads());
        }
    }
}

/// The second bit of port F8 turns on the motors of the second and the fourth drive, and the fourth bit enables
/// precompensation.
#[test]
fn drive_control() {
    #[rustfmt::skip]
    let program = [
        0x3E, 0x0A, // LD A, 0x0A
        0xD3, 0xF8, // OUT (0xF8), A
    ];
    let mut rom = [0xFF; ROM_SIZE];
    rom[..program.len()].copy_from_slice(&program);
    let mut unit = Pc8031::new(&rom, Model::Pc8031_2W, true);
    for _ in 0..100 {
        unit.clock_edge();
    }
    let motors: Vec<_> = (0..4).map(|drive| unit.drive(drive).unwrap().is_motor_on()).collect();
    assert_eq!([false, true, false, true], motors[..]);
    assert!(unit.is_precompensation_enabled());
}

/// In standby, the lamps of drives 1 to 3 give little light and that of drive 4 is on most of the time, since the disk
/// controller polls the units for 120 clock periods each and unit 3 for the rest of 8192. During a command that reads,
/// only the lamp of its drive is on.
#[test]
fn lamps() {
    /// Returns the light of the lamps for 10 cycles of the polling, once the given program has run for as long.
    fn levels(program: &[u8]) -> [f32; 4] {
        let mut rom = [0xFF; ROM_SIZE];
        rom[..program.len()].copy_from_slice(program);
        let mut unit = Pc8031::new(&rom, Model::default(), true);
        for _ in 0..2 {
            unit.take_lamp_levels();
            for _ in 0..10 * 8192 * 2 {
                unit.clock_edge();
            }
        }
        unit.take_lamp_levels()
    }

    let polling = 120.0 / 8192.0;
    // JR -2
    assert_eq!([polling, polling, polling, 1.0 - 3.0 * polling], levels(&[0x18, 0xFE]));
    #[rustfmt::skip]
    let read_id = [
        0x3E, 0x4A, // LD A, 0x4A, which is Read ID
        0xD3, 0xFB, // OUT (0xFB), A
        0xDB, 0xFA, // IN A, (0xFA)
        0x07,       // RLCA
        0x30, 0xFB, // JR NC, -5
        0x3E, 0x01, // LD A, 1, which is the unit
        0xD3, 0xFB, // OUT (0xFB), A
        0x18, 0xFE, // JR -2
    ];
    assert_eq!([0.0, 1.0, 0.0, 0.0], levels(&read_id));
}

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
/// through the port, then sends 5A to the host and goes back to the loop of the firmware that waits for commands. The
/// firmware must be given in the `DISK_UNIT_ROM` environment variable.
#[test]
#[ignore]
fn printer_from_the_host() {
    let path = std::env::var("DISK_UNIT_ROM").expect("DISK_UNIT_ROM must be set");
    let rom = std::fs::read(path).unwrap();
    let mut unit = Pc8031::new(&rom.try_into().unwrap(), Model::Pc8031_2W, false);
    unit.connect_printer(printer::Configuration::default());
    let mut host = Host { unit, data: 0xFF, signals: 0 };
    host.set(0, false);
    // The firmware takes commands once it has checked its drives, in its idle loop at 00CC.
    for _ in 0..80_000_000 {
        host.unit.clock_edge();
        if host.unit.cpu().is_some_and(|cpu| cpu.registers[RegisterPairType::PC] == 0x00CC) {
            break;
        }
    }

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
        let marks = host.unit.printer().unwrap().take_output();
        shapes.extend(marks.iter().map(|mark| mark.shape));
    }
    assert_eq!(b"HACCHI".map(Shape::Character).to_vec(), shapes);
}
