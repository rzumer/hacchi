//! Exercise wired remote control with an independent Z80 transmitter.
use super::*;
use hacchi::laserdisc::Side;
use test_case::test_case;

const SIDE: Side = Side { frames: 300, checksum: 123 };

fn command(program: &mut Vec<u8>, code: u8) {
    // LD D, duration in half milliseconds / RST 08 to toggle UOP1.
    let mut pulse = |units| program.extend([0x16, units, 0xcf]);
    for gap in [20, 200] {
        pulse(16);
        pulse(8);
        for byte in [0xa8, 0x57, code, !code] {
            for bit in 0..8 {
                pulse(1);
                pulse(if byte & (1 << bit) == 0 { 1 } else { 3 });
            }
        }
        pulse(1);
        pulse(gap);
    }
    // IN A,(30h) / AND 80h / JR Z, back to IN.
    program.extend([0xdb, 0x30, 0xe6, 0x80, 0x28, 0xfa]);
}

fn machine(targets: [u32; 2], display: bool, configuration: Mk2Configuration) -> Pc8001 {
    let mut program = vec![
        0xc3, 0x16, 0, 0, 0, 0, 0, 0, // JP start
        0x7b, 0xee, 0x40, 0x5f, 0xd3, 0x40, // 08: toggle E bit 6 and OUT (40h),A
        0x06, 128, 0x10, 0xfe, 0x15, 0x20, 0xf9, // LD B,128 / DJNZ / DEC D / JR NZ
        0xc9, // RET
        0x31, 0, 0xf0, 0x1e, 0x40, 0x7b, 0xd3, 0x40, // start: stack and idle high
    ];
    if display {
        // Refresh stretches each delay loop in the transmitter.
        program.extend(display_program(FORMAT_25_ROWS));
        program.extend(out(0x30, COLUMNS_80));
    }
    for target in targets {
        command(&mut program, 0x41);
        for digit in target.to_string().bytes() {
            command(&mut program, digit - b'0');
        }
        command(&mut program, 0x42);
        command(&mut program, 0x17);
        // Keep playing for about one second.
        program.extend([0x1e, 3, 0x01, 0, 0xa0, 0x0b, 0x78, 0xb1, 0x20, 0xfb, 0x1d, 0x20, 0xf5]);
        // Restore the idle output latch in E.
        program.extend([0x1e, 0x40]);
    }
    program.push(0x76);
    let mut pc = machine_with_configuration(&program, &[0; CHARACTER_ROM_SIZE], configuration);
    pc.set_laserdisc(Some(SIDE));
    pc
}

#[test_case(false, false; "idle")]
#[test_case(false, true; "memory waits")]
#[test_case(true, false; "display")]
#[test_case(true, true; "display and memory waits")]
fn seek_forward_and_back(display: bool, has_memory_wait: bool) {
    let mut pc = machine([121, 11], display, Mk2Configuration { has_memory_wait, ..MK2 });
    let mut starts = Vec::new();
    let mut playing = false;
    while !pc.cpu().pins.halt.get() {
        pc.step();
        let now = pc.elapsed_cycles();
        assert!(now < CPU_FREQUENCY * 15, "player timed out");
        let player = pc.laserdisc().unwrap();
        if !playing && player.playing(now) {
            starts.push(player.frame(now).unwrap());
        }
        playing = player.playing(now);
    }
    assert_eq!(starts, [121, 11]);
}

#[cfg(feature = "state")]
#[test]
fn save_during_packet() {
    let mut pc = machine([12, 3], false, MK2);
    while !pc.general_purpose_outputs().unwrap().uop1 {
        pc.step();
    }
    for _ in 0..8000 {
        pc.step();
    }
    let state = pc.save_state();
    let mut other = machine([12, 3], false, MK2);
    other.set_laserdisc(Some(Side { checksum: 456, ..SIDE }));
    assert_eq!(other.load_state(&state), Err(hacchi::pc8001::StateError::Configuration));
    other.set_laserdisc(Some(SIDE));
    other.load_state(&state).unwrap();
    while !other.laserdisc().unwrap().playing(other.elapsed_cycles()) {
        other.step();
        assert!(other.elapsed_cycles() < CPU_FREQUENCY * 4);
    }
    assert_eq!(other.laserdisc().unwrap().frame(other.elapsed_cycles()), Some(12));
}
