//! Tests of a PCG-8100 and of a PCG-8200, through programs that use their ports.

use super::mk2::MK2;
use super::*;
use hacchi::cpu::register::SingleRegisterType;
use hacchi::pc8001::{Mk2Card, Mk2Configuration};
use hacchi::pcg::Model::{Pcg8100, Pcg8200};
use hacchi::pcg::{self, Voices};
use test_case::test_case;

const DATA: u8 = 0x00;
const ADDRESS: u8 = 0x01;
const CONTROL: u8 = 0x02;
const SELECTION: u8 = 0x03;
const TIMER: u8 = 0x0C;
const TIMER_CONTROL: u8 = 0x0F;

/// Bits of port 02.
const WRITE: u8 = 1 << 4;
const COPY: u8 = 1 << 5;
const UNUSED: u8 = 1 << 2;

/// The characters that the tests display: the last one of the first half, the first two of the second half, and the
/// last one.
const TEXT: [u8; 4] = [0x7F, 0x80, 0x81, 0xFF];
const SHAPE: [u8; 8] = [0x81, 0x42, 0x24, 0x18, 0x0F, 0xF0, 0x33, 0x01];

/// Returns the contents of a character generator whose bytes are all different from the next ones.
fn characters_of_rom() -> [u8; CHARACTER_ROM_SIZE] {
    std::array::from_fn(|address| (address as u8).wrapping_mul(29) ^ (address >> 8) as u8)
}

/// Returns a machine that has the given unit, which is a PC-8001mkII for a PCG-8200.
pub fn machine_with_pcg(program: &[u8], pcg: pcg::Model) -> Pc8001 {
    let model: Model = match pcg {
        Pcg8100(voices) => Configuration { pcg: Some(voices), ..Default::default() }.into(),
        Pcg8200 => Mk2Configuration { cards: [None, Some(Mk2Card::Pcg8200)], ..MK2 }.into(),
    };
    machine_with_configuration(program, &characters_of_rom(), model)
}

/// Returns instructions that write a byte at an address of the RAM, from the ROM if there is none.
fn write_byte(address: usize, byte: Option<u8>) -> Vec<u8> {
    let [high, low] = (address as u16).to_be_bytes();
    let source = if byte.is_none() { COPY } else { 0 };
    let writes = [
        (DATA, byte.unwrap_or(0x55)),
        (ADDRESS, low),
        (CONTROL, high | source | WRITE | UNUSED),
        (CONTROL, high | UNUSED),
    ];
    writes.into_iter().flat_map(|(port, value)| out(port, value)).collect()
}

/// Returns a program that displays [`TEXT`], then ends with the given instructions.
fn text_program(instructions: &[u8]) -> Vec<u8> {
    let mut program = display_program(FORMAT_25_ROWS);
    program.extend(out(0x30, 0x03)); // 80 columns, monochrome
    for (address, character) in TEXT.into_iter().enumerate() {
        program.extend([0x3E, character, 0x32, address as u8, 0xF3]); // LD A, character; LD (0xF300 + address), A
    }
    program.extend(instructions);
    program.push(HALT);
    program
}

/// Returns the picture of a machine after 12 frames.
fn picture_of(machine: &mut Pc8001) -> Vec<u8> {
    for _ in 0..12 {
        machine.run_frame();
    }
    machine.monitor().picture().to_vec()
}

/// Runs a program that displays [`TEXT`] and ends with the given instructions, with a PCG-8100 whose switch is in the
/// given position, if any. Returns the picture.
fn picture(
    instructions: &[u8],
    characters: &[u8; CHARACTER_ROM_SIZE],
    switch: Option<bool>,
) -> Vec<u8> {
    let pcg = switch.map(|_| Voices::default());
    let configuration = Configuration { pcg, ..Configuration::default() };
    let program = text_program(instructions);
    let mut machine = machine_with_configuration(&program, characters, configuration);
    if let Some(is_on) = switch {
        let pcg = machine.pcg().unwrap();
        assert!(!pcg.is_switch_on());
        pcg.set_switch(is_on);
    }
    picture_of(&mut machine)
}

