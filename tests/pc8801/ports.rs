//! Tests of the memory map, of the I/O ports, of the interrupts and of the reset button.

use super::programs::interrupt_counter;
use super::*;
use hacchi::calendar::Time;
use hacchi::cpu::register::RegisterPairType;
use hacchi::pc8801::{Basic, Switches};
use std::ops::RangeInclusive;
use test_case::test_case;

/// Returns instructions that store the value of a port at the given address, through register A.
pub const fn store(port: u8, address: u16) -> [u8; 5] {
    let [low, high] = address.to_le_bytes();
    [0xDB, port, 0x32, low, high] // IN A, (port); LD (address), A
}

/// Port 31 selects what is at 0000-7FFF: the ROM of N88-BASIC, that of N-BASIC or RAM. Port 71 puts the 4th ROM at
/// 6000-7FFF, in place of the end of the former only. Programs that change the ROM run from RAM, which writes reach
/// under the ROMs.
#[test_case(0x00, 0xFF, [0x00, 0x00]; "N88-BASIC")]
#[test_case(0x00, 0xFE, [0x00, 0x44]; "4th ROM")]
#[test_case(0x04, 0xFE, [0x80, 0x80]; "N-BASIC")]
#[test_case(0x02, 0xFE, [0x12, 0x12]; "RAM")]
#[test_case(0x06, 0xFF, [0x12, 0x12]; "RAM in the mode of N-BASIC")]
fn lower_memory(mode: u8, fourth_rom: u8, expected: [u8; 2]) {
    #[rustfmt::skip]
    let instructions = [
        0x3E, 0x12,             // LD A, 0x12
        0x32, 0xFF, 0x5F,       // LD (0x5FFF), A
        0x32, 0x00, 0x60,       // LD (0x6000), A
        0x3E, fourth_rom, 0xD3, 0x71, // LD A, fourth_rom; OUT (0x71), A
        0x3E, mode, 0xD3, 0x31, // LD A, mode; OUT (0x31), A
        0x2A, 0xFF, 0x5F,       // LD HL, (0x5FFF)
        HALT,
    ];
    #[rustfmt::skip]
    let copy = [
        0x21, 0x0E, 0x00,       // LD HL, 14
        0x11, 0x00, 0xC0,       // LD DE, 0xC000
        0x01, instructions.len() as u8, 0x00, // LD BC, length
        0xED, 0xB0,             // LDIR
        0xC3, 0x00, 0xC0,       // JP 0xC000
    ];
    let mut machine = machine(&[&copy[..], &instructions].concat());
    run(&mut machine);
    let [high, low] = machine.cpu().registers[RegisterPairType::HL].to_be_bytes();
    assert_eq!(expected, [low, high]);
}

/// The window at 8000-83FF shows the page of the main RAM that port 70 selects, and that any write to port 78 moves
/// forward by 256 bytes. Both ports are repeated.
#[test_case(0x70, 0x78)]
#[test_case(0x76, 0x7F)]
fn window(page: u8, next_page: u8) {
    #[rustfmt::skip]
    let program = [
        &[0x3E, 0x12, 0x32, 0x34, 0xC0][..], // LD A, 0x12; LD (0xC034), A
        &[0x3E, 0x56, 0x32, 0x34, 0xC1], // LD A, 0x56; LD (0xC134), A
        &out(page, 0xC0),
        &[0x3A, 0x34, 0x80, 0x47], // LD A, (0x8034); LD B, A
        &out(next_page, 0x00),
        &[0xDB, page, 0x57], // IN A, (page); LD D, A
        &[0x3A, 0x34, 0x80, 0x4F, HALT], // LD A, (0x8034); LD C, A
    ]
    .concat();
    let mut machine = machine(&program);
    run(&mut machine);
    assert_eq!(0x1256, machine.cpu().registers[RegisterPairType::BC]);
    assert_eq!(0xC1, machine.cpu().registers[SingleRegisterType::D]);
}

/// Any write to ports 5C to 5E puts a plane of the graphics RAM at C000-FFFF, and port 5F brings the main RAM back.
/// The plane is read from any of these ports, with one bit for each.
#[test]
fn graphics_ram() {
    let mut program = vec![];
    for port in [0x5F, 0x5C, 0x5D, 0x5E] {
        program.extend([0xD3, port, 0x3E, port, 0x32, 0x00, 0xC0]); // OUT (port), A; LD A, port; LD (0xC000), A
    }
    for (index, port) in (0..).zip([0x5C, 0x5D, 0x5E, 0x5F]) {
        program.extend([0xD3, port]); // OUT (port), A
        program.extend(store(0x5C + index, 0xB000 + u16::from(index)));
        program.extend([0x3A, 0x00, 0xC0, 0x32, 0x10 + index, 0xB0]); // LD A, (0xC000); LD (0xB010 + index), A
    }
    program.push(HALT);
    let mut machine = machine(&program);
    run(&mut machine);
    assert_eq!([0xF9, 0xFA, 0xFC, 0xF8], [0, 1, 2, 3].map(|index| machine.peek(0xB000 + index)));
    assert_eq!([0x5C, 0x5D, 0x5E, 0x5F], [0, 1, 2, 3].map(|index| machine.peek(0xB010 + index)));
}

