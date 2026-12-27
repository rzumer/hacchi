mod firmware;

use hacchi::clock::{Clocked, SECOND};
use hacchi::cpu::register::{RegisterPairType, SingleRegisterType};
use hacchi::disk::{Density, Disk, Id, Pulse, Sector, Track};
use hacchi::disk_unit::{Model, Pc8031, Separator, ROM_SIZE};
use hacchi::ppi::Port;
use hacchi::printer::{Pc8023, Shape};

/// The instructions that wait until the disk controller is ready for a byte, or has one.
#[rustfmt::skip]
const WAIT_FOR_CONTROLLER: [u8; 5] = [
    0xDB, 0xFA, // IN A, (0xFA)
    0x07,       // RLCA
    0x30, 0xFB, // JR NC, -5
];

/// Returns the instructions that send the bytes of a command to the disk controller.
fn command(bytes: &[u8]) -> Vec<u8> {
    let send = |&byte: &u8| {
        // LD A, byte; OUT (0xFB), A
        [&WAIT_FOR_CONTROLLER[..], &[0x3E, byte, 0xD3, 0xFB]].concat()
    };
    bytes.iter().flat_map(send).collect()
}

/// Returns a unit with the given program at address 0.
fn unit_with(model: Model, has_expansion: bool, program: &[u8]) -> Pc8031 {
    let mut rom = [0xFF; ROM_SIZE];
    rom[..program.len()].copy_from_slice(program);
    Pc8031::new(&rom, model, has_expansion)
}

/// Returns a unit that runs the given program from address 0, until it reaches the end of it.
fn run(program: &[u8]) -> Pc8031 {
    run_on(Model::default(), program)
}

