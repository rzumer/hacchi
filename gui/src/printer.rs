//! The paper of the printer, which is shown as text.

/// Returns the text that the given bytes print, without the commands that set the printer up.
///
/// Printers of the PC-8001 use its character set, which is that of JIS X 0201: ASCII with a yen sign in place of the
/// backslash, and katakana from A1h to DFh. The graphic characters that the PC-8001 adds are shown as blanks.
pub fn text(bytes: &[u8]) -> String {
    let characters = bytes.iter().filter_map(|byte| match byte {
        b'\n' => Some('\n'),
        b'\\' => Some('¥'),
        0x20..=0x7E => Some(char::from(*byte)),
        // Unicode has the katakana of JIS X 0201 in the same order, as its halfwidth forms.
        0xA1..=0xDF => char::from_u32(0xFF61 + u32::from(*byte - 0xA1)),
        0x80..=0xA0 | 0xE0..=0xFF => Some(' '),
        // The carriage return makes the printer print the line, which a line feed follows.
        _ => None,
    });
    characters.collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn characters() {
        assert_eq!(
            "hacchi 42 \n¥100 ｱｲｳ \n",
            text(b"hacchi 42 \r\n\\100 \xB1\xB2\xB3\x87\x1B\r\n")
        );
    }
}
