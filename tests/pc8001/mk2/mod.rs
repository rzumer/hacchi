//! Tests of what the PC-8001mkII has in addition to the PC-8001.

mod graphics;
mod laserdisc;
mod sound_board;
pub mod sr;

use super::display::{dots, COLOR, COLUMNS_80, LEFT_80_COLUMNS, TOP};
use super::expansion::{interrupt_counter, interrupt_delay, read_ram_banks, BANK_SELECTIONS};
use super::n_basic::{boot_with_configuration, read_screen, run_frames, type_text};
use super::ports::{registers, run};
use super::*;
use hacchi::calendar::Time;
use hacchi::cpu::register::{RegisterPairType, SingleRegisterType};
use hacchi::disk_unit::{self, Pc8031};
use hacchi::pc8001::{
    Basic, Mk2Card, Mk2Configuration, RamCard, RamCardJumpers, SerialRate, KANJI_ROM_SIZE,
    MK2_SLOTS,
};
use hacchi::serial::SerialInputs;
use sr::MK2SR;
use test_case::test_case;

pub const MK2: Mk2Configuration =
    Mk2Configuration { basic: Basic::N80, has_memory_wait: false, cards: [None; MK2_SLOTS] };

fn mk2(program: &[u8]) -> Pc8001 {
    machine_with_configuration(program, &[0; CHARACTER_ROM_SIZE], MK2)
}

#[test]
fn general_purpose_connector() {
    use hacchi::pc8001::{GeneralPurposeInputs, GeneralPurposeOutputs};

    for (uip1, uip2, expected) in
        [(true, true, 0xFF), (true, false, 0x7F), (false, true, 0xBF), (false, false, 0x3F)]
    {
        for port in [0x30, 0x31, 0x3F] {
            let mut machine = mk2(&[0xDB, port, HALT]);
            machine.set_general_purpose_inputs(GeneralPurposeInputs { uip1, uip2, uint2: true });
            assert_eq!(expected, run(&mut machine));
        }
    }

    let mut machine = mk2(&[out(0x4F, 0x40), out(0x1F, 0x80), out(0x40, 0x80)].concat());
    for (uop1, uop2, uop3) in [(true, false, false), (true, false, true), (false, true, true)] {
        machine.step();
        machine.step();
        assert_eq!(
            Some(GeneralPurposeOutputs { uop1, uop2, uop3 }),
            machine.general_purpose_outputs()
        );
    }
    machine.set_reset_button(true);
    machine.set_reset_button(false);
    machine.step();
    assert_eq!(Some(GeneralPurposeOutputs::default()), machine.general_purpose_outputs());

    for other in [
        super::machine(&[HALT]),
        machine_with_configuration(&[HALT], &[0; CHARACTER_ROM_SIZE], sr::MK2SR),
    ] {
        assert_eq!(None, other.general_purpose_outputs());
    }
}

/// UINT2 shares INT2 at level 5. The three interrupt mask bits of port E6 do not affect it.
#[test]
fn general_purpose_interrupt() {
    use hacchi::pc8001::GeneralPurposeInputs;

    let (program, idle) = interrupt_counter(&[], 0x0A, 0, 0xFF);
    let mut machine = mk2(&program);
    for _ in 0..32 {
        machine.step();
    }
    assert_eq!(idle, machine.cpu().registers[RegisterPairType::PC]);
    assert_eq!(0, machine.peek(0xC100));
    for expected in [1, 2] {
        machine.set_general_purpose_inputs(GeneralPurposeInputs {
            uint2: false,
            ..Default::default()
        });
        // Release the line before the handler re-enables level 5 at port E4.
        for _ in 0..3 {
            machine.step();
        }
        machine.set_general_purpose_inputs(GeneralPurposeInputs::default());
        for _ in 0..32 {
            machine.step();
        }
        assert_eq!(expected, machine.peek(0xC100));
    }
}

