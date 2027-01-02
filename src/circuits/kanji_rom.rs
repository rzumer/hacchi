//! The kanji ROM board of the PC-8001mkII (PC-8001MKII-01) and that of the first PC-8801 (PC-8801-01), which hold the 2965 kanji of the first level of JIS and
//! about 700 other characters (UM p. 11-4). N80-BASIC draws them with `CMD PUT`.
//!
//! The sources are those of `pc8001::mk2`. The ROM has 64K words of 16 bits. A word holds a line of
//! a character, or two if the character is only 8 dots wide, with the first dots in the upper bits. The CPU reads it
//! through four ports (K2 pp. 207-214, TK2 pp. 123-127):
//!
//! | Port | Write                         | Read                   |
//! |------|-------------------------------|------------------------|
//! | E8   | lower byte of the address     | lower byte of the word |
//! | E9   | upper byte of the address     | upper byte of the word |
//! | EA   | starts reading, with any data |                        |
//! | EB   | ends reading, with any data   |                        |
//!
//! The connector of the board has no reset signal (UM p. 13-13), so a reset does not end a read. N80-BASIC and TK2
//! (p. 127) write to port EB before the first one.
//!
//! The circuit of the board is not documented, but the PC-8801mkII has the same ports (TK2 p. 321):
//! - The writes to ports EA and EB change a flip-flop that enables the ROMs. While they are disabled, the inputs of the
//!   LS245 buffers that ports E8 and E9 read are not driven, which gives FF.
//! - The ROMs are HN61256P, which give a word at most 3 µs after they are enabled (Hitachi IC Memory Data Book, March
//!   1984, p. 245). The CPU cannot read them earlier than 14.5 clock cycles, or 3.6 µs, after the write to port EA
//!   begins, so the word is always there, even without the two NOP instructions with which N80-BASIC (ROM, 7D29) and
//!   TK2 (p. 127) wait for it.
//!
//! The following is assumed:
//! - Port EC has no effect. N80-BASIC writes to it between the address and the start of each read (ROM, 7D25), so it is
//!   not a copy of port E8. The value is 1 for a kanji of the second level (codes from 5000), whose ROM was never sold,
//!   and 0 otherwise. NEC's N80 漢字BASIC never writes to this port
//!   (<http://www5f.biglobe.ne.jp/~apaslothy/cgi_bin/adiary/adiary.cgi/068>).
//! - If the address changes during a read, the ports give the word at the new one. The HN61256P does not allow this.

/// The size of the ROM, where the upper byte of each word comes first.
pub const SIZE: usize = 0x2_0000;

mod port {
    pub const LOWER: u8 = 0xE8;
    pub const UPPER: u8 = 0xE9;
    pub const START: u8 = 0xEA;
    pub const END: u8 = 0xEB;
}

/// The kanji ROM board.
#[derive(Default)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct KanjiRom {
    /// The contents of the ROM, which are empty if the machine has no such board.
    #[cfg_attr(feature = "state", serde(skip))]
    pub contents: Vec<u8>,
    /// The address of the word.
    address: u16,
    is_reading: bool,
}

impl KanjiRom {
    pub fn write_port(&mut self, address: u8, data: u8) {
        match address {
            port::LOWER => self.address = self.address & 0xFF00 | u16::from(data),
            port::UPPER => self.address = u16::from(data) << 8 | self.address & 0x00FF,
            port::START => self.is_reading = true,
            port::END => self.is_reading = false,
            _ => {}
        }
    }

    /// Returns the value of a port, or `None` if the board does not answer.
    pub fn read_port(&self, address: u8) -> Option<u8> {
        let offset = match address {
            port::UPPER => 0,
            port::LOWER => 1,
            _ => return None,
        };
        let byte = self.contents.get(2 * usize::from(self.address) + offset);
        byte.copied().filter(|_| self.is_reading)
    }
}