/// Checks that a PC-8001mkII with a PCG-8200 that runs the given instructions gives the same picture as one without it
/// that has the expected characters in its ROM.
fn assert_characters(expected: &[u8; CHARACTER_ROM_SIZE], instructions: &[u8]) {
    let program = text_program(instructions);
    let expected = picture_of(&mut machine_with_configuration(&program, expected, MK2));
    assert!(expected == picture_of(&mut machine_with_pcg(&program, Pcg8200)));
}

/// The switch replaces the second half of the characters by those of the RAM, which software writes or copies from the
/// ROM. The RAM starts out blank, and can be written while the switch is off.
#[test]
fn character_ram() {
    let mut program = Vec::new();
    for (line, byte) in SHAPE.into_iter().enumerate() {
        program.extend(write_byte(line, None));
        program.extend(write_byte(8 + line, Some(byte)));
    }
    // The address has 10 bits.
    program.extend(write_byte(0x3FF, Some(0x99)));

    let rom = characters_of_rom();
    let mut expected = rom;
    expected[0x400..].fill(0);
    expected[0x400..0x408].copy_from_slice(&rom[0x400..0x408]);
    expected[0x408..0x410].copy_from_slice(&SHAPE);
    expected[0x7FF] = 0x99;
    assert_ne!(picture(&program, &rom, None), picture(&program, &expected, None));
    assert!(picture(&program, &rom, None) == picture(&program, &rom, Some(false)));
    assert!(picture(&program, &expected, None) == picture(&program, &rom, Some(true)));
}

/// Every character is displayed with the byte that is being written for as long as the pulse lasts, whether or not the
/// switch is on. If bit 5 of port 02 selects the ROM without a pulse, the ROM is displayed, even with the switch on.
#[test]
fn display_during_write() {
    let rom = characters_of_rom();
    for switch in [false, true] {
        let write = [out(DATA, 0xA5), out(ADDRESS, 0x13), out(CONTROL, WRITE | 0b10)].concat();
        let uniform = |byte| picture(&write, &[byte; CHARACTER_ROM_SIZE], None);
        assert!(uniform(0xA5) == picture(&write, &rom, Some(switch)));

        let copy =
            [out(DATA, 0xA5), out(ADDRESS, 0x13), out(CONTROL, WRITE | COPY | 0b10)].concat();
        assert!(uniform(rom[0x613]) == picture(&copy, &rom, Some(switch)));

        let selected = [out(DATA, 0xA5), out(ADDRESS, 0x13), out(CONTROL, COPY)].concat();
        assert!(picture(&selected, &rom, None) == picture(&selected, &rom, Some(switch)));
    }
}

/// A PCG-8100 stores the data that is there at the end of the pulse, at the address that was selected during it.
#[test]
fn end_of_write() {
    let mut program = Vec::new();
    for (address, byte) in (8..).zip(SHAPE) {
        program.extend(out(ADDRESS, address));
        program.extend(out(CONTROL, WRITE));
        program.extend(out(DATA, byte));
        // The next address does not matter anymore.
        program.extend(out(CONTROL, 0b11));
    }
    let mut expected = characters_of_rom();
    expected[0x400..].fill(0);
    expected[0x408..0x410].copy_from_slice(&SHAPE);
    let picture_of_ram = picture(&program, &characters_of_rom(), Some(true));
    assert!(picture(&program, &expected, None) == picture_of_ram);
}

/// A PCG-8200 stores the data that is there at the beginning of the pulse, at the address and in the bank that are
/// selected then.
#[test]
fn beginning_of_write() {
    let mut program = Vec::new();
    for (address, byte) in (8..).zip(SHAPE) {
        program.extend(out(SELECTION, 0x10));
        program.extend(out(ADDRESS, address));
        program.extend(out(DATA, byte));
        program.extend(out(CONTROL, WRITE));
        program.extend(out(DATA, !byte));
        program.extend(out(ADDRESS, address + 8));
        program.extend(out(SELECTION, 0x00));
        program.extend(out(CONTROL, 0b11));
    }
    // Bank 0 replaces the first half of the characters, and bank 1 the second half.
    program.extend(out(SELECTION, 0x0E));
    let mut expected = [0; CHARACTER_ROM_SIZE];
    expected[0x408..0x410].copy_from_slice(&SHAPE);
    assert_characters(&expected, &program);
}

