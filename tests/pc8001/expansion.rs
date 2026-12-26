//! Tests of the units on the expansion bus and of their cards.

use super::ports::{link_program, registers, run, run_link};
use super::*;
use hacchi::cpu::register::{RegisterPairType, SingleRegisterType};
use hacchi::pc8001::{
    ExpansionUnit, ParallelInputs, ParallelOutputs, Pc8011, Pc8011ResetMode, RamCard,
    RamCardJumpers, SerialRate, PC8012_SLOTS, PC8013_SLOTS, PROM_SIZE,
};
use hacchi::serial::SerialInputs;
use test_case::test_case;

/// Runs a program on a machine with a PC-8033, and returns the value of the A register.
fn run_with_pc8033(program: &[u8]) -> u8 {
    run(&mut machine_with_expansion(program, Expansion::Pc8033))
}

/// The PC-8033 activates EXTON, which clears bit 3 of port 40.
#[test]
fn pc8033_exton() {
    assert_eq!(0b1100_0111, run_with_pc8033(&[0xDB, 0x40, HALT]));
}

/// The 8255 of the PC-8033 is at ports FC to FF, in the mode that N-BASIC sets: port B is an output, which reads back
/// its latch, and port A an input, which reads high without a disk unit. Only the lower byte of the address is decoded.
#[test_case(0xFD, 0x5A; "port B")]
#[test_case(0xFC, 0xFF; "port A")]
fn pc8033_ports(port: u8, expected: u8) {
    #[rustfmt::skip]
    let program = [
        0x3E, 0x91,             // LD A, 0x91
        0xD3, 0xFF,             // OUT (0xFF), A
        0x3E, 0x5A,             // LD A, 0x5A
        0xD3, 0xFD,             // OUT (0xFD), A
        0x01, port, 0x12,       // LD BC, 0x1200 + port
        0xED, 0x78,             // IN A, (C)
        HALT,
    ];
    assert_eq!(expected, run_with_pc8033(&program));
}

/// Without an expansion unit, nothing answers at ports FC to FF.
#[test]
fn no_expansion_ports() {
    let program = [0x3E, 0x91, 0xD3, 0xFF, 0x3E, 0x5A, 0xD3, 0xFD, 0xDB, 0xFD, HALT];
    assert_eq!(0xFF, run(&mut machine(&program)));
}

/// A PC-8012-02 takes the writes to 0000-7FFF after a reset, and answers the reads once port E2 selects its bank. Port
/// E2 then reads 0 on the bit of this bank. A program that copies itself into the card keeps running when the card
/// replaces the ROM.
#[test]
fn pc8012_ram_card() {
    #[rustfmt::skip]
    let program = [
        0x21, 0x00, 0x00, // LD HL, 0x0000
        0x11, 0x00, 0x00, // LD DE, 0x0000
        0x01, 0x40, 0x00, // LD BC, 0x0040
        0xED, 0xB0,       // LDIR
        0x3E, 0x5A,       // LD A, 0x5A
        0x32, 0x00, 0x10, // LD (0x1000), A
        0x3E, 0x11,       // LD A, 0x11
        0xD3, 0xE2,       // OUT (0xE2), A
        0x3A, 0x00, 0x10, // LD A, (0x1000)
        0x47,             // LD B, A
        0xDB, 0xE2,       // IN A, (0xE2)
        0x4F,             // LD C, A
        0x3E, 0x10,       // LD A, 0x10
        0xD3, 0xE2,       // OUT (0xE2), A
        0x3A, 0x00, 0x10, // LD A, (0x1000)
        HALT,
    ];
    let mut ram_cards = [None; PC8012_SLOTS];
    ram_cards[0] = Some(RamCard::Pc8012_02(RamCardJumpers::bank(0)));
    let mut machine = machine_with_expansion(&program, Expansion::Pc8012 { ram_cards });
    run_until_halt(&mut machine);
    assert_eq!([0x00, 0x5A, 0xFE], registers(&machine));
}