/// Keys pull a bit of their row down. The rows of the PC-8001 are followed by two others.
#[test_case(0x01, 0x7F; "row of the RETURN key")]
#[test_case(0x0A, 0x7F; "row of the CAPS key")]
#[test_case(0x0B, 0xFF; "other row")]
#[test_case(0x0C, 0xFF; "unused row")]
fn keyboard(port: u8, expected: u8) {
    let mut machine = machine(&[0xDB, port, HALT]); // IN A, (port)
    machine.keyboard().set_keys(&[(1, 7), (10, 7)]);
    assert_eq!(expected, run(&mut machine));
}

/// The DIP switches are at even and at odd addresses of 30-3F, where a switch that is on reads as 0.
#[test]
fn switches() {
    let switches = Switches { basic: Basic::N, is_half_duplex: true, ..Switches::default() };
    let configuration = Configuration { switches, ..Configuration::default() };
    for (port, expected) in
        [(0x30, 0b1111_0010), (0x31, 0b1101_0011), (0x3E, 0b1111_0010), (0x3F, 0b1101_0011)]
    {
        let mut machine = machine_with_configuration(
            &[0xDB, port, HALT],
            &[0; CHARACTER_ROM_SIZE],
            configuration,
        );
        assert_eq!(expected, run(&mut machine), "port {port:02X}");
    }
}

/// The printer is busy and the disk unit is absent when nothing is connected, and the last two bits are floating.
/// Bit 1 is clear at 24 kHz. Bit 5 is the vertical retrace, which depends on the time.
#[test_case(ScanRate::Khz15, 0b1100_1111)]
#[test_case(ScanRate::Khz24, 0b1100_1101)]
fn status(scan_rate: ScanRate, expected: u8) {
    let configuration = Configuration { scan_rate, ..Configuration::default() };
    for port in [0x40, 0x4F] {
        let mut machine = machine_with_configuration(
            &[0xDB, port, HALT],
            &[0; CHARACTER_ROM_SIZE],
            configuration,
        );
        assert_eq!(expected, run(&mut machine) & !0x20);
    }
}

/// The transmitter of the USART is empty, and its DSR input is active when nothing is connected.
#[test]
fn usart_status() {
    assert_eq!(0b1000_0101, run(&mut machine(&[0xDB, 0x21, HALT])));
}

/// Bit 5 of port 40 lets a tone of 2400 Hz reach the speaker.
#[test_case(0x20, 240; "on")]
#[test_case(0x00, 0; "off")]
fn speaker(control: u8, expected_periods: usize) {
    let mut machine = machine(&[&out(0x40, control)[..], &[HALT]].concat());
    run(&mut machine);
    machine.speaker().take_samples();
    let start = machine.elapsed_cycles();
    while machine.elapsed_cycles() - start < CPU_FREQUENCY / 10 {
        machine.step();
    }
    let samples = machine.speaker().take_samples();
    let periods = samples.windows(2).filter(|pair| pair[0] < 0.5 && pair[1] >= 0.5).count();
    assert_eq!(expected_periods, periods);
}

/// The calendar goes on from the time that it is given.
#[test]
fn calendar() {
    let mut machine = machine(&[HALT]);
    let time =
        Time { second: 0x59, minute: 0x59, hour: 0x23, date: 0x31, day_of_week: 4, month: 12 };
    machine.calendar().set_time(time);
    while 2 * machine.elapsed_cycles() < 3 * CPU_FREQUENCY {
        machine.step();
    }
    let expected = Time { second: 0, minute: 0, hour: 0, date: 1, day_of_week: 5, month: 1 };
    assert_eq!(expected, machine.calendar().time());
}

/// Returns a machine that counts the interrupts with the given vector at C100, while the display runs. It has reached
/// the loop in which it waits for them. Port E6 has the given value. The setup can also use a handler at 00C0, which
/// ignores an interrupt.
fn interrupt_machine(setup: &[u8], vector: u8, mask: u8) -> Pc8801 {
    let setup = [&display_program(FORMAT_25_ROWS)[..], setup].concat();
    let (mut program, idle) = interrupt_counter(&setup, vector, mask, 0xFF);
    program.resize(0xC0, 0);
    program.extend([0xF5]); // PUSH AF
    program.extend(out(0xE4, 0xFF));
    program.extend([0xF1, 0xFB, 0xED, 0x4D]); // POP AF; EI; RETI
    let mut machine = machine(&program);
    while machine.cpu().registers[RegisterPairType::PC] != idle {
        machine.step();
    }
    machine
}

