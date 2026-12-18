//! Minimal support for test programs targeting the ZX Spectrum: the timing of its interrupt, and a tape loader.

/// The duration of a frame of the ZX Spectrum 48K in clock cycles, at the beginning of which the ULA requests
/// an interrupt for 32 clock cycles.
pub const FRAME_CYCLES: usize = 69888;
pub const INT_CYCLES: usize = 32;

/// A program loaded from a tape image.
pub struct Program<'a> {
    pub code: &'a [u8],
    /// The address where the code is loaded.
    pub address: u16,
    /// The address that the BASIC loader calls.
    pub start: u16,
    /// The last address that the BASIC loader reserves for itself, below which the stack is located.
    pub ramtop: u16,
}

impl<'a> Program<'a> {
    /// Parses a tape image made of a BASIC loader followed by a block of code.
    pub fn new(tape: &'a [u8]) -> Self {
        let mut blocks = vec![];
        let mut rest = tape;
        while let [low, high, tail @ ..] = rest {
            let (block, tail) = tail.split_at(usize::from(u16::from_le_bytes([*low, *high])));
            // The first byte is a flag, and the last one a checksum.
            blocks.push(&block[1..block.len() - 1]);
            rest = tail;
        }
        let [_, loader, code_header, code] = blocks[..] else { panic!("unexpected tape format") };

        // The loader is made of CLEAR and RANDOMIZE USR statements, each followed by an address in decimal.
        let argument = |tokens: &[u8]| {
            let position =
                loader.windows(tokens.len()).position(|window| window == tokens).unwrap();
            let digits =
                loader[position + tokens.len()..].iter().take_while(|byte| byte.is_ascii_digit());
            digits.fold(0, |address, digit| address * 10 + u16::from(digit - b'0'))
        };

        Self {
            code,
            address: u16::from_le_bytes([code_header[13], code_header[14]]),
            start: argument(&[0xF9, 0xC0]),
            ramtop: argument(&[0xFD]),
        }
    }
}