/// Returns a program that copies the given instructions to C000 and runs them there, so that they can change what is
/// below 8000.
fn program_in_ram(instructions: &[u8]) -> Vec<u8> {
    #[rustfmt::skip]
    let mut program = vec![
        0x21, 0x0E, 0x00,       // LD HL, 0x000E
        0x11, 0x00, 0xC0,       // LD DE, 0xC000
        0x01, 0x00, 0x01,       // LD BC, 0x0100
        0xED, 0xB0,             // LDIR
        0xC3, 0x00, 0xC0,       // JP 0xC000
    ];
    program.extend(instructions);
    program
}

/// The jumpers of a PC-8012-02 can select different banks for reads and for writes. Port E2 reads 0 on the bit of the
/// first one.
#[test]
fn pc8012_02_jumpers() {
    #[rustfmt::skip]
    let instructions = [
        &out(0xE2, 0x40)[..],
        &[0x32, 0x00, 0x10],    // LD (0x1000), A
        &out(0xE2, 0x20),
        &[0x32, 0x00, 0x10],    // LD (0x1000), A
        &out(0xE2, 0x02),
        &[
            0x3A, 0x00, 0x10,   // LD A, (0x1000)
            0x47,               // LD B, A
            0xDB, 0xE2,         // IN A, (0xE2)
            HALT,
        ],
    ].concat();
    let mut ram_cards = [None; PC8012_SLOTS];
    ram_cards[0] = Some(RamCard::Pc8012_02(RamCardJumpers { read_bank: 1, write_bank: 2 }));
    let mut machine =
        machine_with_expansion(&program_in_ram(&instructions), Expansion::Pc8012 { ram_cards });
    run_until_halt(&mut machine);
    assert_eq!([0xFD, 0x40], registers(&machine)[..2]);
}

/// The values of port E3 that select each bank of PC-8801-02 cards 0 and 2, then a card that is not there.
pub const BANK_SELECTIONS: [u8; 9] = [0x00, 0x01, 0x02, 0x03, 0x08, 0x09, 0x0A, 0x0B, 0x04];

/// Writes to the banks of RAM at 0000-7FFF, and returns what is read back after each of these steps:
/// - Ports E2 and E3 after a reset, which lets the banks be written.
/// - Each of [`BANK_SELECTIONS`], which is written to the bank that it selects, followed by port E3.
/// - Port E2 while the last of them can be read.
/// - Port E2 while bank 1 can be read and the first of them written, and the contents of bank 1, which are 5A.
pub fn read_ram_banks(configuration: impl Into<Model>) -> Vec<u8> {
    let mut program = vec![0x21, 0x00, 0xD0]; // LD HL, 0xD000
    let read_port = |port: u8| [0xDB, port, 0x77, 0x23]; // IN A, (port); LD (HL), A; INC HL
    let read_variable = [0x3A, 0x00, 0x10, 0x77, 0x23]; // LD A, (0x1000); LD (HL), A; INC HL
    let write_variable = [0x32, 0x00, 0x10]; // LD (0x1000), A
    program.extend([read_port(0xE2), read_port(0xE3), out(0xE2, 0x10)].concat());
    for selection in BANK_SELECTIONS {
        program.extend(out(0xE3, selection));
        program.extend(write_variable);
    }
    program.extend(out(0xE2, 0x20));
    program.extend([0x3E, 0x5A]); // LD A, 0x5A
    program.extend(write_variable);
    program.extend(out(0xE2, 0x01));
    for selection in BANK_SELECTIONS {
        program.extend(out(0xE3, selection));
        program.extend(read_variable);
        program.extend(read_port(0xE3));
    }
    program.extend([read_port(0xE2), out(0xE3, 0x00), out(0xE2, 0x12), read_port(0xE2)].concat());
    program.extend(read_variable);
    program.push(HALT);

    let program = program_in_ram(&program);
    let mut machine = machine_with_configuration(&program, &[0; CHARACTER_ROM_SIZE], configuration);
    // The second time, the ports have other values before the reset.
    for _ in 0..2 {
        machine.set_reset_button(true);
        machine.set_reset_button(false);
        machine.step();
        run_until_halt(&mut machine);
    }
    (0xD000..0xD017).map(|address| machine.peek(address)).collect()
}

