//! Tests of the cards in the slots, and of the kanji ROM.

use super::display::{dots, runs, Screen, LEFT, SOLID, TOP_15_KHZ, TOP_24_KHZ};
use super::ports::store;
use super::programs::interrupt_counter;
use super::*;
use hacchi::pc8801::{Card, RamCard, RamCardJumpers, KANJI_ROM_SIZE};
use hacchi::sound_board::{Model, Ports};
use test_case::test_case;

/// Returns a machine that is about to run the given program, with a card in its first slot.
fn machine_with_card(program: &[u8], card: Card) -> Pc8801 {
    let configuration =
        Configuration { cards: [Some(card), None, None, None], ..Default::default() };
    machine_with_configuration(program, &[0; CHARACTER_ROM_SIZE], configuration)
}

/// A RAM card takes the place of the ROM and of the main RAM at 0000-7FFF while it can be read, even if port 31 selects
/// this RAM. While it can only be written, the main RAM receives the same bytes.
#[test_case(RamCard::Pc8012_02(RamCardJumpers::bank(0)))]
#[test_case(RamCard::Pc8801_02 { number: 0 })]
fn ram_card(card: RamCard) {
    #[rustfmt::skip]
    let instructions = [
        &out(0xE2, 0x10)[..],
        &[0x3E, 0x12, 0x32, 0x00, 0x60], // LD A, 0x12; LD (0x6000), A
        &out(0xE2, 0x11),
        &[0x3A, 0x00, 0x60, 0x47], // LD A, (0x6000); LD B, A
        &[0x3E, 0x34, 0x32, 0x00, 0x60], // LD A, 0x34; LD (0x6000), A
        &out(0x31, 0x02),
        &[0x3A, 0x00, 0x60, 0x4F], // LD A, (0x6000); LD C, A
        &out(0xE2, 0x00),
        &[0x3A, 0x00, 0x60, 0x57], // LD A, (0x6000); LD D, A
        &out(0x31, 0x00),
        &[0x3A, 0x00, 0x60, 0x5F, HALT], // LD A, (0x6000); LD E, A
    ]
    .concat();
    #[rustfmt::skip]
    let copy = [
        0x21, 0x0E, 0x00,       // LD HL, 14
        0x11, 0x00, 0xC0,       // LD DE, 0xC000
        0x01, instructions.len() as u8, 0x00, // LD BC, length
        0xED, 0xB0,             // LDIR
        0xC3, 0x00, 0xC0,       // JP 0xC000
    ];
    let mut machine = machine_with_card(&[&copy[..], &instructions].concat(), Card::Ram(card));
    run(&mut machine);
    let registers = &machine.cpu().registers;
    assert_eq!(0x1234, registers[RegisterPairType::BC]);
    assert_eq!(0x1200, registers[RegisterPairType::DE]);
}

/// The kanji ROM gives the two bytes of a word through ports E9 and E8. Nothing answers on them without the board.
#[test]
fn kanji_rom() {
    let mut program = [out(0xE8, 0x34), out(0xE9, 0x92), out(0xEA, 0x00)].concat();
    program.extend([store(0xE9, 0xC000), store(0xE8, 0xC001)].concat());
    program.push(HALT);
    let mut contents = Box::new([0; KANJI_ROM_SIZE]);
    contents[2 * 0x9234..][..2].copy_from_slice(&[0x5A, 0x3C]);
    for (has_board, expected) in [(true, [0x5A, 0x3C]), (false, [0xFF, 0xFF])] {
        let mut machine = machine(&program);
        if has_board {
            machine.connect_kanji_rom(&contents);
        }
        run(&mut machine);
        assert_eq!(expected, [machine.peek(0xC000), machine.peek(0xC001)]);
    }
}

/// Software reads a register of a sound board, and its sound has the same number of samples as that of the machine.
#[test]
fn sound_board() {
    let program = [&out(0xA4, 0x07)[..], &out(0xA5, 0x38), &[0xDB, 0xA5, HALT]].concat(); // IN A, (0xA5)
    let card = Card::SoundBoard(Model::Gsx8800(Ports::A4));
    let mut machine = machine_with_card(&program, card);
    assert_eq!(0x38, run(&mut machine));
    let samples = machine.speaker().take_samples().len();
    assert_eq!(samples, machine.sound_boards()[0].speaker().take_samples().len());
}

/// The timer of a PC-8801-10 requests an interrupt of level 3 each time that its output rises. In mode 2, it divides
/// its clock, which has half the frequency of that of the CPU.
#[test]
fn card_interrupts() {
    let [low, high] = 2000u16.to_le_bytes();
    let setup = [out(0xC7, 0x34), out(0xC4, low), out(0xC4, high)].concat();
    let (program, _) = interrupt_counter(&setup, 3 << 1, 0, 0xFF);
    let mut machine = machine_with_card(&program, Card::SoundBoard(Model::Pc8801_10));
    while machine.peek(0xC100) == 0 {
        machine.step();
    }
    let start = machine.elapsed_cycles();
    while machine.elapsed_cycles() - start < CPU_FREQUENCY / 10 {
        machine.step();
    }
    assert!((100..=101).contains(&machine.peek(0xC100)), "{}", machine.peek(0xC100));
}

/// The PCG-8800 replaces characters with those of its RAM, whose lines are as high as those of the ROM.
#[test_case(ScanRate::Khz15, TOP_15_KHZ, 1)]
#[test_case(ScanRate::Khz24, TOP_24_KHZ, 2)]
fn pcg(scan_rate: ScanRate, top: usize, line_height: usize) {
    /// The address of the second line of the last character in the second half.
    const ADDRESS: [u8; 2] = 0x3F9u16.to_le_bytes();
    let program = [
        out(0x00, 0xF0),
        out(0x01, ADDRESS[0]),
        out(0x02, ADDRESS[1]),
        out(0x02, 0x10 | ADDRESS[1]), // The write pulse
        out(0x02, ADDRESS[1]),
        out(0x03, 0x08), // Display the first bank for characters 80 to FF.
    ]
    .concat();
    let cards = [Some(Card::Pcg8200), None, None, None];
    let screen = Screen { text: &[SOLID], cards, program: &program, ..Screen::new(scan_rate) };
    let mut machine = screen.display();
    let line = |line| runs(&dots(&machine, LEFT, top + line * line_height, 16));
    assert_eq!(vec![('2', 16)], line(0));
    assert_eq!(vec![('7', 4), ('2', 12)], line(1));
    assert!(machine.pcg().is_some());
}
