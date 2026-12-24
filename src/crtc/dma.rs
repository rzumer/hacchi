//! DMA requests, which fill one row buffer while the other is displayed.
//!
//! This module holds everything that determines when bytes are requested, since none of it is specified by the
//! documents found so far. The data sheet only states that a row is transferred while the previous one is displayed,
//! and shows that DRQ drops when DACK becomes active and rises when it becomes inactive. The rest is inferred from
//! observations of the PC-8801FH and PC-8801MA2 by okuyam2y, and has not been verified on a PC-8001.

use super::format::{DmaMode, ScreenFormat};

/// Number of character clocks between the beginning of a row and the first request for the next one.
///
/// A row begins with the horizontal retrace that precedes its first line. The first byte reaches the CRTC around
/// 22 clocks later on a PC-8801MA2, in both 15 kHz and 24 kHz modes, according to timings fitted by okuyam2y
/// (PC88_MiSTer #292). The request must come earlier than that, since the DMA controller then takes two character
/// clocks or more to get hold of the bus and to transfer the byte. The value should be considered accurate to a few
/// clocks at best.
///
/// For comparison, the Intel 8275 issues its first request on the first character clock of the row.
const FIRST_REQUEST_DELAY: u8 = 20;

/// A row to transfer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Fetch {
    /// The first row of the next frame
    FirstRow,
    /// The row displayed next within the same frame
    NextRow,
}

/// Returns which row to transfer when the given row begins to be displayed, if any.
///
/// The first row of a frame is transferred while the last row of the previous frame is displayed, so that there is no
/// transfer during the vertical retrace. okuyam2y observed it through the channel address on a PC-8801FH (PC88_MiSTer
/// #265), and the author of "PC-8801 Programing" through the UPDATE flag of the DMA controller, which is cleared by the
/// first transfer of a frame, and was never found to be set during the vertical retrace. N-BASIC also relies on the
/// absence of transfers at the beginning of the vertical retrace on the PC-8001, where it writes the cursor position.
/// 内藤時浩 found that the picture is shifted by about a row on the PC-8001 if software changes the address without
/// stopping the DMA controller (<https://codeknowledge.livedoor.blog/archives/15456428.html>), which this explains.
/// This differs from the Intel 8275, which waits for the last row of the vertical retrace, and from CSCP and MAME,
/// which wait for its end.
///
/// The Intel 8275 does not request blank rows in its own spaced rows mode, and this chip must not do so either:
/// according to Enri, a screen of 25 rows then displays rows 1 to 13 of memory.
pub(crate) fn fetch_at(row: u8, format: &ScreenFormat) -> Option<Fetch> {
    if row + 1 >= format.rows {
        Some(Fetch::FirstRow)
    } else if format.is_row_displayed(row + 1) {
        Some(Fetch::NextRow)
    } else {
        None
    }
}

/// The transfer of a row.
#[derive(Clone, Debug)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub(crate) struct Transfer {
    mode: DmaMode,
    /// Remaining character clocks before the first request
    delay: u8,
    /// Number of bytes received so far
    received: u16,
    /// Number of bytes in the row
    length: u16,
}

impl Transfer {
    pub fn new(format: &ScreenFormat) -> Self {
        Transfer {
            mode: format.dma_mode,
            delay: FIRST_REQUEST_DELAY,
            received: 0,
            length: format.bytes_per_row(),
        }
    }

    /// Advances by one character clock.
    pub fn tick(&mut self) {
        self.delay = self.delay.saturating_sub(1);
    }

    /// Returns the level of DRQ.
    ///
    /// The waveform of the data sheet shows one request per byte, which must be the character mode, as it is described
    /// by Enri to transfer bytes one at a time. The next request then immediately follows the acknowledge cycle.
    /// This is consistent with the behavior of a PC-8801MA2, where the CPU runs between the bytes, with at least 7 clocks
    /// of the DMA controller from one request to the next (okuyam2y, PC88_MiSTer #292).
    ///
    /// In burst mode, all the bytes of a row are transferred at once. The request is assumed to be held until the last
    /// byte is acknowledged, in the manner that the µPD8257 expects for consecutive transfers.
    pub fn is_requested(&self, dack: bool) -> bool {
        let is_last = self.received + 1 == self.length;
        self.delay == 0 && !(dack && (self.mode == DmaMode::Character || is_last))
    }

    /// Returns the position of the byte being received, and moves on to the next one.
    pub fn receive(&mut self) -> u16 {
        self.received += 1;
        self.received - 1
    }

    /// Returns whether the whole row was received.
    pub fn is_complete(&self) -> bool {
        self.received >= self.length
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every row is requested while the previous one is displayed, including the first one (okuyam2y, PC-8801FH).
    #[test]
    fn rows_to_fetch() {
        let format = ScreenFormat::default();
        assert!((0..24).all(|row| fetch_at(row, &format) == Some(Fetch::NextRow)));
        assert_eq!(fetch_at(24, &format), Some(Fetch::FirstRow));
    }

    /// A screen of 25 spaced rows only displays 13 of them (Enri).
    #[test]
    fn spaced_rows_to_fetch() {
        let mut format = ScreenFormat::default();
        format.set_parameter(2, 0xE7);
        let fetched = (0..25).filter_map(|row| fetch_at(row, &format)).count();
        assert_eq!(fetched, 13);
        assert_eq!(fetch_at(0, &format), None);
        assert_eq!(fetch_at(1, &format), Some(Fetch::NextRow));
    }

    /// In character mode, DRQ follows the waveform of the data sheet. In burst mode, it is held until the last byte.
    #[test]
    fn request_level() {
        let mut format = ScreenFormat::default();
        format.set_parameter(0, 0);
        format.set_parameter(4, 0x20);

        for mode in [DmaMode::Character, DmaMode::Burst] {
            format.dma_mode = mode;
            let mut transfer = Transfer::new(&format);
            assert!(!transfer.is_requested(false));
            for _ in 0..FIRST_REQUEST_DELAY {
                transfer.tick();
            }

            assert!(transfer.is_requested(false));
            assert_eq!(transfer.is_requested(true), mode == DmaMode::Burst);
            assert_eq!(transfer.receive(), 0);
            assert!(transfer.is_requested(false));
            assert!(!transfer.is_requested(true));
            assert_eq!(transfer.receive(), 1);
            assert!(transfer.is_complete());
        }
    }
}
