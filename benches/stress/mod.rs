//! A stress test of the emulator: benchmarks of a PC-8001mkIISR in N80SR mode that keeps its graphics, its sound
//! circuits, its MIDI interface or a disk unit busy, or all of them at once.

use super::{create_pc8001, rom};
use criterion::measurement::WallTime;
use criterion::{BenchmarkGroup, Throughput};
use hacchi::clock::Clocked;
use hacchi::cpu::register::RegisterPairType;
use hacchi::disk::{Density, Disk, Id, Sector, Track};
use hacchi::disk_unit::{Model, Pc8031, ROM_SIZE};
use hacchi::pc8001::{Mk2Card, Mk2SrConfiguration, Pc8001};
use hacchi::sound_board::Model::Pc8801_10;

/// What the machine does while it displays 80x25 characters and sweeps 8000 to BFFF.
#[derive(Clone, Copy, Default)]
struct Workload {
    /// It reads and writes the three planes through the ALU instead of RAM, and displays them.
    has_graphics: bool,
    /// The YM2203 plays a tone.
    has_fm: bool,
    /// Both AY-3-8910 of a PC-8801-10 play a tone, and its MIDI interface sends bytes without a pause.
    has_midi: bool,
    /// A disk unit writes the 16 sectors of a track and reads them, without commands from the machine.
    has_disk: bool,
}

fn out(port: u8, value: u8) -> [u8; 4] {
    [0x3E, value, 0xD3, port] // LD A, value; OUT (port), A
}

/// Plays the same tone as tests/pc8001/mk2/sr/sound.rs, with enough time for the YM2203 after each write.
fn start_fm(program: &mut Vec<u8>) {
    for (register, value) in
        [(0xB0, 0x07), (0x3C, 0x01), (0x5C, 0x1F), (0xA4, 0x24), (0xA0, 0x10), (0x28, 0x80)]
    {
        program.extend(out(0x44, register));
        program.extend(out(0x45, value));
        program.extend([0x06, 0x08, 0x10, 0xFE]); // LD B, 8; DJNZ -2
    }
}

/// Starts a tone on each AY-3-8910, and sets the MIDI interface like tests/pc8001/mk2/sound_board.rs.
fn start_board(program: &mut Vec<u8>) {
    for (port, period) in [(0xA0, 113), (0xA2, 179)] {
        for (register, value) in [(0, period), (7, 0x3E), (8, 0x0F)] {
            program.extend(out(port, register));
            program.extend(out(port + 1, value));
        }
    }
    for value in [0x00, 0x00, 0x00, 0x40, 0x6E, 0x15] {
        program.extend(out(0xC3, value));
    }
}

impl Workload {
    /// Returns the program of the machine, which ends with a loop.
    fn program(self) -> Vec<u8> {
        let mut program = out(0x33, if self.has_graphics { 0xC0 } else { 0x80 }).to_vec();
        if self.has_graphics {
            // 640 dots in 8 colors. The ALU sets blue, and inverts red and green.
            program.extend(out(0x31, 0x18));
            for color in 0..8 {
                program.extend(out(0x54 + color, color));
            }
            program.extend(out(0x34, 0x61));
            program.extend(out(0x35, 0x80));
        }
        if self.has_fm {
            start_fm(&mut program);
        }
        if self.has_midi {
            start_board(&mut program);
        }
        program.extend([0x21, 0x00, 0x80]); // LD HL, 0x8000
        let start = program.len();
        program.extend([0x7E, 0x75, 0x23, 0xCB, 0xB4]); // LD A, (HL); LD (HL), L; INC HL; RES 6, H
        if self.has_midi {
            program.extend([0xDB, 0xC3, 0xE6, 0x01, 0x28, 0x04]); // IN A, (0xC3); AND 1; JR Z, +4
            program.extend(out(0xC2, 0xF8));
        }
        let offset = (program.len() - start + 2) as u8;
        program.extend([0x18, offset.wrapping_neg()]); // JR start
        program
    }

    /// Returns a machine that runs the program, after checking that it does everything.
    fn machine(self) -> Pc8001 {
        let card = self.has_midi.then_some(Mk2Card::SoundBoard(Pc8801_10));
        let configuration = Mk2SrConfiguration { card, ..Default::default() };
        let mut machine = create_pc8001(configuration, &self.program());
        assert!(machine.is_n80sr_lamp_lit());
        machine.speaker().take_samples();
        if self.has_midi {
            machine.sound_boards()[0].midi().unwrap().set_connected(true);
        }
        machine.run_frame();
        if self.has_graphics {
            assert!(machine.monitor().picture().contains(&7), "no graphics");
        }
        if self.has_fm {
            let samples = machine.speaker().take_samples();
            assert!(samples.iter().any(|&value| value < -0.1), "no FM tone");
        }
        if self.has_midi {
            let board = &mut machine.sound_boards()[0];
            let samples = board.take_stereo_samples().unwrap();
            for channel in 0..2 {
                assert!(samples.iter().any(|pair| pair[channel] > 0.0), "silent PSG {channel}");
            }
            // The cable was connected in the middle of the first byte.
            let bytes = board.midi().unwrap().take_sent();
            assert!(bytes.len() > 40 && bytes.iter().skip(1).all(|byte| byte.data == 0xF8));
        }
        if self.has_disk {
            assert!(machine.connect_disk_unit(disk_unit()).is_ok());
        }
        machine
    }
}

