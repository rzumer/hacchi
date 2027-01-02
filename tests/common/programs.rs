//! Pieces of programs for the machines, which their tests share.

pub const HALT: u8 = 0x76;

/// Returns instructions that write the given value to a port, through register A.
pub const fn out(port: u8, value: u8) -> [u8; 4] {
    [0x3E, value, 0xD3, port] // LD A, value; OUT (port), A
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

/// Returns the position of a character in the keyboard matrix, and whether it requires the SHIFT key.
/// Letters are in lower case without it, which BASIC does not distinguish.
pub fn key(character: char) -> ((usize, usize), bool) {
    let offset_from = |first: char| character as usize - first as usize;
    match character {
        '@' => ((2, 0), false),
        'a'..='z' => {
            let position = offset_from('a') + 1;
            ((2 + position / 8, position % 8), false)
        }
        'A'..='Z' => (key(character.to_ascii_lowercase()).0, true),
        '0'..='7' => ((6, offset_from('0')), false),
        '8'..='9' => ((7, offset_from('8')), false),
        '-' => ((5, 7), false),
        '"' => ((6, 2), true),
        '#' => ((6, 3), true),
        '$' => ((6, 4), true),
        '%' => ((6, 5), true),
        '&' => ((6, 6), true),
        '(' => ((7, 0), true),
        ')' => ((7, 1), true),
        ':' => ((7, 2), false),
        '*' => ((7, 2), true),
        '+' => ((7, 3), true),
        ';' => ((7, 3), false),
        ',' => ((7, 4), false),
        '<' => ((7, 4), true),
        '?' => ((7, 6), true),
        '=' => ((5, 7), true),
        ' ' => ((9, 6), false),
        '\n' => ((1, 7), false), // RETURN
        _ => panic!("unsupported character {character:?}"),
    }
}