/// A PC-8801-02 has 4 banks. Port E3 selects one, along with the number of the card, and port E2 lets it be read and
/// written. A PC-8012-02 in bank 1 keeps its contents apart, and port E2 gives its state and that of the selected card.
/// When port E3 selects a card that is not there, the ROM is read, which holds 00, and port E3 gives FF.
#[test]
fn pc8801_02_ram_card() {
    let mut ram_cards = [None; PC8012_SLOTS];
    ram_cards[0] = Some(RamCard::Pc8801_02 { number: 0 });
    ram_cards[1] = Some(RamCard::Pc8801_02 { number: 2 });
    ram_cards[2] = Some(RamCard::Pc8012_02(RamCardJumpers::bank(1)));
    let results = read_ram_banks(Configuration {
        expansion: Some(Expansion::Pc8012 { ram_cards }),
        ..Configuration::default()
    });
    assert_eq!([0xEF, 0xF0], results[..2]);
    let mut expected = BANK_SELECTIONS.map(|selection| [selection, 0xF0 | selection]);
    expected[8] = [0x00, 0xFF];
    assert_eq!(expected.as_flattened(), &results[2..20]);
    assert_eq!([0xFF, 0xED, 0x5A], results[20..]);
}

/// The RAM of a PC-8011 takes the writes to 0000-7FFF in every mode, and replaces the ROM in mode 2, which an OUT to
/// port E2 selects. A program that copies itself into it keeps running when it replaces the ROM.
#[test]
fn pc8011_memory_modes() {
    #[rustfmt::skip]
    let program = [
        0x21, 0x00, 0x00, // LD HL, 0x0000
        0x11, 0x00, 0x00, // LD DE, 0x0000
        0x01, 0x40, 0x00, // LD BC, 0x0040
        0xED, 0xB0,       // LDIR
        0x3E, 0x5A,       // LD A, 0x5A
        0x32, 0x00, 0x10, // LD (0x1000), A
        0xD3, 0xE2,       // OUT (0xE2), A
        0x3A, 0x00, 0x10, // LD A, (0x1000)
        0x47,             // LD B, A
        0xD3, 0xE0,       // OUT (0xE0), A
        0x3A, 0x00, 0x10, // LD A, (0x1000)
        HALT,
    ];
    let expansion = Expansion::Pc8011 { reset_mode: Pc8011ResetMode::default(), memory_packs: 2 };
    let mut machine = machine_with_expansion(&program, expansion);
    run_until_halt(&mut machine);
    assert_eq!([0x00, 0x5A], registers(&machine)[..2]);
}

/// The PROMs of a PC-8011 are at 0000-1FFF in mode 1, in the place of the first ROM, and at 6000-7FFF in mode 3, which
/// an OUT to port E3 selects. The sockets that are empty leave the bus floating.
#[test]
fn pc8011_proms() {
    #[rustfmt::skip]
    let program = program_in_ram(&[
        0xD3, 0xE3,       // OUT (0xE3), A
        0x3A, 0x00, 0x60, // LD A, (0x6000)
        0x47,             // LD B, A
        0x3A, 0x00, 0x68, // LD A, (0x6800)
        0x4F,             // LD C, A
        0xD3, 0xE0,       // OUT (0xE0), A
        0x3A, 0x00, 0x60, // LD A, (0x6000)
        HALT,
    ]);
    let mut prom = [0; 0x800];
    prom[..program.len()].copy_from_slice(&program);
    let expansion = Expansion::Pc8011 { reset_mode: Pc8011ResetMode::Mode1, memory_packs: 0 };
    let configuration = Configuration { expansion: Some(expansion), ..Configuration::default() };
    let rom = [0x5A; ROM_SIZE];
    let mut machine = Pc8001::with_configuration(
        [None, None, None, Some(&rom)],
        &[0; CHARACTER_ROM_SIZE],
        configuration,
    );
    machine.set_expansion_proms(&prom);
    run_until_halt(&mut machine);
    assert_eq!([0x5A, program[0], 0xFF], registers(&machine));
}

/// A program for the PROM of an expansion unit, which loads A5 into A.
const PROM: [u8; 3] = [0x3E, 0xA5, HALT];