/// Returns a disk unit that writes the 16 sectors of a track, then reads and checks them, in a loop. It halts on any
/// error.
fn disk_unit() -> Pc8031 {
    const WAIT: [u8; 5] = [0xDB, 0xFA, 0x07, 0x30, 0xFB]; // IN A, (0xFA); RLCA; JR NC, -5
    let send = |byte| [WAIT.as_slice(), &out(0xFB, byte)].concat();
    let mut program = out(0xF8, 1).to_vec(); // Motor of the first drive
    program.extend(out(0xF7, 8)); // Data separator
    program.extend([0x03, 0xF0, 0x01].into_iter().flat_map(send)); // Specify, without DMA
    program.extend([0x21, 0, 0]); // LD HL, 0, the number of verified tracks
    let start = program.len() as u16;
    for command in [0x45, 0x46] {
        let bytes = [command, 0, 0, 0, 1, 1, 16, 0x20, 0xFF]; // Write Data, then Read Data
        program.extend(bytes.into_iter().flat_map(send));
        program.extend([0x11, 0, 0x10]); // LD DE, 4096
        let next = program.len();
        program.extend(WAIT);
        if command == 0x45 {
            program.extend(out(0xFB, 0xA5));
        } else {
            program.extend([0xDB, 0xFB, 0xFE, 0xA5, 0x28, 1, 0x76]); // IN A, (0xFB); CP 0xA5; JR Z, +1; HALT
        }
        program.extend([0x1B, 0x7A, 0xB3]); // DEC DE; LD A, D; OR E
        let offset = (program.len() - next + 2) as u8;
        program.extend([0x20, offset.wrapping_neg()]); // JR NZ, next
        program.extend([0xDB, 0xF8]); // IN A, (0xF8) pulses TC
        for byte in 0..7 {
            program.extend(WAIT);
            program.extend([0xDB, 0xFB]); // IN A, (0xFB)
            if byte < 3 {
                program.extend([0xB7, 0x28, 1, 0x76]); // OR A; JR Z, +1; HALT
            }
        }
    }
    program.extend([0x23, 0xC3]); // INC HL; JP start
    program.extend(start.to_le_bytes());
    let firmware: [u8; ROM_SIZE] = rom(program);
    let mut unit = Pc8031::new(&firmware, Model::Pc8031_2W, false);
    let sectors: Vec<_> = (1..=16)
        .map(|r| Sector {
            id: Id { c: 0, h: 0, r, n: 1 },
            density: Density::Mfm,
            is_deleted: false,
            has_id_error: false,
            data: Some((vec![0; 256], false)),
        })
        .collect();
    let mut disk = Disk::unformatted(1);
    disk.tracks[0] = Some(Track::new(Density::Mfm, &sectors));
    unit.drive(0).unwrap().insert(disk);
    // The motor starts, and the disk turns a few times.
    unit.run(12_000_000);
    while unit.cpu().is_running() {
        unit.run(1);
    }
    assert!(!unit.cpu().pins.halt.get(), "disk verification failed during setup");
    assert!(unit.drive(0).unwrap().is_modified());
    assert!(unit.cpu().registers[RegisterPairType::HL] >= 1, "no track verified");
    unit
}

/// Runs the machine for a frame, and takes its sound and its MIDI output, as some of their work waits until then.
fn run_frame(machine: &mut Pc8001) {
    machine.run_frame();
    machine.speaker().take_samples();
    for board in machine.sound_boards() {
        board.speaker().take_samples();
        board.midi().unwrap().take_sent();
    }
    if let Some(unit) = machine.disk_unit() {
        assert!(!unit.cpu().pins.halt.get(), "disk verification failed");
    }
}

pub fn bench(group: &mut BenchmarkGroup<WallTime>) {
    let memory = Workload::default();
    let all = Workload { has_graphics: true, has_fm: true, has_midi: true, has_disk: true };
    for (name, workload) in [
        ("Frame of a PC-8001mkIISR", memory),
        ("Frame of a PC-8001mkIISR with ALU", Workload { has_graphics: true, ..memory }),
        ("Frame of a PC-8001mkIISR with FM", Workload { has_fm: true, ..memory }),
        ("Frame of a PC-8001mkIISR with PSG and MIDI", Workload { has_midi: true, ..memory }),
        ("Frame of a PC-8001mkIISR with disk transfers", Workload { has_disk: true, ..memory }),
        ("Frame of a PC-8001mkIISR with all workloads", all),
    ] {
        let mut machine = workload.machine();
        let start = machine.elapsed_cycles();
        run_frame(&mut machine);

        group.throughput(Throughput::Elements(machine.elapsed_cycles() - start));
        group.bench_function(name, |b| b.iter(|| run_frame(&mut machine)));
    }
}