/// Port 31 selects what is at 6000-7FFF: the ROM of the machine, the expansion ROM or RAM. Port E2 lets the RAM be read
/// and written separately, and has no effect while port 31 allows both.
#[test]
fn lower_memory() {
    /// Selects the given values of ports 31 and E2, writes a byte to 6000, and returns what it reads from there with
    /// other values of the ports.
    fn read_after_write(write: [u8; 2], read: [u8; 2], expansion_rom: &[u8]) -> u8 {
        let mut program = [0xF3, 0x31, 0x00, 0xE0].to_vec(); // DI; LD SP, 0xE000
        program.extend([0x21, 0x40, 0x00, 0x11, 0x00, 0xC0, 0xD5, 0x01, 0x40, 0x00, 0xED, 0xB0]);
        program.push(0xC9); // LD HL, 0x40; LD DE, 0xC000; PUSH DE; LD BC, 0x40; LDIR; RET
        program.resize(0x40, 0);
        program.extend([out(0x31, write[0]), out(0xE2, write[1])].concat());
        program.extend([0x3E, 0x5A, 0x32, 0x00, 0x60]); // LD A, 0x5A; LD (0x6000), A
        program.extend([out(0x31, read[0]), out(0xE2, read[1])].concat());
        program.extend([0x3A, 0x00, 0x60, HALT]); // LD A, (0x6000)

        let mut rom = [0; ROM_SIZE];
        rom[..program.len()].copy_from_slice(&program);
        let roms = [Some(&rom), None, None, Some(&[0x80; ROM_SIZE])];
        let mut machine = Pc8001::with_configuration(roms, &[0; CHARACTER_ROM_SIZE], MK2);
        machine.set_expansion_proms(expansion_rom);
        run(&mut machine)
    }

    let expansion_rom = &[0x3C; ROM_SIZE];
    #[rustfmt::skip]
    let cases = [
        ([0x00, 0x00], [0x01, 0x00], 0x80), // The ROM of the machine
        ([0x00, 0x00], [0x00, 0x00], 0x3C), // The expansion ROM
        ([0x01, 0x00], [0x01, 0x01], 0x00), // RAM that was not written
        ([0x01, 0x10], [0x01, 0x01], 0x5A), // RAM through port E2
        ([0x01, 0x10], [0x01, 0x10], 0x80), // RAM that is only written
        ([0x02, 0x00], [0x02, 0x00], 0x5A), // RAM through port 31
        ([0x02, 0x00], [0x00, 0x01], 0x5A), // The same RAM
    ];
    for (write, read, expected) in cases {
        let value = read_after_write(write, read, expansion_rom);
        assert_eq!(expected, value, "write {write:02X?}, read {read:02X?}");
    }
    assert_eq!(0xFF, read_after_write([0x00, 0x00], [0x00, 0x00], &[]));
}