/// Runs the machine with the given PROM in an expansion unit, and with a program that loads 5A into A in the first ROM
/// of the PC-8001. Returns the value in A after power-on, which has to be the same after a reset.
fn run_after_reset(expansion: Expansion, prom: &[u8]) -> u8 {
    let mut rom = [0; ROM_SIZE];
    rom[..3].copy_from_slice(&[0x3E, 0x5A, HALT]);

    let configuration = Configuration { expansion: Some(expansion), ..Configuration::default() };
    let roms = [Some(&rom), None, None, None];
    let mut machine = Pc8001::with_configuration(roms, &[0; CHARACTER_ROM_SIZE], configuration);
    machine.set_expansion_proms(prom);
    run_until_halt(&mut machine);
    let value = machine.cpu().registers[SingleRegisterType::A];

    for is_pressed in [true, false] {
        machine.set_reset_button(is_pressed);
        machine.step();
    }
    run_until_halt(&mut machine);
    assert_eq!(value, machine.cpu().registers[SingleRegisterType::A]);
    value
}

/// Power-on and a reset give a PC-8011 the memory mode that it is set to.
#[test]
fn pc8011_reset_modes() {
    let modes = [
        (Pc8011ResetMode::Mode0, 0x5A),
        (Pc8011ResetMode::Mode1, 0xA5),
        (Pc8011ResetMode::Mode3, 0x5A),
    ];
    for (reset_mode, expected) in modes {
        let expansion = Expansion::Pc8011 { reset_mode, memory_packs: 0 };
        assert_eq!(expected, run_after_reset(expansion, &PROM));
    }
}

/// Power-on and a reset enable the PROM of a PC-8012 or of a PC-8013 if it has one.
#[test]
fn pc8012_prom_after_reset() {
    let pc8012 = Expansion::Pc8012 { ram_cards: [None; PC8012_SLOTS] };
    let pc8013 =
        Expansion::Pc8013 { ram_card: RamCardJumpers::bank(0), ram_cards: [None; PC8013_SLOTS] };
    for expansion in [pc8012, pc8013] {
        assert_eq!(0xA5, run_after_reset(expansion, &PROM));
        assert_eq!(0x5A, run_after_reset(expansion, &[]));
    }
}

/// A PC-8011 with a single memory pack has RAM at 0000-3FFF, and nothing at 4000-7FFF.
#[test]
fn pc8011_memory_packs() {
    #[rustfmt::skip]
    let program = [
        0x21, 0x00, 0x00, // LD HL, 0x0000
        0x11, 0x00, 0x00, // LD DE, 0x0000
        0x01, 0x40, 0x00, // LD BC, 0x0040
        0xED, 0xB0,       // LDIR
        0x3E, 0x5A,       // LD A, 0x5A
        0x32, 0xFF, 0x3F, // LD (0x3FFF), A
        0x32, 0x00, 0x40, // LD (0x4000), A
        0xD3, 0xE2,       // OUT (0xE2), A
        0x3A, 0xFF, 0x3F, // LD A, (0x3FFF)
        0x47,             // LD B, A
        0x3A, 0x00, 0x40, // LD A, (0x4000)
        HALT,
    ];
    let expansion = Expansion::Pc8011 { reset_mode: Pc8011ResetMode::default(), memory_packs: 1 };
    let mut machine = machine_with_expansion(&program, expansion);
    run_until_halt(&mut machine);
    assert_eq!([0xFF, 0x5A], registers(&machine)[..2]);
}