/// Does the same as [`run`] on a unit of the given model.
fn run_on(model: Model, program: &[u8]) -> Pc8031 {
    let mut unit = unit_with(model, false, program);
    for _ in 0..10_000 {
        unit.run(1);
        let cpu = unit.cpu();
        if !cpu.is_running() && usize::from(cpu.registers[RegisterPairType::PC]) == program.len() {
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
    let registers = &unit.cpu().registers;
    assert_eq!(0x5A, registers[SingleRegisterType::B]);
    assert_eq!(0xFF, registers[SingleRegisterType::C]);
    assert_eq!(0x3E, registers[SingleRegisterType::A]);
}

/// Every M1 cycle has a WAIT state, so an instruction lasts a clock cycle more for each of its opcode fetches.
#[test]
fn wait_states() {
    for (instruction, duration) in [
        (&[0x00][..], 4 + 1),                // NOP
        (&[0xCB, 0x5F], 8 + 2),              // BIT 3, A
        (&[0xDB, 0xFE], 11 + 1),             // IN A, (0xFE)
        (&[0x32, 0x00, 0x40], 13 + 1),       // LD (0x4000), A
        (&[0xDD, 0xCB, 0x00, 0x46], 20 + 2), // BIT 0, (IX + 0), of which the last byte is not fetched in an M1 cycle
    ] {
        // The instruction follows a NOP, at the end of which the time is first read.
        let mut unit = unit_with(Model::default(), false, &[&[0x00], instruction].concat());
        let mut run_to = |address: usize| {
            (1..1000)
                .find(|_| {
                    unit.run(1);
                    let cpu = unit.cpu();
                    !cpu.is_running() && usize::from(cpu.registers[RegisterPairType::PC]) == address
                })
                .expect("the program does not reach the address")
        };
        run_to(1);
        assert_eq!(2 * duration, run_to(1 + instruction.len()), "{instruction:02X?}");
    }
}

/// Port FA is the main status register of the disk controller, which is ready for a command once it is reset.
#[test]
fn disk_controller() {
    let program = [0xDB, 0xFA]; // IN A, (0xFA)
    let unit = run(&program);
    assert_eq!(0x80, unit.cpu().registers[SingleRegisterType::A]);
}

/// The processor waits for the disk controller with HALT, and reads LD A, A when it acknowledges its interrupt. The
/// cycle has a WAIT state, like any other M1 cycle, so that IORQ is active for 5 clock edges instead of 3.
#[test]
fn interrupt_acknowledge() {
    let mut program = command(&[0x07, 0x00]); // Recalibrate for unit 0
    #[rustfmt::skip]
    program.extend([
        0x3E, 0x5A, // LD A, 0x5A
        0xFB,       // EI
        0x76,       // HALT
        0x18, 0xFE, // JR -2
    ]);
    let mut unit = unit_with(Model::default(), false, &program);

    let mut instruction = Vec::new();
    // The controller ends the command in a few polling cycles, as the head is already on track 0.
    for _ in 0..100 * 8192 {
        unit.run(1);
        let pins = &unit.cpu().pins;
        if pins.iorq.get() && pins.m1.get() {
            instruction.push(pins.data.get());
        }
    }
    assert_eq!([0x7F; 5], instruction[..]);
    while unit.cpu().is_running() {
        unit.run(1);
    }
    let registers = &unit.cpu().registers;
    assert_eq!(0x5A, registers[SingleRegisterType::A]);
    assert_eq!(program.len() - 2, usize::from(registers[RegisterPairType::PC]));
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
    assert_eq!(0xA5, unit.cable_outputs(Port::B));
    assert_eq!(0xFF, unit.cpu().registers[SingleRegisterType::A]);
}

/// The unit prints through ports F6 and F7. Bit 0 of port F6 is the level of /PSTB, and bit 1 of port F7 is set from
/// the strobe until the printer acknowledges the byte.
#[test]
fn printer() {
    let mut program = Vec::new();
    for &byte in b"A\r" {
        #[rustfmt::skip]
        program.extend_from_slice(&[
            0xDB, 0xF7,       // IN A, (0xF7)
            0xE6, 0x03,       // AND 3
            0x20, 0xFA,       // JR NZ, -6
            0x3E, byte,       // LD A, byte
            0xD3, 0xF7,       // OUT (0xF7), A
            0xAF,             // XOR A
            0xD3, 0xF6,       // OUT (0xF6), A
            0x3C,             // INC A
            0xD3, 0xF6,       // OUT (0xF6), A
        ]);
    }
    program.extend_from_slice(&[0x18, 0xFE]); // JR -2
    let mut unit = unit_with(Model::default(), false, &program);
    unit.connect_printer(Pc8023::new(Default::default()));
    let mut shapes = Vec::new();
    // Printing the line takes well under a second.
    for _ in 0..8_000_000 {
        unit.run(1);
        shapes.extend(unit.printer().unwrap().take_output().marks.iter().map(|mark| mark.shape));
    }
    assert_eq!(vec![Shape::Character(b'A')], shapes);
}

/// Port F7 gives BUSY on bit 0, which floats high without a printer. Bit 1 is set by a strobe, for which bit 0 of port
/// F6 is low, and nothing drives the other bits.
#[test]
fn printer_signals() {
    for (strobe, expected) in [
        (&[][..], 0xFD),
        (&[0xFF], 0xFD),
        (&[0xFE], 0xFF),
        // Without a printer, nothing acknowledges the strobe.
        (&[0x00, 0x01], 0xFF),
    ] {
        // LD A, byte; OUT (0xF6), A
        let mut program: Vec<_> =
            strobe.iter().flat_map(|&byte| [0x3E, byte, 0xD3, 0xF6]).collect();
        program.extend([0xDB, 0xF7]); // IN A, (0xF7)
        assert_eq!(expected, run(&program).cpu().registers[SingleRegisterType::A], "{strobe:02X?}");
    }
}

/// The PC-80S31 has no printer port, so nothing answers at port F7.
#[test]
fn no_printer_port() {
    let unit = run_on(Model::Pc80S31, &[0xDB, 0xF7]); // IN A, (0xF7)
    assert_eq!(0xFF, unit.cpu().registers[SingleRegisterType::A]);
}

/// A reset ends the strobe and clears the flip-flop that waits for the printer to acknowledge it.
#[test]
fn printer_reset() {
    #[rustfmt::skip]
    let program = [
        0xDB, 0xF7, // IN A, (0xF7)
        0x47,       // LD B, A
        0xAF,       // XOR A
        0xD3, 0xF6, // OUT (0xF6), A
        0xDB, 0xF7, // IN A, (0xF7)
    ];
    let mut unit = run(&program);
    for is_resetting in [true, false] {
        unit.set_reset(is_resetting);
        unit.run(100);
    }
    while unit.cpu().is_running() {
        unit.run(1);
    }
    let registers = &unit.cpu().registers;
    assert_eq!(0xFD, registers[SingleRegisterType::B]);
}

/// The models have one or two drives, with one head except on the PC-8031-2W and the PC-80S31, and their expansions add
/// one drive to the PC-8031-1V and two to the others.
#[test]
fn models() {
    for (model, drives, heads) in [
        (Model::Pc8031, [2, 4], 1),
        (Model::Pc8031_1V, [1, 2], 1),
        (Model::Pc8031_1W, [2, 4], 1),
        (Model::Pc8031_2W, [2, 4], 2),
        (Model::Pc80S31, [2, 4], 2),
    ] {
        assert_eq!(heads, model.heads());
        for (has_expansion, drives) in [false, true].into_iter().zip(drives) {
            assert_eq!(drives, unit_with(model, has_expansion, &[]).drive_count());
        }
    }
}

/// The second bit of port F8 turns on the motors of the second and the fourth drive. Port F9 is the same port.
#[test]
fn drive_control() {
    for port in [0xF8, 0xF9] {
        #[rustfmt::skip]
        let program = [
            0x3E, 0x0A, // LD A, 0x0A
            0xD3, port, // OUT (port), A
        ];
        let mut unit = unit_with(Model::Pc8031_2W, true, &program);
        unit.run(100);
        let motors: Vec<_> = (0..4).map(|drive| unit.drive(drive).unwrap().is_motor_on()).collect();
        assert_eq!([false, true, false, true], motors[..]);
    }
}

/// The ready bit of Sense Drive Status is always set. The two-sided bit is only set on the PC-80S31, once the drive is
/// ready.
#[test]
fn drive_status() {
    let mut program = vec![
        0x3E, 0x01, // LD A, 1
        0xD3, 0xF8, // OUT (0xF8), A, which starts the motor of drive 1
    ];
    let start = program.len();
    // Sense Drive Status for unit 0, over and over.
    program.extend(command(&[0x04, 0x00]));
    program.extend(WAIT_FOR_CONTROLLER);
    #[rustfmt::skip]
    program.extend([
        0xDB, 0xFB,              // IN A, (0xFB)
        0x47,                    // LD B, A
        0xC3, start as u8, 0x00, // JP start
    ]);

    const TWO_SIDED: u8 = 1 << 3;
    const TRACK_0: u8 = 1 << 4;
    const READY: u8 = 1 << 5;
    for (model, drive_ready) in
        [(Model::Pc8031, 0), (Model::Pc8031_2W, 0), (Model::Pc80S31, TWO_SIDED)]
    {
        let mut unit = unit_with(model, false, &program);
        // Returns the status after a number of milliseconds.
        let status_after = |unit: &mut Pc8031, milliseconds: u64| {
            unit.run(milliseconds * 8000);
            while unit.cpu().is_running() {
                unit.run(1);
            }
            unit.cpu().registers[SingleRegisterType::B]
        };
        assert_eq!(READY | TRACK_0, status_after(&mut unit, 1));
        unit.drive(0).unwrap().insert(Disk::unformatted(84));
        // The drive is ready at the second index pulse, and a revolution of the disk takes 200 ms.
        assert_eq!(READY | TRACK_0, status_after(&mut unit, 190));
        assert_eq!(READY | TRACK_0 | drive_ready, status_after(&mut unit, 250));
        unit.drive(0).unwrap().eject();
        assert_eq!(READY | TRACK_0, status_after(&mut unit, 1));
    }
}

/// With a value of N, the data separator finds pulses up to N - 1 counts early or 16 - N counts late in the right cell,
/// wherever its clock begins. It counts every 125 ns in MFM, and in FM twice in a row every 500 ns.
#[test]
fn data_separator_window() {
    // The largest number of counts within a number of periods of 125 ns.
    let mfm_counts = |shift: i32| shift;
    let fm_counts = |shift: i32| shift / 4 * 2 + [0, 1, 2, 2][shift as usize % 4];
    let formats: [(_, _, &dyn Fn(i32) -> i32); 2] =
        [(Density::Mfm, 16, &mfm_counts), (Density::Fm, 32, &fm_counts)];
    for (density, cell, counts) in formats {
        for (value, shift) in (0..16u8).flat_map(|value| (0..18).map(move |shift| (value, shift))) {
            let is_found = (0..4).all(|start| {
                let mut separator = Separator::default();
                separator.set_window(value);
                // The pulses are 4 cells apart on average, and come early and late in turn.
                let pulse = |index: i32| start + 4 * cell * index + index % 2 * shift;
                let mut cells = 0;
                let mut pulses = Vec::new();
                for period in 0..pulse(20) / 2 {
                    let half = |half: i32| (0..20).any(|index| pulse(index) == 2 * period + half);
                    if let Some(has_pulse) = separator.follow(density, [half(0), half(1)]) {
                        cells += 1;
                        pulses.extend(has_pulse.then_some(cells));
                    }
                }
                pulses.len() == 20 && pulses.windows(2).all(|pair| pair[1] - pair[0] == 4)
            });
            let (value, counts) = (i32::from(value), counts(shift));
            let is_in_window = value > counts && 16 - value >= counts;
            assert_eq!(is_in_window, is_found, "{density:?} {value} {shift}");
        }
    }
}

/// The lower 4 bits of port F7 set the window of the data separator. If no pulse can come early enough, Read ID ends
/// without an address mark after two revolutions. The upper 4 bits do not matter.
#[test]
fn data_separator() {
    let sector = Sector {
        id: Id { c: 0, h: 0, r: 1, n: 1 },
        density: Density::Mfm,
        is_deleted: false,
        has_id_error: false,
        data: Some((vec![0; 256], false)),
    };
    // The intervals between the pulses are too short and too long in turn, by 2 of the 16 periods of a cell.
    let pulses = Track::new(Density::Mfm, &[sector]);
    let track = Track::from_pulses(
        (0..)
            .zip(pulses.pulses())
            .map(|(index, pulse): (u32, _)| Pulse { time: pulse.time + index % 2 * 10, ..pulse }),
    );
    for (value, is_readable) in [
        (0x00, false),
        (0xF1, false),
        (0x02, false),
        (0xF3, true),
        (0x08, true),
        (0x0E, true),
        (0x0F, false),
    ] {
        #[rustfmt::skip]
        let program = [
            &[
                0x3E, 0x01,  // LD A, 1
                0xD3, 0xF8,  // OUT (0xF8), A
                0x3E, value, // LD A, value
                0xD3, 0xF7,  // OUT (0xF7), A
            ][..],
            &command(&[0x4A, 0x00]), // Read ID for unit 0
            &WAIT_FOR_CONTROLLER,
            &[0xDB, 0xFB],   // IN A, (0xFB), which is ST0
            &[0x47],         // LD B, A
            &WAIT_FOR_CONTROLLER,
            &[0xDB, 0xFB],   // IN A, (0xFB), which is ST1
            &[0x18, 0xFE],   // JR -2
        ]
        .concat();
        let mut unit = unit_with(Model::default(), false, &program);
        let mut disk = Disk::unformatted(1);
        disk.tracks[0] = Some(track.clone());
        unit.drive(0).unwrap().insert(disk);
        // The head takes 524 ms to load without Specify, and the command then lasts at most two revolutions of 200 ms.
        unit.run(5 * 200 * 8000);
        while unit.cpu().is_running() {
            unit.run(1);
        }
        let registers = &unit.cpu().registers;
        let status = [registers[SingleRegisterType::B], registers[SingleRegisterType::A]];
        // The command ends abnormally, with Missing Address Mark, if it finds none.
        assert_eq!(if is_readable { [0x00, 0x00] } else { [0x40, 0x01] }, status, "{value:02X}");
    }
}

/// In standby, the lamps of drives 1 to 3 give little light and that of drive 4 is on most of the time, since the disk
/// controller polls the units for 120 clock periods each and unit 3 for the rest of 8192. During a command that reads,
/// only the lamp of its drive is on.
#[test]
fn lamps() {
    /// Returns the light of the lamps for 10 polling cycles, once the given program has run for as long.
    fn levels(program: &[u8]) -> [f32; 4] {
        let mut unit = unit_with(Model::default(), true, program);
        for _ in 0..2 {
            unit.take_lamp_levels();
            unit.run(10 * 8192 * 2);
        }
        unit.take_lamp_levels()
    }

    let polling = 120.0 / 8192.0;
    // JR -2
    assert_eq!([polling, polling, polling, 1.0 - 3.0 * polling], levels(&[0x18, 0xFE]));
    let mut read_id = command(&[0x4A, 0x01]); // Read ID for unit 1
    read_id.extend([0x18, 0xFE]); // JR -2
    assert_eq!([0.0, 1.0, 0.0, 0.0], levels(&read_id));
}

/// Seek sends a step pulse in the next polling cycle, of 8192 clock periods, then every 13 cycles with a step
/// rate of 3. The unit gives the time of each one since they were last taken.
#[test]
fn step_pulses() {
    // Specify with the values of the firmware, then Seek for unit 1 to cylinder 3.
    let mut program = command(&[0x03, 0x3A, 0x19, 0x0F, 0x01, 0x03]);
    program.extend([0x18, 0xFE]); // JR -2
    let mut unit = unit_with(Model::default(), false, &program);

    // Runs the unit for a number of cycles, and returns the step pulses with their times in clock periods.
    let mut run = |cycles: u64| -> Vec<_> {
        unit.run(cycles * 8192 * 2);
        let pulses = unit.take_step_pulses().into_iter();
        pulses
            .map(|pulse| (pulse.drive, pulse.is_inward, pulse.time / (SECOND / 4_000_000)))
            .collect()
    };
    // The controller steps unit 1 in its window of the polling, 120 periods after the beginning of a cycle. The first
    // period of the timer is at time 0.
    let time = |cycles: u64| cycles * 8192 - 1 + 120;
    assert_eq!(vec![(1, true, time(1)), (1, true, time(14))], run(20));
    assert_eq!(vec![(1, true, time(7))], run(40));
    assert!(run(40).is_empty());
    assert_eq!(3, unit.drive(1).unwrap().cylinder());
}