/// A reset clears ports 31, E2 and E6, except that the RAM at 0000-7FFF can be written, and selects the main RAM. Port
/// E2 gives its bits back inverted.
#[test]
fn reset() {
    const MARKER: u8 = 0x5A;
    const HANDLER: usize = 0x38;
    const BEFORE_RESET: u16 = 0x0100;
    const AFTER_RESET: u16 = 0x0080;
    #[rustfmt::skip]
    let mut program = [
        0x31, 0x00, 0xFF,       // LD SP, 0xFF00
        0xAF,                   // XOR A
        0x32, 0x04, 0xC0,       // LD (0xC004), A
        0x3A, 0x00, 0xC0,       // LD A, (0xC000)
        0xFE, MARKER,           // CP MARKER
        0xCA, AFTER_RESET as u8, 0x00, // JP Z, AFTER_RESET
        0xC3, 0x00, (BEFORE_RESET >> 8) as u8, // JP BEFORE_RESET
    ]
    .to_vec();
    program.resize(HANDLER, 0);
    program.extend([0x32, 0x04, 0xC0, HALT]); // LD (0xC004), A

    program.resize(usize::from(AFTER_RESET), 0);
    #[rustfmt::skip]
    let read = [
        0x3A, 0x00, 0x80,       // LD A, (0x8000)
        0x32, 0x01, 0xC0,       // LD (0xC001), A
        0xDB, 0xE2,             // IN A, (0xE2)
        0x32, 0x02, 0xC0,       // LD (0xC002), A
        0x3A, 0x00, 0x60,       // LD A, (0x6000)
        0x32, 0x03, 0xC0,       // LD (0xC003), A
    ];
    let wait_for_interrupt = [0x3E, 0xFF, 0xD3, 0xE4, 0xED, 0x56, 0xFB, 0x18, 0xFE]; // OUT (0xE4), 0xFF; IM 1; EI; JR $
    program.extend(read);
    program.extend(wait_for_interrupt);

    // Before the reset, the ports have other values, a byte of graphics is displayed, and an interrupt comes.
    program.resize(usize::from(BEFORE_RESET), 0);
    program.extend(display_program(FORMAT_25_ROWS));
    program.extend([out(0x30, COLUMNS_80 | COLOR), out(0x40, 0x08), out(0xE2, 0x00)].concat());
    program.extend([out(0x5C, 0x00), out(0x31, 0b1100_1101), out(0xE6, 0b010)].concat());
    program.extend([0x3E, 0x34, 0x32, 0x00, 0x80]); // LD A, 0x34; LD (0x8000), A
    program.extend([0x3E, MARKER, 0x32, 0x00, 0xC0]); // LD A, MARKER; LD (0xC000), A
    program.extend(read);
    program.extend(wait_for_interrupt);

    let mut rom = [0; ROM_SIZE];
    rom[..program.len()].copy_from_slice(&program);
    let roms = [Some(&rom), None, None, Some(&[0x80; ROM_SIZE])];
    let mut machine = Pc8001::with_configuration(roms, &[0; CHARACTER_ROM_SIZE], MK2);
    let results = |machine: &mut Pc8001| -> ([u8; 4], String) {
        for _ in 0..20 {
            machine.run_frame();
        }
        let bytes = std::array::from_fn(|i| machine.peek(0xC001 + i as u16));
        (bytes, dots(machine, LEFT_80_COLUMNS, TOP, 8))
    };
    assert_eq!(([0x34, 0xFF, 0x80, 0xFF], "..66.6..".into()), results(&mut machine));
    machine.set_reset_button(true);
    machine.set_reset_button(false);
    assert_eq!(([0x00, 0xEF, 0xFF, 0x00], "........".into()), results(&mut machine));
}

/// A PC-8801-02 replaces the RAM at 0000-7FFF while port E3 selects it, and a PC-8012-02 in bank 1 is apart from both.
/// Port E2 gives the state of all of them. The cards are written while they cannot be read, so the RAM of the machine
/// receives all of these writes as well.
#[test_case(0; "card 0")]
#[test_case(1; "card 1")]
fn ram_cards(number: u8) {
    let small_card = RamCard::Pc8012_02(RamCardJumpers::bank(1));
    let cards = [RamCard::Pc8801_02 { number }, small_card].map(|card| Some(Mk2Card::Ram(card)));
    let results = read_ram_banks(Mk2Configuration { cards, ..MK2 });
    // A reset selects card 0.
    assert_eq!([0xEF, if number == 0 { 0xF0 } else { 0xFF }], results[..2]);
    let last = BANK_SELECTIONS[BANK_SELECTIONS.len() - 1];
    let expected = BANK_SELECTIONS.map(|selection| {
        if selection / 4 == number {
            [selection, 0xF0 | selection]
        } else {
            [last, 0xFF]
        }
    });
    assert_eq!(expected.as_flattened(), &results[2..20]);
    assert_eq!([0xFE, 0xED, 0x5A], results[20..]);
}

