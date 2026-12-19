/// The video output pins of the chip.
///
/// All of them belong to the same character. They change after the rising edge of the character clock, as the data
/// sheet specifies, and remain stable until the next one.
#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Outputs {
    /// Character code (CC0-7)
    pub cc: u8,
    /// Line counter (LC0-3), or color attributes: see [`Outputs::color`]
    pub lc: u8,
    /// Cursor
    pub csr: bool,
    /// Reverse video
    pub rvv: bool,
    /// Video suppression, which blanks the character, but neither the slit lines nor the cursor
    pub vsp: bool,
    /// Slit line 0, which is the vertical line attribute
    pub sl0: bool,
    /// Slit line 12, which is active on the lines where the overline and underline attributes appear
    pub sl12: bool,
    /// Highlight
    pub hlgt: bool,
    /// General purpose attribute
    pub gpa: bool,
    /// Horizontal retrace
    pub hrtc: bool,
    /// Vertical retrace
    pub vrtc: bool,
}

impl Outputs {
    /// Interprets LC0-3 as color attributes, which is only valid in the color mode and outside of the horizontal
    /// retrace.
    ///
    /// There are no dedicated pins for colors: the system configuration of the data sheet shows them branching out of
    /// LC0-3. The schematic of the PC-8001 reveals how they are multiplexed. The line counter is latched at the end of
    /// HSYNC (IC71), and the same pins are latched again for each character (IC55), then used as G, R, B and as
    /// a replacement for GPA when the COLOR signal is active (IC63).
    pub fn color(&self) -> Color {
        Color {
            green: self.lc & 8 != 0,
            red: self.lc & 4 != 0,
            blue: self.lc & 2 != 0,
            general_purpose: self.lc & 1 != 0,
        }
    }
}

/// The color attributes of a character.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Color {
    pub green: bool,
    pub red: bool,
    pub blue: bool,
    /// The general purpose color attribute, which has the same function as GPA on the PC-8001:
    /// it selects semigraphic characters.
    pub general_purpose: bool,
}
