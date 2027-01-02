/// The video output pins of the chip.
///
/// They change after the rising edge of the character clock, as the data sheet specifies, and remain stable until the
/// next one. HRTC and VRTC change two characters before the other outputs, which all belong to the same character.
#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Outputs {
    /// Character code (CC0-7)
    pub cc: u8,
    /// Line counter (LC0-3), or color attributes in the color mode, except between two lines of characters: green, red,
    /// blue and general purpose color from LC3 to LC0
    ///
    /// There are no dedicated pins for colors: the system configuration of the data sheet shows them branching out of
    /// LC0-3. The schematic of the PC-8001 reveals how they are multiplexed. The line counter is latched at the end of
    /// HSYNC (IC71), and the same pins are latched again for each character (IC55), then used as G, R, B and as
    /// a replacement for GPA when the COLOR signal is active (IC63).
    pub lc: u8,
    /// Cursor
    pub csr: bool,
    /// Reverse video
    pub rvv: bool,
    /// Video suppression, which the PC-8001 applies to the character, but neither to the slit lines nor to the cursor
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