/// A card that can be read replaces the RAM of the machine for reads and writes, even while port 31 selects the latter.
#[test]
fn ram_card_priority() {
    let mut program = [0x21, 0x40, 0x00, 0x11, 0x00, 0xC0, 0xD5].to_vec(); // LD HL, 0x40; LD DE, 0xC000; PUSH DE
    program.extend([0x01, 0x40, 0x00, 0xED, 0xB0, 0xC9]); // LD BC, 0x40; LDIR; RET
    program.resize(0x40, 0);
    program.extend(out(0x31, 0x02));
    program.extend([0x3E, 0x34, 0x32, 0x00, 0x10]); // LD A, 0x34; LD (0x1000), A
    program.extend(out(0xE2, 0x22));
    program.extend([0x3E, 0x5A, 0x32, 0x00, 0x10]); // LD A, 0x5A; LD (0x1000), A
    program.extend([0xAF, 0x3A, 0x00, 0x10, 0x47]); // XOR A; LD A, (0x1000); LD B, A
    program.extend(out(0xE2, 0x00));
    program.extend([0x3A, 0x00, 0x10, HALT]); // LD A, (0x1000)

    let cards = [Some(Mk2Card::Ram(RamCard::Pc8012_02(RamCardJumpers::bank(1)))), None];
    let configuration = Mk2Configuration { cards, ..MK2 };
    let mut machine = machine_with_configuration(&program, &[0; CHARACTER_ROM_SIZE], configuration);
    assert_eq!(0x34, run(&mut machine));
    assert_eq!(0x5A, machine.cpu().registers[SingleRegisterType::B]);
}

/// The kanji ROM gives the two bytes of a word through ports E9 and E8 between the writes to ports EA and EB. Nothing
/// answers on these ports otherwise, nor without the board.
#[test]
fn kanji_rom() {
    let mut program = [out(0xEB, 0x00), out(0xE8, 0x34), out(0xE9, 0x92)].concat();
    // LD HL, 0xC000
    program.extend([0x21, 0x00, 0xC0]);
    // IN A, (0xE9); LD (HL), A; INC HL; IN A, (0xE8); LD (HL), A; INC HL
    let read = [0xDB, 0xE9, 0x77, 0x23, 0xDB, 0xE8, 0x77, 0x23];
    program.extend(read);
    program.extend(out(0xEA, 0x00));
    program.extend(read);
    program.extend(out(0xEB, 0x00));
    program.extend(read);
    program.push(HALT);

    let mut contents = Box::new([0; KANJI_ROM_SIZE]);
    contents[2 * 0x9234..][..2].copy_from_slice(&[0x5A, 0x3C]);
    for (has_board, word) in [(true, [0x5A, 0x3C]), (false, [0xFF, 0xFF])] {
        let mut machine = mk2(&program);
        if has_board {
            machine.connect_kanji_rom(&contents);
        }
        run_until_halt(&mut machine);
        let values: [u8; 6] = std::array::from_fn(|i| machine.peek(0xC000 + i as u16));
        assert_eq!([0xFF, 0xFF, word[0], word[1], 0xFF, 0xFF], values);
    }
}

/// Ports 5C and 5F choose the RAM at 8000-BFFF, and do not reach the CRT controller, whose ports they are on the
/// PC-8001.
#[test]
fn graphics_ram() {
    #[rustfmt::skip]
    let program = [
        0x21, 0xFF, 0xBF,       // LD HL, 0xBFFF
        0x36, 0x12,             // LD (HL), 0x12
        0xD3, 0x5C,             // OUT (0x5C), A
        0x36, 0x34,             // LD (HL), 0x34
        0x23,                   // INC HL
        0x36, 0x56,             // LD (HL), 0x56
        0x2B,                   // DEC HL
        0xD3, 0x5F,             // OUT (0x5F), A
        0x46,                   // LD B, (HL)
        0xD3, 0x5C,             // OUT (0x5C), A
        0x4E,                   // LD C, (HL)
        HALT,
    ];
    let mut machine = mk2(&program);
    run_until_halt(&mut machine);
    assert_eq!(0x1234, machine.cpu().registers[RegisterPairType::BC]);
    assert_eq!(0x56, machine.peek(0xC000));
}

