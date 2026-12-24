//! The character set of the PC-8001: ASCII, half-width katakana from A1h to DFh, and graphic characters around them.

/// The characters from code 80h.
const BLOCKS_AND_LINES: &str = "▁▂▃▄▅▆▇█▏▎▍▌▋▊▉┼┴┬┤├▔─│▕┌┐└┘╭╮╰╯";
/// The characters from code E0h.
const SIGNS: &str = "═╞╪╡◢◣◥◤♠♥♦♣●○╱╲╳円年月日時分秒";

/// Returns the character that has a code on the PC-8001, or `None` for those of control characters and unused ones.
pub fn decode(code: u8) -> Option<char> {
    match code {
        b' '..=b'~' => Some(char::from(code)),
        0x80..=0x9F => BLOCKS_AND_LINES.chars().nth(usize::from(code - 0x80)),
        0xA1..=0xDF => char::from_u32('｡' as u32 + u32::from(code - 0xA1)),
        0xE0.. => SIGNS.chars().nth(usize::from(code - 0xE0)),
        _ => None,
    }
}

/// Returns the code of a character on the PC-8001, or `None` if it lacks it.
pub fn encode(character: char) -> Option<u8> {
    (0..=u8::MAX).find(|&code| decode(code) == Some(character))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes() {
        let characters = "A~▁╯｡ﾟ═秒";
        let codes = [0x41, 0x7E, 0x80, 0x9F, 0xA1, 0xDF, 0xE0, 0xF7];
        assert_eq!(codes.map(Some)[..], characters.chars().map(encode).collect::<Vec<_>>());
        assert_eq!(characters, codes.map(|code| decode(code).unwrap()).iter().collect::<String>());
        assert!([0x00, 0x1F, 0x7F, 0xA0, 0xF8, 0xFF].iter().all(|&code| decode(code).is_none()));
        assert!("é日本\n".chars().filter(|&character| encode(character).is_none()).count() == 3);
    }
}