/// The PROM of a PC-8012 is at 0000-07FF while bit 0 of port E7 is 0, which disables the first ROM as a whole. The bus
/// floats at 0800-1FFF, and the second ROM stays.
#[test]
fn pc8012_prom() {
    #[rustfmt::skip]
    let program = program_in_ram(&[
        0xAF,             // XOR A
        0xD3, 0xE7,       // OUT (0xE7), A
        0x3A, 0xFF, 0x07, // LD A, (0x07FF)
        0x47,             // LD B, A
        0x3A, 0x00, 0x08, // LD A, (0x0800)
        0x4F,             // LD C, A
        0x3A, 0x00, 0x20, // LD A, (0x2000)
        0x57,             // LD D, A
        0x3E, 0x01,       // LD A, 0x01
        0xD3, 0xE7,       // OUT (0xE7), A
        0x3A, 0xFF, 0x07, // LD A, (0x07FF)
        HALT,
    ]);
    let mut rom = [0x5A; ROM_SIZE];
    rom[..program.len()].copy_from_slice(&program);
    let second_rom = [0x5A; ROM_SIZE];
    // The machine starts with the PROM if there is one, so it has the same program.
    let mut prom = [0xA5; PROM_SIZE];
    prom[..program.len()].copy_from_slice(&program);
    // The PROM of the PC-8013 is the same, beside its card.
    let units = [
        Expansion::Pc8012 { ram_cards: [None; PC8012_SLOTS] },
        Expansion::Pc8013 { ram_card: RamCardJumpers::bank(0), ram_cards: [None; PC8013_SLOTS] },
    ];
    for expansion in units {
        for (prom, expected) in [(&prom[..], 0xA5), (&[], 0xFF)] {
            let configuration =
                Configuration { expansion: Some(expansion), ..Configuration::default() };
            let mut machine = Pc8001::with_configuration(
                [Some(&rom), Some(&second_rom), None, None],
                &[0; CHARACTER_ROM_SIZE],
                configuration,
            );
            machine.set_expansion_proms(prom);
            run_until_halt(&mut machine);
            assert_eq!([0x5A, expected, 0xFF], registers(&machine));
            assert_eq!(0x5A, machine.cpu().registers[SingleRegisterType::D]);
        }
    }
}

/// The PROM of a PC-8013 gives way to its RAM card while the card can be read.
#[test]
fn pc8013_card_over_prom() {
    #[rustfmt::skip]
    let program = program_in_ram(&[
        &out(0xE7, 0x00)[..],
        &out(0xE2, 0x11),
        &[
            0x32, 0xFF, 0x07,   // LD (0x07FF), A
            0x3A, 0xFF, 0x07,   // LD A, (0x07FF)
            0x47,               // LD B, A
        ],
        &out(0xE2, 0x10),
        &[
            0x3A, 0xFF, 0x07,   // LD A, (0x07FF)
            HALT,
        ],
    ].concat());
    let expansion =
        Expansion::Pc8013 { ram_card: RamCardJumpers::bank(0), ram_cards: [None; PC8013_SLOTS] };
    let mut machine = machine_with_expansion(&program, expansion);
    machine.set_expansion_proms(&[0xA5; PROM_SIZE]);
    run_until_halt(&mut machine);
    assert_eq!([0xA5, 0x11], registers(&machine)[..2]);
}

/// Returns a program that counts the interrupts of a controller at C100, and the address of the loop in which it waits
/// for them. After the given setup, it sets interrupt mode 2 with a vector table at C000, and writes FF to port E4 and
/// the given mask to port E6. The handler writes the given status to port E4, as N-BASIC's handlers restore the level
/// that they interrupted.
pub fn interrupt_counter(setup: &[u8], vector: u8, mask: u8, status: u8) -> (Vec<u8>, u16) {
    const HANDLER: u16 = 0x0080;
    let mut program = vec![0xF3]; // DI
    program.extend(setup);
    #[rustfmt::skip]
    program.extend([
        0x31, 0x00, 0xFF,       // LD SP, 0xFF00
        0x3E, 0xC0,             // LD A, 0xC0
        0xED, 0x47,             // LD I, A
        0xED, 0x5E,             // IM 2
        0x21, HANDLER as u8, (HANDLER >> 8) as u8, // LD HL, HANDLER
        0x22, vector, 0xC0,     // LD (0xC000 + vector), HL
        0xAF,                   // XOR A
        0x32, 0x00, 0xC1,       // LD (0xC100), A
    ]);
    program.extend(out(0xE4, 0xFF));
    program.extend(out(0xE6, mask));
    let idle = program.len() as u16 + 1;
    program.extend([0xFB, 0x18, 0xFE]); // EI; JR -2
    program.resize(usize::from(HANDLER), 0);
    #[rustfmt::skip]
    program.extend([
        0xF5,                   // PUSH AF
        0x3A, 0x00, 0xC1,       // LD A, (0xC100)
        0x3C,                   // INC A
        0x32, 0x00, 0xC1,       // LD (0xC100), A
        0x3E, status,           // LD A, status
        0xD3, 0xE4,             // OUT (0xE4), A
        0xF1,                   // POP AF
        0xFB,                   // EI
        0xED, 0x4D,             // RETI
    ]);
    (program, idle)
}

