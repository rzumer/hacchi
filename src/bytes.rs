//! Functions that read little-endian numbers from bytes, for the headers of file formats.

/// Returns the 16-bit number at the given offset, unless the data ends before it does.
pub(crate) fn u16_at(data: &[u8], offset: usize) -> Option<u16> {
    data.get(offset..)?.first_chunk().copied().map(u16::from_le_bytes)
}

/// Returns the 32-bit number at the given offset, unless the data ends before it does.
pub(crate) fn u32_at(data: &[u8], offset: usize) -> Option<u32> {
    data.get(offset..)?.first_chunk().copied().map(u32::from_le_bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers() {
        let data = [0x01, 0x02, 0x03, 0x04, 0x05];
        assert_eq!(Some(0x0504), u16_at(&data, 3));
        assert_eq!(Some(0x0504_0302), u32_at(&data, 1));
        // The data ends in the middle of the number, or before it.
        assert_eq!((None, None), (u16_at(&data, 4), u16_at(&data, 6)));
        assert_eq!((None, None), (u32_at(&data, 2), u32_at(&data, 6)));
    }
}