/// Only opcode fetches have a WAIT state, whether from ROM or from RAM, unless the memory wait is on. It then adds one
/// to the other reads from memory. Each instruction is given with its duration without WAIT states and with its number
/// of WAIT states in each case.
#[test_case(&[0x3E, 0x00], 7, [1, 2]; "LD A, n")]
#[test_case(&[0x3A, 0x00, 0x00], 13, [1, 4]; "LD A, (nn) from ROM")]
#[test_case(&[0x3A, 0x00, 0xC0], 13, [1, 4]; "LD A, (nn) from RAM")]
#[test_case(&[0x32, 0x00, 0xC0], 13, [1, 3]; "LD (nn), A")]
#[test_case(&[0xDB, 0x00], 11, [1, 2]; "IN A, (n)")]
fn wait_states(instruction: &[u8], duration: u64, wait_states: [u64; 2]) {
    for (has_memory_wait, wait_states) in [false, true].into_iter().zip(wait_states) {
        let configuration = Mk2Configuration { has_memory_wait, ..MK2 };
        let mut machine =
            machine_with_configuration(instruction, &[0; CHARACTER_ROM_SIZE], configuration);
        let start = machine.elapsed_cycles();
        machine.step();
        assert_eq!(duration + wait_states, machine.elapsed_cycles() - start);
    }
}

/// DIP switch 8 is on for N-BASIC, which clears bit 0 of port 30. The other bits are those of switches that are off and
/// of inputs without a connection.
#[test_case(Basic::N80, 0xFF)]
#[test_case(Basic::N, 0xFE)]
fn switches(basic: Basic, expected: u8) {
    let configuration = Mk2Configuration { basic, ..MK2 };
    let mut machine =
        machine_with_configuration(&[0xDB, 0x30, HALT], &[0; CHARACTER_ROM_SIZE], configuration);
    assert_eq!(expected, run(&mut machine));
}

/// The DIP switches are read from any of ports 30-3F, whereas the CRT controller only answers at 50-57.
#[test_case(0x31, 0xFE)]
#[test_case(0x3F, 0xFE)]
#[test_case(0x57, 0x00; "status of the CRT controller")]
#[test_case(0x59, 0xFF)]
fn repeated_ports_for_reads(port: u8, expected: u8) {
    let configuration = Mk2Configuration { basic: Basic::N, ..MK2 };
    let mut machine =
        machine_with_configuration(&[0xDB, port, HALT], &[0; CHARACTER_ROM_SIZE], configuration);
    assert_eq!(expected, run(&mut machine));
}

/// Port 30, whose bit 3 starts the motor of the tape, is repeated at even addresses for writes.
#[test_case(0x33, false)]
#[test_case(0x3E, true)]
#[test_case(0x3F, false)]
fn repeated_ports_for_writes(port: u8, expected: bool) {
    let mut machine = mk2(&[&out(port, 0x08)[..], &[HALT]].concat());
    run_until_halt(&mut machine);
    assert_eq!(expected, machine.is_tape_motor_on());
}

/// The disk unit grounds EXTON on its connector, which clears bit 3 of port 40, unlike the expansion units of the
/// PC-8001, which do it themselves.
#[test]
fn disk_unit_detection() {
    let program = [0xDB, 0x40, HALT];
    assert_eq!(0b1100_1111, run(&mut mk2(&program)));

    let mut machine = mk2(&program);
    let disk_unit = Pc8031::new(&[0; 0x800], disk_unit::Model::default(), false);
    assert!(machine.connect_disk_unit(disk_unit).is_ok());
    assert_eq!(0b1100_0111, run(&mut machine));
}