/// Returns a program that sets interrupt mode 2, with its vector table at C000, then runs the given instructions. The
/// interrupt with the given vector runs the given handler.
pub fn program_with_handler(instructions: &[u8], vector: u8, handler: &[u8]) -> Vec<u8> {
    const HANDLER: u8 = 0x40;
    #[rustfmt::skip]
    let mut program = vec![
        0x31, 0x00, 0xFF,       // LD SP, 0xFF00
        0x3E, 0xC0,             // LD A, 0xC0
        0xED, 0x47,             // LD I, A
        0xED, 0x5E,             // IM 2
        0x21, HANDLER, 0x00,    // LD HL, HANDLER
        0x22, vector, 0xC0,     // LD (0xC000 + vector), HL
    ];
    program.extend(instructions);
    assert!(program.len() <= HANDLER.into());
    program.resize(HANDLER.into(), 0);
    program.extend(handler);
    program
}

/// A PC-8011 without RAM.
pub const PC8011: Expansion =
    Expansion::Pc8011 { reset_mode: Pc8011ResetMode::Mode0, memory_packs: 0 };

/// The real-time interrupt of the PC-8011 comes 600 times a second on level 2 of its first interrupt controller, whose
/// vector is 04. That of the PC-8012 is on level 0, with vector 00. A handler that writes the level of the interrupt
/// as the current status stops that level, so that it gets no other.
#[test_case(PC8011, 0x04, 0xFF, 59..=61; "PC-8011")]
#[test_case(Expansion::Pc8012 { ram_cards: [None; PC8012_SLOTS] }, 0x00, 0xFF, 59..=61; "PC-8012")]
#[test_case(PC8011, 0x04, 0x02, 1..=1; "PC-8011 level 2 stopped")]
fn real_time_interrupt(
    expansion: Expansion,
    vector: u8,
    status: u8,
    expected: std::ops::RangeInclusive<u8>,
) {
    let (program, idle) = interrupt_counter(&[], vector, 0x01, status);
    let mut machine = machine_with_expansion(&program, expansion);
    // A tenth of a second, from the end of the reset at power-on and of the setup.
    while machine.cpu().registers[RegisterPairType::PC] != idle {
        machine.step();
    }
    let start = machine.elapsed_cycles();
    while machine.elapsed_cycles() - start < CPU_FREQUENCY / 10 {
        machine.step();
    }
    assert!(expected.contains(&machine.peek(0xC100)), "{} interrupts", machine.peek(0xC100));
}

/// Runs a program of [`interrupt_counter`] until its next interrupt, and returns the number of clock cycles between the
/// last change of a TxD line and the handler.
pub fn interrupt_delay(machine: &mut Pc8001, idle: u16, txd: impl Fn(&mut Pc8001) -> bool) -> u64 {
    let (mut level, mut last_change) = (txd(machine), 0);
    loop {
        let was_idle = machine.cpu().registers[RegisterPairType::PC] == idle;
        machine.step();
        if txd(machine) != level {
            level = !level;
            last_change = machine.elapsed_cycles();
        }
        if was_idle && machine.cpu().registers[RegisterPairType::PC] != idle {
            return machine.elapsed_cycles() - last_change;
        }
    }
}

/// The clocks of the serial channels of the PC-8011 come from the same divider as its real-time interrupt. The USART
/// sends alternating bits here, each from a falling edge of its clock. The interrupt therefore comes at the beginning
/// of a bit, as on the PC-8001mkII.
#[test]
fn pc8011_real_time_interrupt_phase() {
    let setup = [out(0xC1, 0x4D), out(0xC1, 0x01), out(0xC0, 0x55)].concat();
    let (program, idle) = interrupt_counter(&setup, 0x04, 0x01, 0xFF);
    let mut machine = machine_with_expansion(&program, PC8011);
    let txd = |machine: &mut Pc8001| pc8011(machine).serial_outputs(0).txd;
    let delay = interrupt_delay(&mut machine, idle, txd);
    assert!((19..=35).contains(&delay), "{delay}");
}