/// On a PCG-8200, port 03 selects the ROM or one of the two banks for each half of the characters, and the bank that is
/// written. Nothing is written with the bit that copies the ROM on the PCG-8100.
#[test]
fn banks() {
    // The first and the last characters of each bank are defined.
    let characters = [(0, 0, SHAPE), (0, 0x7F, [0x99; 8]), (1, 0, [0x66; 8]), (1, 0x7F, [0x3C; 8])];
    let mut program = Vec::new();
    let mut banks = [[0; CHARACTER_ROM_SIZE / 2]; 2];
    for (bank, character, shape) in characters {
        program.extend(out(SELECTION, (bank as u8) << 4));
        for (address, byte) in (8 * character..).zip(shape) {
            program.extend(write_byte(address, Some(byte)));
            banks[bank][address] = byte;
        }
    }
    program.extend(out(SELECTION, 0x00));
    program.extend(write_byte(1, None));

    let rom = characters_of_rom();
    for selection in 0..=0x0F {
        let mut expected = rom;
        for (half, characters) in expected.as_chunks_mut().0.iter_mut().enumerate() {
            match selection >> (2 * half) & 0b11 {
                0b10 => *characters = banks[0],
                0b11 => *characters = banks[1],
                _ => {}
            }
        }
        assert_characters(&expected, &[&program[..], &out(SELECTION, selection)].concat());
    }
}

/// On a PCG-8200, only the characters that come from the bank that is being written are displayed with this byte. The
/// bit that copies the ROM on the PCG-8100 prevents the write.
#[test]
fn display_during_bank_write() {
    let write = |source| {
        [out(DATA, 0xA5), out(ADDRESS, 0x13), out(CONTROL, WRITE | source | 0b10)].concat()
    };
    let rom = characters_of_rom();
    // The first half of the characters comes from bank 0, and the second half from bank 1.
    for (selection, expected) in [(0x0E, [0xA5, 0x00]), (0x1E, [0x00, 0xA5])] {
        let expected = std::array::from_fn(|address| expected[address / 0x400]);
        assert_characters(&expected, &[&out(SELECTION, selection)[..], &write(0)].concat());
        let blank = [0; CHARACTER_ROM_SIZE];
        assert_characters(&blank, &[&out(SELECTION, selection)[..], &write(COPY)].concat());
    }
    // The ROM is not disturbed.
    assert_characters(&rom, &write(0));
}

/// The keyboard is read from the same ports as without the unit, whatever is written to them. Software cannot read the
/// 8253 of a PCG-8200.
#[test_case(Pcg8100(Voices::Three), 0x0B; "PCG-8100")]
#[test_case(Pcg8200, 0x0F; "PCG-8200")]
fn keyboard(pcg: pcg::Model, last_port: u8) {
    let mut program = Vec::new();
    for port in 0x00..=last_port {
        program.extend(out(port, 0x00));
        program.extend([0xDB, port, 0x32, port, 0xC0]); // IN A, (port); LD (0xC000 + port), A
    }
    program.push(HALT);
    let mut machine = machine_with_pcg(&program, pcg);
    for row in 0..10 {
        machine.keyboard().set_key(row, row % 8, true);
    }
    run_until_halt(&mut machine);
    for row in 0..10 {
        // A key also connects its row to the other one that has a key in the same column.
        assert_eq!(!(1 << (row % 8)), machine.peek(0xC000 + row), "row {row}");
    }
    for port in 0x0A..=last_port {
        assert_eq!(0xFF, machine.peek(0xC000 + u16::from(port)), "port {port:02X}");
    }
}