/// Returns the number of interrupts with the given vector in a tenth of a second, while the display runs, given the
/// value of port E6. Their handler then writes `status` to port E4. The configuration is that of a PC-8001mkII or of
/// a PC-8001mkIISR.
fn count_interrupts(configuration: impl Into<Model>, vector: u8, mask: u8, status: u8) -> u8 {
    let mut setup = display_program(FORMAT_25_ROWS);
    // The USART receives the byte that it sends, and nothing reads it.
    setup.extend([out(0x30, 0x20), out(0x21, 0x4E), out(0x21, 0x37), out(0x20, 0x5A)].concat());
    let (program, idle) = interrupt_counter(&setup, vector, mask, status);
    let mut machine = machine_with_configuration(&program, &[0; CHARACTER_ROM_SIZE], configuration);
    while machine.cpu().registers[RegisterPairType::PC] != idle {
        machine.step();
    }
    let start = machine.elapsed_cycles();
    while machine.elapsed_cycles() - start < CPU_FREQUENCY / 10 {
        machine.step();
        let outputs = machine.serial_outputs();
        machine.set_serial_inputs(SerialInputs { rxd: outputs.txd, ..SerialInputs::default() });
    }
    machine.peek(0xC100)
}

/// The real-time interrupt comes 600 times a second with vector 04, and that of the vertical retrace 62 times with
/// vector 02. Each one has its own bit of port E6.
#[test]
fn interrupts() {
    assert_eq!(60, count_interrupts(MK2, 0x04, 0b001, 0xFF));
    assert_eq!(6, count_interrupts(MK2, 0x02, 0b010, 0xFF));
    assert_eq!(0, count_interrupts(MK2, 0x04, 0b000, 0xFF));
}

/// The real-time interrupt comes from the last output of the divider of the serial clocks, which rises when the others
/// go back to 0. Here, the previous output is the clock of the USART, which sends alternating bits, each from a falling
/// edge of this clock. The interrupt therefore comes at the beginning of every other bit. The CPU takes it at the end
/// of the current instruction or of the next one, and reaches the handler 19 clock cycles later.
#[test_case(MK2; "PC-8001mkII")]
#[test_case(MK2SR; "PC-8001mkIISR")]
fn real_time_interrupt_phase(configuration: impl Into<Model>) {
    // Each bit lasts for a period of the clock. The start bit, those of the byte and the stop bit alternate.
    let setup = [out(0x30, 0x20), out(0x21, 0x4D), out(0x21, 0x01), out(0x20, 0x55)].concat();
    let (program, idle) = interrupt_counter(&setup, 0x04, 0b001, 0xFF);
    let mut machine = machine_with_configuration(&program, &[0; CHARACTER_ROM_SIZE], configuration);
    machine.set_serial_rate(SerialRate::Baud75);

    for _ in 0..4 {
        let delay = interrupt_delay(&mut machine, idle, |machine| machine.serial_outputs().txd);
        assert!((19..=32).contains(&delay), "{delay}");
    }
}

/// A byte that the USART has received asks for an interrupt with vector 00 until it is read. Its handler stops its
/// level and those below, so that it is only taken once.
#[test]
fn serial_interrupt() {
    assert_eq!(1, count_interrupts(MK2, 0x00, 0b100, 0x00));
}

/// The interrupt of the vertical retrace comes when it begins.
#[test]
fn vertical_retrace_interrupt() {
    let (program, _) = interrupt_counter(&display_program(FORMAT_25_ROWS), 0x02, 0b010, 0xFF);
    let mut machine = mk2(&program);
    while machine.peek(0xC100) == 0 {
        machine.step();
    }
    assert!(machine.is_vertical_retrace());
}

