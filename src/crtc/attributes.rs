//! Attributes, which alter the display of characters.

/// The attributes in effect at some point of the screen.
///
/// Monthly Micom (February 1981, pp. 165-168) lists three durations, which apply from the character where an attribute
/// is set:
/// - the vertical line affects a single character
/// - the underline and the overline last until they are reset, or until the end of the row
/// - the others last until they are reset, including over the following rows
///
/// The last point was confirmed by Koichi Yasuoka from row to row on a PC-8001, and by okuyam2y from frame to frame
/// on a PC-8801FH (PC88_MiSTer #229). M88 agrees, but CSCP starts every frame with white characters.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub(crate) struct Attributes {
    pub vertical_line: bool,
    pub underline: bool,
    pub overline: bool,
    pub highlight: bool,
    pub reverse: bool,
    pub blink: bool,
    pub secret: bool,
    pub general_purpose: bool,
    /// Color attributes, in the order of LC3-0: green, red, blue, and general purpose color
    pub color: u8,
}

impl Attributes {
    /// Sets attributes from the code of a character attribute.
    ///
    /// The codes are described by Enri and Monthly Micom (February 1981). They only disagree on the order of colors,
    /// which the latter swaps. That of Enri matches the PC-8001 schematic, where LC3, LC2 and LC1 lead to G, R and B.
    pub fn apply(&mut self, code: u8, color: bool) {
        let bit = |n: u8| code >> n & 1 != 0;

        // Colors and other attributes do not affect each other, so that setting both takes two attributes.
        if color && bit(3) {
            self.color = code >> 4;
            return;
        }

        self.general_purpose = bit(7);
        self.vertical_line = bit(6);
        self.underline = bit(5);
        self.overline = bit(4);
        self.highlight = bit(3);
        self.reverse = bit(2);
        self.blink = bit(1);
        self.secret = bit(0);
    }

    /// Resets the attributes that only affect one character.
    pub fn end_character(&mut self) {
        self.vertical_line = false;
    }

    /// Resets the attributes that do not extend to the next row.
    pub fn end_row(&mut self) {
        self.vertical_line = false;
        self.underline = false;
        self.overline = false;
    }
}

impl Default for Attributes {
    /// The attributes in effect after a RESET command: white characters, as observed by okuyam2y on a PC-8801FH.
    fn default() -> Self {
        Attributes {
            vertical_line: false,
            underline: false,
            overline: false,
            highlight: false,
            reverse: false,
            blink: false,
            secret: false,
            general_purpose: false,
            color: 0b1110,
        }
    }
}

/// A special control character, which takes the place of an attribute.
///
/// It is identified by its column, 60h or E0h according to Enri. okuyam2y observed on a PC-8801FH that any column with
/// bits 6-4 equal to 110 works, but only in the last attribute of a row. M88 only checks the last attribute as well.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub(crate) struct SpecialControl {
    /// Stop transferring rows for the remainder of the frame.
    pub stop_dma: bool,
    /// Suppress the display for the remainder of the frame.
    pub stop_display: bool,
    /// Request an interrupt.
    pub interrupt: bool,
}

impl SpecialControl {
    /// Returns whether the column of an attribute identifies a special control character.
    pub fn is_special_column(column: u8) -> bool {
        column & 0x70 == 0x60
    }
}

impl From<u8> for SpecialControl {
    fn from(code: u8) -> Self {
        SpecialControl {
            stop_dma: code & 1 != 0,
            stop_display: code & 2 != 0,
            interrupt: code & 4 != 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Returns the single attribute set by each bit of a code, from bit 7 to bit 0.
    fn decode(code: u8, color: bool) -> [bool; 8] {
        let mut attributes = Attributes::default();
        attributes.apply(code, color);
        [
            attributes.general_purpose,
            attributes.vertical_line,
            attributes.underline,
            attributes.overline,
            attributes.highlight,
            attributes.reverse,
            attributes.blink,
            attributes.secret,
        ]
    }

    /// The GVUOHRBS code, from Monthly Micom (February 1981, p. 166).
    #[test]
    fn monochrome_code_bits() {
        for n in 0..8 {
            let mut expected = [false; 8];
            expected[7 - n] = true;
            assert_eq!(decode(1 << n, false), expected);
        }
    }

    /// The color code and the GVUO0RBS code, from Enri. Each leaves the attributes set by the other untouched.
    #[test]
    fn color_code_bits() {
        let mut attributes = Attributes::default();
        attributes.apply(0xF7, true);
        assert_eq!(decode(0xF7, true), [true, true, true, true, false, true, true, true]);
        assert_eq!(attributes.color, 0b1110);

        // Bits 2-0 of color codes have no effect (Koichi Yasuoka).
        for code in [0x58, 0x5F] {
            let mut colored = attributes.clone();
            colored.apply(code, true);
            assert_eq!(colored, Attributes { color: 0b0101, ..attributes.clone() });
        }
    }

    /// The durations listed in table 1 of Monthly Micom (February 1981, p. 165).
    #[test]
    fn durations() {
        let mut attributes = Attributes::default();
        attributes.apply(0xFF, false);
        let all = attributes.clone();

        attributes.end_character();
        assert_eq!(attributes, Attributes { vertical_line: false, ..all.clone() });

        attributes.end_row();
        let carried = Attributes { vertical_line: false, underline: false, overline: false, ..all };
        assert_eq!(attributes, carried);
    }

    /// The columns and bits of special control characters, from Enri.
    #[test]
    fn special_control_characters() {
        assert!(SpecialControl::is_special_column(0x60));
        assert!(SpecialControl::is_special_column(0xE0));
        // Reported by okuyam2y on a PC-8801FH
        assert!(SpecialControl::is_special_column(0x6F));
        // Used by N-BASIC to fill unused attributes
        assert!(!SpecialControl::is_special_column(0x50));
        assert!(!SpecialControl::is_special_column(0x80));

        let special = SpecialControl { stop_dma: true, ..Default::default() };
        assert_eq!(SpecialControl::from(1), special);
        let special = SpecialControl { stop_display: true, ..Default::default() };
        assert_eq!(SpecialControl::from(2), special);
        let special = SpecialControl { interrupt: true, ..Default::default() };
        assert_eq!(SpecialControl::from(4), special);
    }
}
