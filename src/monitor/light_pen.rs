/// A PC-8045 pressed against one dot of a monitor. The real pen has a phototransistor and a switch
/// in its tip. On the color display it misses red and black (鈴木雅晴, 月刊マイコン, January 1981,
/// pp. 128–130). Assume it detects any nonzero intensity on a monochrome display.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub(crate) struct LightPen {
    pub position: Option<(usize, usize)>,
    /// LPEN driven directly by the host, independently of the optical sensor.
    pub input: bool,
    pulse: u8,
}

impl LightPen {
    pub(super) fn detect(&mut self, color: u8, monochrome: bool) {
        if color != 0 && (monochrome || color != 2) {
            self.pulse |= 2;
        }
    }

    /// Sample once per eight dots, even for wide text. The measured horizontal correction depends
    /// on the display. Use the five clocks in Suzuki's figure 3, including the video pipeline
    /// and CRT controller. N-BASIC skips the first column in color mode, accounting for the
    /// extra column in the program's correction.
    pub fn clock(&mut self) -> bool {
        let high = self.pulse & 1 != 0;
        self.pulse >>= 1;
        self.input || high
    }
}