/// The interrupt of the vertical retrace is taken if port E6 disables it after its beginning, when the controller has
/// already latched the request, but not if this port only enables it then.
#[test_case(0b010, 0b000, 1; "disabled")]
#[test_case(0b000, 0b010, 0; "enabled")]
fn interrupt_mask_during_retrace(before: u8, after: u8, expected: u8) {
    let mut setup = display_program(FORMAT_25_ROWS);
    setup.extend([out(0xE4, 0xFF), out(0xE6, before)].concat());
    #[rustfmt::skip]
    setup.extend([
        0xDB, 0x40, 0xE6, 0x20, // IN A, (0x40); AND 0x20
        0x20, 0xFA,             // JR NZ, -6
        0xDB, 0x40, 0xE6, 0x20, // IN A, (0x40); AND 0x20
        0x28, 0xFA,             // JR Z, -6
    ]);
    let (program, idle) = interrupt_counter(&setup, 0x02, after, 0xFF);
    let mut machine = mk2(&program);
    while machine.cpu().registers[RegisterPairType::PC] != idle {
        machine.step();
    }
    for _ in 0..50 {
        machine.step();
    }
    assert!(machine.is_vertical_retrace());
    assert_eq!(expected, machine.peek(0xC100));
}

/// The calendar goes on from the time that it is given. Its battery keeps it out of the test mode, which it would
/// otherwise be in until a program ends it, and where its fields count faster.
#[test]
fn calendar() {
    let mut machine = mk2(&[HALT]);
    let time =
        Time { second: 0x59, minute: 0x59, hour: 0x23, date: 0x31, day_of_week: 4, month: 12 };
    machine.calendar().set_time(time);
    while 2 * machine.elapsed_cycles() < 3 * CPU_FREQUENCY {
        machine.step();
    }
    let expected = Time { second: 0, minute: 0, hour: 0, date: 1, day_of_week: 5, month: 1 };
    assert_eq!(expected, machine.calendar().time());
}

/// The machine starts with N80-BASIC or with N-BASIC (User's Manual, p. 3-4).
#[test_case(Basic::N80, "NEC N-80 BASIC Ver 1.0"; "N80-BASIC")]
#[test_case(Basic::N, "NEC PC-8001 BASIC Ver 1.3"; "N-BASIC")]
#[ignore]
fn basic(basic: Basic, title: &str) {
    let configuration = Mk2Configuration { basic, ..MK2 };
    let mut machine = boot_with_configuration(&[0; CHARACTER_ROM_SIZE], configuration);
    let time = Time { second: 0, minute: 0x34, hour: 0x12, date: 0x24, day_of_week: 4, month: 12 };
    machine.calendar().set_time(time);
    type_text(&mut machine, "?6*7\n?TIME$\n");
    let screen = read_screen(&machine);
    assert!(screen.contains(title), "unexpected screen:\n{screen}");
    assert!(screen.lines().any(|line| line.trim() == "42"), "unexpected screen:\n{screen}");
    assert!(screen.contains("12:34:0"), "unexpected screen:\n{screen}");
}

/// Presses the given keys one after the other while a program loops on `INKEY$`, and returns the codes that it gets.
pub fn read_codes(
    configuration: impl Into<Model>,
    keys: &[(usize, usize)],
    press: impl Fn(&mut Pc8001, &[(usize, usize)]),
) -> Vec<u8> {
    const CODES: u16 = 50_000;
    let mut machine = boot_with_configuration(&[0; CHARACTER_ROM_SIZE], configuration);
    let program = format!(
        "1 n={CODES}\n2 a$=inkey$:if len(a$)=0 then 2\n3 poke n,asc(a$):n=n+1:goto 2\nrun\n"
    );
    type_text(&mut machine, &program);
    for key in keys {
        for (keys, frames) in [(&[*key][..], 5), (&[], 4)] {
            press(&mut machine, keys);
            run_frames(&mut machine, frames);
        }
    }
    (CODES..).map(|address| machine.peek(address)).take_while(|code| *code != 0).collect()
}

/// `INKEY$` reads the row of CTRL before that of I. A loop on it never gets I from TAB, even if the key is pressed
/// between both reads.
#[test_case(MK2; "PC-8001mkII")]
#[test_case(MK2SR; "PC-8001mkIISR")]
#[ignore]
fn tab_key(configuration: impl Into<Model>) {
    let press = |machine: &mut Pc8001, keys: &[_]| machine.keyboard().set_keys(keys);
    assert_eq!(vec![0x09; 60], read_codes(configuration, &[Keyboard::TAB; 60], press));
}
