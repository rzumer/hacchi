//! The paper of the printer, which is shown as text.

use hacchi::printer::{Mark, Shape};

/// Returns the character that the given code of the printer stands for, if Unicode has it.
///
/// The PC-8023 prints the character set of the PC-8001, which is that of JIS X 0201: ASCII with a yen sign in place
/// of the backslash, and katakana from A1h to DFh. The graphic characters that the PC-8001 adds are left out.
fn character(code: u8) -> Option<char> {
    match code {
        b'\\' => Some('¥'),
        0x20..=0x7E => Some(char::from(code)),
        // Unicode has the katakana of JIS X 0201 in the same order, as its halfwidth forms.
        0xA1..=0xDF => char::from_u32(0xFF61 + u32::from(code - 0xA1)),
        _ => None,
    }
}

/// Returns the text of the given marks, one line for each position of the paper, with spaces for what is not a
/// character.
pub fn text(marks: &[Mark]) -> String {
    let mut marks: Vec<_> = marks.iter().collect();
    marks.sort_by_key(|mark| (mark.y, mark.x));

    let mut text = String::new();
    for line in marks.chunk_by(|first, second| first.y == second.y) {
        let mut length = 0;
        for mark in line {
            let Shape::Character(code) = mark.shape else { continue };
            let column = (mark.x / mark.width()) as usize;
            text.extend(std::iter::repeat_n(' ', column.saturating_sub(length)));
            text.push(character(code).unwrap_or(' '));
            length = column + 1;
        }
        text.push('\n');
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mark(code: u8, column: u32, y: i32) -> Mark {
        Mark {
            shape: Shape::Character(code),
            x: column * 816,
            y,
            dot_width: 102,
            is_enlarged: false,
            is_enhanced: false,
            is_underlined: false,
            is_hiragana: false,
            is_proportional: false,
        }
    }

    #[test]
    fn characters() {
        let marks = [
            mark(0xB1, 6, 24),
            mark(b'h', 0, 0),
            mark(b'i', 1, 0),
            mark(b'\\', 3, 0),
            mark(0x87, 7, 24),
        ];
        assert_eq!("hi ¥\n      ｱ \n", text(&marks));
    }
}
