//! Conversions for the terminal mode of N-BASIC (`TERM`), between its characters and the text of a server in UTF-8.

use crate::characters;

/// The letters that replace those from U+00C0 to U+00FF, which have accents.
const LETTERS: &str = "AAAAAAACEEEEIIIIDNOOOOOxOUUUUYTsaaaaaaaceeeeiiiidnooooo/ouuuuyty";

/// The distance between two tab stops.
const TAB_LENGTH: usize = 8;

/// The cursor movement to the left, which the terminal mode has in place of a backspace.
const CURSOR_LEFT: u8 = 0x1D;

/// The part of an escape sequence that is being received.
#[derive(Clone, Copy, Default, PartialEq)]
enum Sequence {
    #[default]
    None,
    /// The characters after ESC.
    Escape,
    /// The parameters of a control sequence, which starts with `ESC [`.
    Control,
    /// Text that is not displayed, such as the title of a window. It ends with BEL, or with another escape sequence.
    Text,
}

/// The display of the PC-8001, with what the conversion of the output of a server depends on.
#[derive(Default)]
pub struct Display {
    sequence: Sequence,
    /// The first bytes of a character whose last ones were not received yet.
    incomplete: Vec<u8>,
    column: usize,
}

impl Display {
    /// Returns what the PC-8001 receives to display the output of a server. Escape sequences are left out.
    pub fn convert(&mut self, output: &[u8]) -> Vec<u8> {
        let mut bytes = std::mem::take(&mut self.incomplete);
        bytes.extend(output);
        let mut codes = Vec::new();
        let mut chunks = bytes.utf8_chunks().peekable();
        while let Some(chunk) = chunks.next() {
            for character in chunk.valid().chars() {
                self.convert_character(character, &mut codes);
            }
            let invalid = chunk.invalid();
            let is_incomplete = std::str::from_utf8(invalid)
                .is_err_and(|error| error.error_len().is_none() && chunks.peek().is_none());
            if is_incomplete {
                self.incomplete = invalid.to_vec();
            } else if !invalid.is_empty() {
                self.convert_character(char::REPLACEMENT_CHARACTER, &mut codes);
            }
        }
        codes
    }

    /// Adds the codes that display a character. N-BASIC displays most control characters as graphic ones, so only those
    /// that it interprets are sent.
    fn convert_character(&mut self, character: char, codes: &mut Vec<u8>) {
        if character == '\x1B' {
            self.sequence = Sequence::Escape;
            return;
        }
        if self.sequence != Sequence::None {
            self.sequence = match (self.sequence, character) {
                (Sequence::Escape, '[') => Sequence::Control,
                (Sequence::Escape, ']' | 'P' | 'X' | '^' | '_') => Sequence::Text,
                (Sequence::Escape, ' '..='/') => Sequence::Escape,
                (Sequence::Control, ' '..='?') | (Sequence::Text, ' '..) => self.sequence,
                _ => Sequence::None,
            };
            return;
        }

        match character {
            '\r' => {
                self.column = 0;
                codes.push(b'\r');
            }
            // As on the terminals of DEC, a vertical tab and a form feed are line feeds.
            '\n' | '\x0B' | '\x0C' => codes.push(b'\n'),
            '\x08' => {
                self.column = self.column.saturating_sub(1);
                codes.push(CURSOR_LEFT);
            }
            '\t' => {
                let length = TAB_LENGTH - self.column % TAB_LENGTH;
                self.column += length;
                codes.resize(codes.len() + length, b' ');
            }
            // N-BASIC does not receive anything during the 0.4 s of its bell, which would lose characters.
            _ if character.is_control() => {}
            _ => {
                self.column += 1;
                codes.push(code(character));
            }
        }
    }
}

/// Returns the code of the nearest character on the PC-8001, or that of a question mark.
fn code(character: char) -> u8 {
    let nearest = match character {
        '\u{A0}' => ' ',
        '¥' => '\\',
        '·' | '•' => '･',
        '‐'..='―' | '−' => '-',
        '‘' | '’' => '\'',
        '“' | '”' => '"',
        'À'..='ÿ' => LETTERS.chars().nth(character as usize - 'À' as usize).unwrap_or(character),
        _ => character,
    };
    characters::encode(nearest).unwrap_or(b'?')
}

/// Returns what a server receives for a key of the PC-8001, from the code that the terminal mode sends.
pub fn convert_key(code: u8) -> String {
    match code {
        // The key to delete a character sends DEL on most terminals.
        0x08 => "\x7F".to_string(),
        // The arrow keys: right, left, up and down.
        0x1C => "\x1B[C".to_string(),
        0x1D => "\x1B[D".to_string(),
        0x1E => "\x1B[A".to_string(),
        0x1F => "\x1B[B".to_string(),
        0x00..=0x1B => char::from(code).to_string(),
        _ => characters::decode(code).map(String::from).unwrap_or_default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn convert(output: &str) -> String {
        let codes = Display::default().convert(output.as_bytes());
        String::from_utf8(codes).unwrap()
    }

    /// Characters that the PC-8001 lacks are replaced with similar ones, or with a question mark.
    #[test]
    fn characters() {
        assert_eq!("Cafe \"a\" - 'b' ? ?", convert("Café “a” – ‘b’ 本 😀"));
        assert_eq!(LETTERS.chars().count(), ('À'..='ÿ').count());
        assert_eq!(
            [0x93, 0x95, 0x95, 0xB1, 0xA5][..],
            Display::default().convert("├──ｱ·".as_bytes())
        );
        assert_eq!(b"a?b?c"[..], Display::default().convert(b"a\xFFb\xE3c"));
    }

    #[test]
    fn control_characters() {
        assert_eq!("a\r\nb\n", convert("a\x07\r\nb\x0C\0\x7F\x0F"));
        assert_eq!("ab\x1D \x1D", convert("ab\x08 \x08"));
        // Tab stops are every 8 columns.
        assert_eq!("a       b\r        12345678        c", convert("a\tb\r\t12345678\tc"));
    }

    #[test]
    fn escape_sequences() {
        // Colors, a window title with both of its ends, a character set, and a keypad mode.
        let output = "\x1B[01;34mbin\x1B[0m \x1B]0;title\x07a\x1B]0;title\x1B\\b\x1B(Bc\x1B=d";
        assert_eq!("bin abcd", convert(output));
        // A line ending stops a sequence that is wrong.
        assert_eq!("b", convert("\x1B]0;a\nb"));
    }

    /// Characters and escape sequences can be cut anywhere by the packets of the connection.
    #[test]
    fn packets() {
        let output = "é\x1B[1m─\t;";
        let mut display = Display::default();
        let codes: Vec<u8> = output.bytes().flat_map(|byte| display.convert(&[byte])).collect();
        assert_eq!([&[b'e', 0x95][..], b"      ;"].concat(), codes);
    }

    #[test]
    fn keys() {
        let keys = [b'a', b'\r', 0x03, 0x08, 0x1E, 0xB1, 0xF8];
        assert_eq!("a\r\x03\x7F\x1B[Aｱ", keys.map(convert_key).concat());
    }
}