/// A write to port E4 that accepts a pending request gives an interrupt after the next instruction. The write starts
/// after the rising edge of T2, so the 8214 activates INT from TW to T3, and the CPU samples its INT input at the end
/// of this pulse, when the µPB8212 has yet to request the interrupt.
#[test_case(PC8011, 0x04; "PC-8011")]
#[test_case(Expansion::Pc8012 { ram_cards: [None; PC8012_SLOTS] }, 0x00; "PC-8012")]
fn accepted_pending_interrupt(expansion: Expansion, vector: u8) {
    #[rustfmt::skip]
    let instructions = [
        &out(0xE4, 0x00)[..],
        &out(0xE6, 0x01),
        &[
            // The real-time interrupt comes every 6656 cycles.
            0x06, 0x00,             // LD B, 0
            0x10, 0xFE,             // DJNZ $
            0x10, 0xFE,             // DJNZ $
            0x10, 0xFE,             // DJNZ $
            0xFB,                   // EI
        ],
        &out(0xE4, 0xFF),
        &[0x04, 0x04, 0x04, HALT],  // INC B; INC B; INC B; HALT
    ].concat();
    let program = program_with_handler(&instructions, vector, &[HALT]);
    let mut machine = machine_with_expansion(&program, expansion);
    run_until_halt(&mut machine);
    assert_eq!(1, machine.cpu().registers[SingleRegisterType::B]);
}

/// Returns the PC-8011 on the expansion bus of a machine.
pub fn pc8011(machine: &mut Pc8001) -> &mut Pc8011 {
    match machine.expansion() {
        Some(ExpansionUnit::Pc8011(unit)) => unit,
        _ => panic!("the machine has no PC-8011"),
    }
}

/// Port B0 reads 8 inputs and port B2 4, with the upper bits high. Port B1 writes 8 outputs and port B3 4, inverted.
#[test]
fn pc8011_parallel_ports() {
    #[rustfmt::skip]
    let program = [
        0xDB, 0xB0,             // IN A, (0xB0)
        0x47,                   // LD B, A
        0xDB, 0xB2,             // IN A, (0xB2)
        0x4F,                   // LD C, A
        0x3E, 0x5A,             // LD A, 0x5A
        0xD3, 0xB1,             // OUT (0xB1), A
        0x3E, 0x05,             // LD A, 0x05
        0xD3, 0xB3,             // OUT (0xB3), A
        HALT,
    ];
    let mut machine = machine_with_expansion(&program, PC8011);
    let unit = pc8011(&mut machine);
    assert_eq!(ParallelOutputs { data: 0, outputs: 0x0F }, unit.parallel_outputs());
    unit.set_parallel_inputs(ParallelInputs {
        data: 0x3C,
        inputs: 0x09,
        ..ParallelInputs::default()
    });
    run_until_halt(&mut machine);
    assert_eq!([0x3C, 0xF9], registers(&machine)[1..]);
    assert_eq!(
        ParallelOutputs { data: 0x5A, outputs: 0x0A },
        pc8011(&mut machine).parallel_outputs()
    );
}

/// Runs a program until it halts the CPU, with TxD of a serial channel of the PC-8011 connected to its RxD.
fn run_loopback(machine: &mut Pc8001, channel: usize) {
    while !machine.cpu().pins.halt.get() {
        machine.step();
        let unit = pc8011(machine);
        let rxd = unit.serial_outputs(channel).txd;
        unit.set_serial_inputs(channel, SerialInputs { rxd, ..SerialInputs::default() });
    }
}