/// Software reads the counts of the 8253. The machine does not see these cycles, and does not add a WAIT state to them
/// as it does for its own ports below 80.
#[test]
fn timer_reads() {
    #[rustfmt::skip]
    let program = [
        &out(TIMER_CONTROL, 0x30)[..], // Counter 0, both bytes, mode 0
        &out(CONTROL, 0x08),
        &out(TIMER, 0x00),
        &out(TIMER, 0x10),
        &[0xAF, 0xD3, TIMER_CONTROL], // XOR A; OUT (0x0F), A
        &[0xDB, TIMER, 0x32, 0x00, 0xC0], // IN A, (0x0C); LD (0xC000), A
        &[0xDB, TIMER, 0x32, 0x01, 0xC0], // IN A, (0x0C); LD (0xC001), A
        &[HALT],
    ].concat();
    let mut machine = machine_with_pcg(&program, Pcg8100(Voices::Three));
    (0..8).for_each(|_| machine.step());
    let start = machine.elapsed_cycles();
    (0..2).for_each(|_| machine.step());
    let elapsed = (machine.elapsed_cycles() - start) as u16;
    run_until_halt(&mut machine);
    // The first cycle loads the count.
    let count = u16::from_le_bytes([machine.peek(0xC000), machine.peek(0xC001)]);
    assert_eq!(0x1000 - (elapsed - 1), count);

    for (port, expected) in [(TIMER_CONTROL, 11), (0x0B, 12)] {
        let mut machine = machine_with_pcg(&[0xAF, 0xDB, port, HALT], Pcg8100(Voices::Three)); // XOR A; IN A, (port)
        machine.step();
        let start = machine.elapsed_cycles();
        machine.step();
        // The two fetches from the ROM take a WAIT state each.
        assert_eq!(expected + 2, machine.elapsed_cycles() - start);
        assert_eq!(0xFF, machine.cpu().registers[SingleRegisterType::A]);
    }
}

/// On the first units, the output of counter 1 is the clock of counter 2, and their gates are always high.
#[test_case(Pcg8100(Voices::One), 0x00, 10; "chained counters")]
#[test_case(Pcg8100(Voices::Three), 0xC8, 1; "separate counters")]
fn counter_clocks(pcg: pcg::Model, gates: u8, divider: u64) {
    #[rustfmt::skip]
    let program = [
        &out(CONTROL, gates)[..],
        &out(TIMER_CONTROL, 0x56), // Counter 1, low byte, mode 3
        &out(TIMER + 1, 10),
        &out(TIMER_CONTROL, 0x90), // Counter 2, low byte, mode 0
        &out(TIMER + 2, 0),
        &[0x06, 0x05, 0x10, 0xFE], // LD B, 5; DJNZ $
        &out(TIMER_CONTROL, 0x80),
        &[0xDB, TIMER + 2, 0x32, 0x00, 0xC0], // IN A, (0x0E); LD (0xC000), A
        &[HALT],
    ].concat();
    let mut machine = machine_with_pcg(&program, pcg);
    (0..10).for_each(|_| machine.step());
    let start = machine.elapsed_cycles();
    (0..8).for_each(|_| machine.step());
    let cycles = machine.elapsed_cycles() - start;
    run_until_halt(&mut machine);
    let count = 0x100 - u64::from(machine.peek(0xC000));
    assert!((cycles / divider - 2..=cycles / divider + 1).contains(&count), "{count}, {cycles}");
}

/// Returns whether the level of the speaker of the unit changes during the next frame.
fn has_sound(machine: &mut Pc8001) -> bool {
    machine.pcg().unwrap().speaker().take_samples();
    machine.run_frame();
    let samples = machine.pcg().unwrap().speaker().take_samples();
    samples[1..].iter().any(|sample| *sample != samples[0])
}

/// Only the first units play a voice if software has not set the mode of its counter.
#[test_case(Pcg8100(Voices::One), true; "single voice")]
#[test_case(Pcg8100(Voices::Three), false; "three voices")]
#[test_case(Pcg8200, false; "PCG-8200")]
fn missing_mode(pcg: pcg::Model, is_heard: bool) {
    #[rustfmt::skip]
    let program = [
        &out(TIMER, 0x10)[..],
        &out(TIMER, 0x27), // 10000
        &out(CONTROL, 0x08),
        &[HALT],
    ].concat();
    let mut machine = machine_with_pcg(&program, pcg);
    run_until_halt(&mut machine);
    assert_eq!(is_heard, has_sound(&mut machine));
}