/// The real-time interrupt comes 600 times a second with vector 04, and that of the vertical retrace 62 times with
/// vector 02. Each one has its own bit of port E6.
#[test_case(0x04, 0b001, 60..=60)]
#[test_case(0x04, 0b110, 0..=0)]
#[test_case(0x02, 0b010, 6..=7)]
#[test_case(0x02, 0b101, 0..=0)]
fn interrupts(vector: u8, mask: u8, expected: RangeInclusive<u8>) {
    #[rustfmt::skip]
    let setup = [
        0x21, 0xC0, 0x00,       // LD HL, 0x00C0
        0x22, 0x02, 0xC0,       // LD (0xC002), HL
        0x22, 0x04, 0xC0,       // LD (0xC004), HL
    ];
    let mut machine = interrupt_machine(&setup, vector, mask);
    let start = machine.elapsed_cycles();
    while machine.elapsed_cycles() - start < CPU_FREQUENCY / 10 {
        machine.step();
    }
    let count = machine.peek(0xC100);
    assert!(expected.contains(&count), "{count}");
}

/// The interrupt of the vertical retrace comes when it begins. The handler counts it within 100 clock cycles.
#[test]
fn vertical_retrace_interrupt() {
    let mut machine = interrupt_machine(&[], 0x02, 0b010);
    assert!(!machine.is_vertical_retrace());
    while !machine.is_vertical_retrace() {
        machine.step();
    }
    assert_eq!(0, machine.peek(0xC100));
    let start = machine.elapsed_cycles();
    while machine.peek(0xC100) == 0 {
        machine.step();
    }
    let delay = machine.elapsed_cycles() - start;
    assert!(delay < 100, "{delay}");
}

/// The start of the vertical retrace is missed while bit 1 of port E6 is clear, which also cancels it if the interrupt
/// controller has not accepted it yet. Here, port E4 keeps the controller from doing so until the end of the setup.
#[test_case(&[], &[], 1; "enabled")]
#[test_case(&out(0xE6, 0b000), &[], 0; "disabled before")]
#[test_case(&[], &out(0xE6, 0b000), 0; "disabled after")]
fn interrupt_mask_during_retrace(before: &[u8], after: &[u8], expected: u8) {
    #[rustfmt::skip]
    let setup = [
        &out(0xE6, 0b010)[..],
        before,
        &out(0xE4, 0x00),
        &[
            0xDB, 0x40, 0xE6, 0x20, // IN A, (0x40); AND 0x20
            0x20, 0xFA,             // JR NZ, -6
            0xDB, 0x40, 0xE6, 0x20, // IN A, (0x40); AND 0x20
            0x28, 0xFA,             // JR Z, -6
        ],
        after,
    ]
    .concat();
    // The program of the counter enables the interrupt again after the setup.
    let mut machine = interrupt_machine(&setup, 0x02, 0b010);
    for _ in 0..50 {
        machine.step();
    }
    assert!(machine.is_vertical_retrace());
    assert_eq!(expected, machine.peek(0xC100));
}

/// The reset button brings back the ROM of N88-BASIC, the main RAM and the first page of the window, and takes away the
/// 4th ROM.
#[test]
fn reset() {
    #[rustfmt::skip]
    let program = [
        &store(0x70, 0xB000)[..], &store(0x71, 0xB001), &store(0x5C, 0xB002),
        &[
            0x3A, 0x03, 0xB0,       // LD A, (0xB003)
            0x3C,                   // INC A
            0x32, 0x03, 0xB0,       // LD (0xB003), A
            0xFE, 0x02,             // CP 2
            0x20, 0x01,             // JR NZ, 1
            HALT,
        ],
        // The CPU goes on in the ROM of N-BASIC once port 31 selects it.
        &out(0x70, 0x12), &out(0x71, 0xFE), &out(0x5D, 0x00), &out(0x31, 0x04),
    ]
    .concat();
    let mut machine = machine(&program);
    let values = |machine: &Pc8801| [0, 1, 2, 3].map(|index| machine.peek(0xB000 + index));
    while machine.peek(0x0000) != 0x80 {
        machine.step();
    }
    assert_eq!([0x00, 0xFF, 0xF8, 1], values(&machine));

    machine.set_reset_button(true);
    machine.set_reset_button(false);
    (0..50).for_each(|_| machine.step());
    assert!(machine.cpu().pins.halt.get());
    assert_eq!([0x00, 0xFF, 0xF8, 2], values(&machine));
}