/// The first serial channel receives the byte that it sends, when its TxD line is connected to its RxD line.
#[test]
fn pc8011_serial_loopback() {
    #[rustfmt::skip]
    let program = [
        0x3E, 0x4E,             // LD A, 0x4E: asynchronous, 8 bits, 1 stop bit, rate divided by 16
        0xD3, 0xC1,             // OUT (0xC1), A
        0x3E, 0x37,             // LD A, 0x37: transmitter and receiver enabled, RTS and DTR active
        0xD3, 0xC1,             // OUT (0xC1), A
        0x3E, 0xA5,             // LD A, 0xA5
        0xD3, 0xC0,             // OUT (0xC0), A
        0xDB, 0xC1,             // IN A, (0xC1)
        0xE6, 0x02,             // AND 0x02
        0x28, 0xFA,             // JR Z, -6
        0xDB, 0xC0,             // IN A, (0xC0)
        HALT,
    ];
    let mut machine = machine_with_expansion(&program, PC8011);
    run_loopback(&mut machine, 0);
    assert_eq!(0xA5, machine.cpu().registers[SingleRegisterType::A]);
    let outputs = pc8011(&mut machine).serial_outputs(0);
    assert!(outputs.rts && outputs.dtr);
}

/// A serial channel with nothing connected sees an idle line, so its receiver gets no character.
#[test]
fn pc8011_unconnected_serial_channel() {
    let mut program = [out(0xC1, 0x4E), out(0xC1, 0x37)].concat();
    program.extend([0xDB, 0xC1, 0x18, 0xFC]); // IN A, (0xC1); JR -4
    let mut machine = machine_with_expansion(&program, PC8011);
    let start = machine.elapsed_cycles();
    // A character lasts a thirtieth of a second at 300 baud.
    while machine.elapsed_cycles() - start < CPU_FREQUENCY / 10 {
        machine.step();
    }
    // DSR, TxEMPTY and TxRDY are active.
    assert_eq!(0x85, machine.cpu().registers[SingleRegisterType::A]);
}

/// A link on the second serial channel exchanges bytes with its USART at the rate of the channel, which the other
/// channel does not share.
#[test]
fn pc8011_serial_link() {
    let mut machine = machine_with_expansion(&link_program(0xC2, 0xC3), PC8011);
    pc8011(&mut machine).set_serial_rate(1, SerialRate::Baud4800);
    assert_eq!(SerialRate::Baud300, pc8011(&mut machine).serial_rate(0));
    pc8011(&mut machine).connect_serial_link(1);
    let spacing_cycles = run_link(&mut machine, |machine| pc8011(machine).serial_link(1).unwrap());
    let bit_cycles = CPU_FREQUENCY / 4800;
    assert!(spacing_cycles.abs_diff(10 * bit_cycles) < bit_cycles / 8, "{spacing_cycles}");
    assert!(pc8011(&mut machine).serial_link(0).is_none());
}

/// Lines 9 and 8 of the parallel connector request interrupts on levels 6 and 7 of the first interrupt controller. The
/// vector is twice the level.
#[test_case(ParallelInputs { int9: true, ..ParallelInputs::default() }, 0x0C; "line 9")]
#[test_case(ParallelInputs { int8: true, ..ParallelInputs::default() }, 0x0E; "line 8")]
fn pc8011_parallel_interrupts(inputs: ParallelInputs, vector: u8) {
    let instructions = [&out(0xE4, 0xFF)[..], &[0xFB, 0x18, 0xFE]].concat(); // EI; JR -2
    let program = program_with_handler(&instructions, vector, &[HALT]);
    let mut machine = machine_with_expansion(&program, PC8011);
    pc8011(&mut machine).set_parallel_inputs(inputs);
    for _ in 0..100 {
        machine.step();
    }
    // The program only halts in the handler.
    assert!(machine.cpu().pins.halt.get());
}

/// A byte received by a serial channel requests an interrupt until it is read, on level 4 for the first channel and on
/// level 5 for the second.
#[test_case(0, 0xC0, 0x08; "first channel")]
#[test_case(1, 0xC2, 0x0A; "second channel")]
fn pc8011_serial_interrupts(channel: usize, data: u8, vector: u8) {
    let control = data + 1;
    let mut instructions =
        [out(0xE4, 0xFF), out(control, 0x4E), out(control, 0x37), out(data, 0xA5)].concat();
    instructions.extend([0xFB, 0x18, 0xFE]); // EI; JR -2
    let handler = [0xDB, data, HALT]; // IN A, (data)
    let program = program_with_handler(&instructions, vector, &handler);
    let mut machine = machine_with_expansion(&program, PC8011);
    run_loopback(&mut machine, channel);
    assert_eq!(0xA5, machine.cpu().registers[SingleRegisterType::A]);
}