/// Each voice has the frequency of its counter while its switch is on. The first units only have one voice.
#[test_case(Pcg8100(Voices::One), 0, 0x08, true; "single voice")]
#[test_case(Pcg8100(Voices::One), 1, 0xC8, false; "missing second voice")]
#[test_case(Pcg8100(Voices::One), 0, 0xC0, false; "single voice turned off")]
#[test_case(Pcg8100(Voices::Three), 0, 0x08, true; "first voice")]
#[test_case(Pcg8100(Voices::Three), 1, 0x40, true; "second voice")]
#[test_case(Pcg8100(Voices::Three), 2, 0x80, true; "third voice")]
#[test_case(Pcg8100(Voices::Three), 2, 0x48, false; "third voice turned off")]
#[test_case(Pcg8200, 0, 0x08, true; "first voice of the PCG-8200")]
#[test_case(Pcg8200, 1, 0x40, true; "second voice of the PCG-8200")]
#[test_case(Pcg8200, 2, 0x80, true; "third voice of the PCG-8200")]
#[test_case(Pcg8200, 0, 0xC0, false; "first voice of the PCG-8200 turned off")]
fn voices(pcg: pcg::Model, counter: u8, switches: u8, is_heard: bool) {
    let program = [
        &out(TIMER_CONTROL, counter << 6 | 0x36)[..], // Both bytes, mode 3
        &out(TIMER + counter, 0x10),
        &out(TIMER + counter, 0x27), // 10000
        &out(CONTROL, switches),
        &[HALT],
    ]
    .concat();
    let mut machine = machine_with_pcg(&program, pcg);
    run_until_halt(&mut machine);
    machine.speaker().take_samples();
    machine.pcg().unwrap().speaker().take_samples();
    for _ in 0..30 {
        machine.run_frame();
    }

    let samples = machine.pcg().unwrap().speaker().take_samples();
    assert_eq!(machine.speaker().take_samples().len(), samples.len());
    let highest = samples.iter().copied().fold(0.0, f32::max);
    let lowest = samples.iter().copied().fold(1.0, f32::min);
    assert_eq!(is_heard, highest - lowest > 0.9);
    if is_heard {
        let middle = (highest + lowest) / 2.0;
        let periods = samples.windows(2).filter(|pair| pair[0] < middle && pair[1] >= middle);
        let duration = samples.len() as f64 / hacchi::speaker::SAMPLE_RATE as f64;
        let frequency = periods.count() as f64 / duration;
        assert!((frequency - CPU_FREQUENCY as f64 / 10_000.0).abs() < 3.0, "{frequency} Hz");
    }
}

/// The reset button turns the sound of a PCG-8200 off, and makes it display the ROM. That of a PCG-8100 does not stop.
#[test_case(Pcg8100(Voices::Three); "PCG-8100")]
#[test_case(Pcg8200; "PCG-8200")]
fn reset(pcg: pcg::Model) {
    #[rustfmt::skip]
    let instructions = [
        &[0x3A, 0x00, 0xC0, 0xB7, 0x20, 0x19][..], // LD A, (0xC000); OR A; JR NZ, end
        &out(TIMER_CONTROL, 0x16), // Counter 0, low byte, mode 3
        &out(TIMER, 0),
        &out(TIMER, 200),
        &out(CONTROL, 0x08),
        &out(SELECTION, 0x0A),
        &[0x3E, 0x01, 0x32, 0x00, 0xC0], // LD A, 1; LD (0xC000), A
    ].concat();
    let mut machine = machine_with_pcg(&text_program(&instructions), pcg);
    let picture_of_rom = picture_of(&mut machine_with_pcg(&text_program(&[]), pcg));
    assert_eq!(pcg == Pcg8200, picture_of_rom != picture_of(&mut machine));
    assert!(has_sound(&mut machine));
    machine.set_reset_button(true);
    machine.set_reset_button(false);
    assert!(picture_of_rom == picture_of(&mut machine));
    assert_eq!(pcg != Pcg8200, has_sound(&mut machine));
}
