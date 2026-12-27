//! The layout of a track from the sectors of an image.
//!
//! D88 and IMD images give the sectors of a track in their order, but not their places. They follow each other here in
//! the formats of IBM's System 34 in MFM and System 3740 in FM, which NEC's µPD765A writes (1984 Microcomputer Catalog,
//! p. 6-10 and 6-13), with the gaps of most recorded disks of 5¼ inch.
//!
//! On copy-protected disks, a sector can also start in the data of an earlier one, and the last sectors often go on
//! over the index hole into the first ones. A controller that reads the outer sector does not align itself with the
//! address marks of the inner one, and reads its fields as data, some number of cells away from its own bytes. So the
//! data that an image has for the outer sector gives the place of the inner one to the cell. In 26 flux recordings of
//! such disks, the tracks that are laid out from the data of their sectors have the same distances as the recorded
//! ones.
//!
//! An image gives the data bits of the sectors, which are half of their cells in MFM, and their address marks. The
//! clock bits, the CRCs and the gaps are made here. Where sectors overlap, a cell that one of them gives is only
//! replaced by one that is made here in the byte of zeros before an address mark (see [`Layout::record`]). If the
//! sectors are an odd number of cells apart, each gives the clock bits of the other, and both read as in the image. The
//! clock bits of two ID fields can be the same, so those of their CRCs are compared too.
//!
//! What the data of an outer sector shows is on the disk, while the record of an inner one in the image is only what a
//! program got when it looked for this ID, and some images were changed later. If the two differ, the first of these
//! rules that applies decides:
//! 1. If a later record with the same ID has the data that the disk shows, it goes first, as some images do not have
//!    such records in the order of the disk.
//! 2. If an earlier record is the same, this one is a copy, as a program that looks for an ID can find the same sector
//!    again. If N is 0 in MFM, the record can be what the program had in memory. In both cases, it is not used, and the
//!    sector only has what the disk shows.
//! 3. If the sectors fit on a track of the usual length without this overlap, the outer sector only has the bytes of an
//!    ID field as ordinary data, and the inner one follows the last sector.
//! 4. Otherwise, the image is assumed to have been changed, and the record replaces what the disk shows.
//!
//! If two records in a row are the same and the data of the first one shows the second one, the second one shows a
//! third one in turn. If no different record with this ID follows, the second one is a copy even if nothing differs,
//! and the next sector is assumed to follow at the same distance.

use super::{cells, crc, mark, Density, Id, Sector, TrackByte, TRACK_CELLS};
use std::collections::HashSet;
use std::ops::Range;

/// A cell of a track that is laid out.
#[derive(Clone, Copy)]
struct Cell {
    has_transition: bool,
    /// Whether a sector gives this cell. The others are made here.
    is_known: bool,
}

/// The format of a sector: its density, and the lengths of the gaps in bytes.
struct Format {
    density: Density,
    /// The gap before the index address mark (Gap 4a).
    index: usize,
    /// The gap after it (Gap 1).
    first: usize,
    /// The gap between the ID and data fields of a sector (Gap 2).
    id: usize,
    /// The gap after a sector, by its size code from 0 to 4 (Gap 3).
    data: [usize; 5],
    /// The bytes of zeros before an address mark.
    sync: usize,
    /// The byte that fills the gaps.
    filler: TrackByte,
}

impl Format {
    /// Returns the format of the µPD765A (1984 Microcomputer Catalog, p. 6-13).
    ///
    /// In MFM, Gap 3 is the one of most recorded disks of the PC-8801: 274 of 369 have 54 bytes between 16 sectors of
    /// 256, 17 of 19 have 84 between 9 of 512, and 127 of 169 have 116 between 5 of 1024. These are the values that NEC
    /// gives for disks of 8 and 3½ inches (p. 6-11), and the standard for disks of 5¼ inch gives the first one
    /// (ECMA-70, 2nd edition, 1986, p. 21). The program of one disk needs at least 52 bytes after the first sector. The
    /// firmware of the PC-8031-2W writes 51 (its Format routine at 01E7), which 64 of these disks have too, but an
    /// image does not show it. The two disks whose tracks have room for it have 84 after 2048 bytes. NEC does not allow
    /// sectors of 128 bytes, for which 54 is assumed.
    ///
    /// In FM, Gap 3 is the one that NEC gives for disks of 5¼ inch.
    fn new(density: Density) -> Self {
        let filler = TrackByte::data(if density == Density::Mfm { 0x4E } else { 0xFF });
        match density {
            Density::Mfm => {
                let data = [54, 54, 84, 116, 84];
                Self { density, index: 80, first: 50, id: 22, data, sync: 12, filler }
            }
            Density::Fm => {
                let data = [25, 48, 135, 255, 255];
                Self { density, index: 40, first: 26, id: 11, data, sync: 6, filler }
            }
        }
    }

    /// Returns a gap and the zeros after it, on which the data separator synchronizes before an address mark.
    fn gap(&self, length: usize) -> Vec<TrackByte> {
        let mut bytes = vec![self.filler; length];
        bytes.resize(length + self.sync, TrackByte::data(0x00));
        bytes
    }

    /// Returns the bytes of an address mark, of which some lack clock bits.
    fn address_mark(&self, mark: u8) -> Vec<TrackByte> {
        match self.density {
            Density::Mfm => {
                let is_index = mark == mark::INDEX;
                let sync = if is_index { mark::MFM_INDEX_SYNC } else { mark::MFM_SYNC };
                let sync = TrackByte::mark(sync);
                vec![sync, sync, sync, TrackByte::data(mark)]
            }
            Density::Fm => vec![TrackByte::mark(mark)],
        }
    }

    /// Returns the cells of a field from its address mark to its CRC, which is made wrong if `has_error` is set. The
    /// image gives the first `known` bytes of its data.
    fn field(&self, mark: u8, data: &[u8], known: usize, has_error: bool) -> Vec<Cell> {
        let byte_cells = self.density.byte_cells();
        let mut bytes = self.address_mark(mark);
        let mark_end = bytes.len() * byte_cells;
        bytes.extend(data.iter().copied().map(TrackByte::data));
        let crc = crc(bytes.iter().map(|byte| byte.value));
        let crc = if has_error { !crc } else { crc };
        bytes.extend(crc.to_be_bytes().map(TrackByte::data));
        let mut cells = self.encode(None, &bytes);
        for (position, cell) in cells[..mark_end + known * byte_cells].iter_mut().enumerate() {
            // The last cell of each bit is that of the data.
            cell.is_known = position < mark_end || (position + 1) % (byte_cells / 8) == 0;
        }
        cells
    }

    fn id_field(&self, sector: &Sector) -> Vec<Cell> {
        let Id { c, h, r, n } = sector.id;
        self.field(mark::ID, &[c, h, r, n], 4, sector.has_id_error)
    }

    /// Returns the data field of a sector, if it has one.
    fn data_field(&self, sector: &Sector) -> Option<Vec<Cell>> {
        let (data, has_error) = sector.data.as_ref()?;
        let known = if self.is_short(sector) { data.len().min(40) } else { data.len() };
        let mark = if sector.is_deleted { mark::DELETED_DATA } else { mark::DATA };
        Some(self.field(mark, data, known, *has_error))
    }

    /// Returns whether N is 0 in MFM. The µPD765A only reads 80 bytes of such a sector (see `transfer_size` in
    /// `fdc/execution.rs`), and some images only have the first 40. The rest of their 128 bytes is what the program
    /// that read the disk had in memory, and so are all of them if the controller did not find the data address mark.
    fn is_short(&self, sector: &Sector) -> bool {
        sector.id.n == 0 && self.density == Density::Mfm
    }

    /// Returns the cells of bytes that follow the given cell.
    fn encode(&self, last: Option<&Cell>, bytes: &[TrackByte]) -> Vec<Cell> {
        let mut last_bit = last.is_some_and(|cell| cell.has_transition);
        let mut cells = Vec::with_capacity(bytes.len() * self.density.byte_cells());
        for &byte in bytes {
            let bits = cells::encode(self.density, byte, last_bit);
            last_bit = bits & 1 != 0;
            cells.extend(
                (0..self.density.byte_cells())
                    .rev()
                    .map(|cell| Cell { has_transition: bits >> cell & 1 != 0, is_known: false }),
            );
        }
        cells
    }
}

/// A track on which sectors are laid out one after the other.
struct Layout<'a> {
    /// The format of the last sector, or of the start of the track.
    format: &'a Format,
    cells: Vec<Cell>,
    /// Whether rule 3 above applies.
    is_strict: bool,
    /// The end of the last address mark, after which the next sector is looked for.
    mark_end: usize,
    /// The end of the data that the sectors give, which a CRC made here follows.
    data_end: usize,
    /// The length of Gap 3 after the last sector.
    gap: usize,
    /// The gaps that can be made longer, as the position where bytes can be added, their largest number, and the cells
    /// of such a byte.
    gaps: Vec<(usize, usize, Vec<Cell>)>,
}

impl<'a> Layout<'a> {
    fn new(format: &'a Format, start: Vec<Cell>, is_strict: bool) -> Self {
        let data_end = start.len();
        Self { format, cells: start, is_strict, mark_end: 0, data_end, gap: 0, gaps: Vec::new() }
    }

    /// Adds a byte of a gap, which can be made longer by the given number of bytes.
    fn push_gap(&mut self, missing: usize) {
        let filler = [self.format.filler];
        self.cells.extend(self.format.encode(self.cells.last(), &filler));
        self.gaps.push((self.cells.len(), missing, self.format.encode(None, &filler)));
    }

    /// Lays out the first of the later sectors where the data of an earlier one has its ID field, or else after the
    /// last one. Another one with the same ID can take its place first (rule 1 above).
    fn push(&mut self, format: &'a Format, earlier: &[&Sector], later: &mut [&Sector]) {
        let byte_cells = format.density.byte_cells();
        let first = later[0];
        let place = self.find_id(format, first);
        let matching = later.iter().position(|sector| {
            sector.id == first.id && place.is_none_or(|id| self.has_data(format, id, sector))
        });
        later.swap(0, matching.unwrap_or(0));
        let sector = later[0];

        // Rule 2 above. A sector in the data of an equal one is a copy in any case if no different one with this ID
        // follows.
        let last_data = self.mark_end;
        let length = sector.data.as_ref().map_or(0, |(data, _)| data.len() * byte_cells);
        let is_copy = earlier.last() == Some(&sector)
            && place.is_some_and(|id| id < last_data + length)
            && later.iter().find(|next| **next != sector).is_none_or(|next| next.id != sector.id);
        let is_unread =
            is_copy || matching.is_none() && (format.is_short(sector) || earlier.contains(&sector));
        // Rule 3 above.
        let is_apart = matching.is_none() && !is_unread && self.is_strict;

        let field = format.id_field(sector);
        let id = match place {
            Some(position) if !is_apart => {
                // What follows the data of the earlier sector is not its CRC.
                self.cells.truncate(self.data_end);
                position
            }
            _ => {
                // The µPD765A writes a byte of Gap 3 after the CRC of a sector (NEC, Application Note 8, p. 13), so
                // there is always one.
                if self.mark_end > 0 {
                    self.push_gap(self.gap - 1);
                    self.cells.extend(format.encode(self.cells.last(), &format.gap(0)));
                }
                self.cells.len()
            }
        };
        self.gap = format.data[usize::from(sector.id.n.min(4))];
        self.format = format;
        self.record(id, &field);
        self.mark_end = id + format.address_mark(mark::ID).len() * byte_cells;

        let id_end = id + field.len();
        let gap = format.encode(field.last(), &format.gap(format.id));
        let Some(mut field) = format.data_field(sector) else { return };
        let start = self.data_start(format, id_end, &field);
        let missing = start.saturating_sub(self.cells.len());
        self.cells.extend_from_slice(&gap[gap.len() - missing..]);
        let mark_end = start + format.address_mark(mark::DATA).len() * byte_cells;
        if is_unread {
            // The sector still takes its place. The one after a copy follows at the same distance, after a byte of
            // Gap 3.
            let mut end = start + field.len();
            if is_copy {
                end = mark_end + id - last_data - format.gap(1).len() * byte_cells;
                self.gap = 1;
            }
            let missing = end.saturating_sub(self.cells.len()) / byte_cells;
            self.cells.extend(format.encode(self.cells.last(), &vec![format.filler; missing]));
            field.truncate(mark_end - start);
            // Some of these sectors do not have a data address mark on the disk.
            if !self.agrees(start, &field) {
                return;
            }
        }
        self.record(start, &field);
        self.mark_end = mark_end;
        self.data_end = self.data_end.max(start + field.len() - 2 * byte_cells);
    }

    /// Ends the track. If the last sectors go on over the index hole into the first one, the track ends there, and the
    /// cells that they give after it are returned. The first ID field is assumed to be at the usual distance from the
    /// index hole, which is `index_distance` cells.
    fn finish(&mut self, first: Option<&Sector>, index_distance: usize) -> Option<Vec<Cell>> {
        let first = first.and_then(|first| {
            let format = &Format::new(first.density);
            // Rules 2 and 3 above.
            self.find_id(format, first).filter(|&id| {
                !self.is_strict || format.is_short(first) || self.has_data(format, id, first)
            })
        });
        // A sector can also have the ID of the first one in its data without going on over the index hole. Then the
        // track has no gap yet, and is shorter than a revolution.
        let first = first.filter(|_| !self.gaps.is_empty() || self.data_end > TRACK_CELLS);
        if let Some(position) = first {
            self.cells.truncate(self.data_end);
            let end = position.saturating_sub(index_distance).max(self.mark_end);
            return Some(self.cells.split_off(end));
        }
        // The last gap takes the rest of the track.
        self.push_gap(0);
        None
    }

    /// Records a field after a byte of zeros. The known cells of an earlier sector are kept if they agree with those of
    /// the field. They are its clock bits as the disk has them, or what the disk has after its data, which is not
    /// always its CRC.
    ///
    /// The µPD765A only finds an address mark after zeros, so the disk has them. The data of earlier sectors can
    /// contradict this if it goes over the same place twice, as that of a sector longer than the track does.
    fn record(&mut self, start: usize, field: &[Cell]) {
        let agrees = self.agrees(start, field);
        let (earlier, cells) = self.cells.split_at_mut(start);
        let zeros = self.format.encode(None, &[TrackByte::data(0x00)]);
        for (cell, zero) in earlier.iter_mut().rev().zip(zeros.iter().rev()) {
            cell.has_transition = zero.has_transition;
        }
        for (cell, other) in cells.iter_mut().zip(field) {
            if !(agrees && cell.is_known) {
                *cell = *other;
            }
        }
        let recorded = cells.len().min(field.len());
        self.cells.extend_from_slice(&field[recorded..]);
    }

    /// Returns whether a field has the same cells as the track from the given position on, where both are known.
    fn agrees(&self, start: usize, field: &[Cell]) -> bool {
        self.cells.iter().skip(start).zip(field).all(|(cell, other)| {
            !(cell.is_known && other.is_known) || cell.has_transition == other.has_transition
        })
    }

    /// Returns the position of the ID field of a sector in the data of the earlier ones. In FM, an ID field is shorter
    /// than the 8 bytes that are compared, so it is never found. A single known image has sectors that overlap in FM.
    fn find_id(&self, format: &Format, sector: &Sector) -> Option<usize> {
        let field = format.id_field(sector);
        let (start, crc) = field.split_at_checked(8 * format.density.byte_cells())?;
        // The image does not have the CRC if it is wrong.
        let crc = if sector.has_id_error { &[] } else { crc };
        self.find(self.mark_end..self.cells.len(), start, crc)
    }

    /// Returns the position of a data field after the end of an ID field. It varies by some cells on a disk, as the
    /// data field is written again after the disk is formatted. If the earlier sector ends in the address mark, only
    /// the cells that it has are compared, up to 2 bytes after the usual position. In the known images, data fields
    /// are at most 23 cells after it.
    fn data_start(&self, format: &Format, id_end: usize, field: &[Cell]) -> usize {
        let byte_cells = format.density.byte_cells();
        let gap = format.gap(format.id).len() * byte_cells;
        let usual = id_end + gap;
        let mark = &field[..field.len().min(4 * byte_cells)];
        // The zeros before the mark exclude data that only looks like it. In FM, 4 bytes are the most that `find`
        // takes.
        let zeros = format.encode(None, &[TrackByte::data(0x00)]);
        let sync: Vec<_> = zeros.iter().chain(mark).copied().take(128).collect();
        self.find(id_end..usual + gap, &sync, &[])
            .map(|start| start + byte_cells)
            .or_else(|| (usual..usual + 2 * byte_cells).find(|&start| self.agrees(start, mark)))
            .unwrap_or(usual)
    }

    /// Returns whether the earlier sectors have the data of a sector after its ID field, whose position is given, as
    /// far as they show its data bits. Only the first 8 bytes are compared, as the others can have been changed in the
    /// image.
    fn has_data(&self, format: &Format, id: usize, sector: &Sector) -> bool {
        format.data_field(sector).is_none_or(|field| {
            let start = self.data_start(format, id + format.id_field(sector).len(), &field);
            self.agrees(start, &field[..field.len().min(12 * format.density.byte_cells())])
        })
    }

    /// Returns the position of a field in the known cells of a range, from its first cells. The known cells are its
    /// data bits, or its clock bits if it starts an odd number of cells away from the sector that gives them. In that
    /// case, the clock bits of the given CRC are compared too, as far as they are known.
    fn find(&self, range: Range<usize>, field: &[Cell], crc: &[Cell]) -> Option<usize> {
        let bit = |bits: u64, bit: bool| bits << 1 | u64::from(bit);
        let [clock_bits, data_bits] = [0, 1].map(|first| {
            field.iter().skip(first).step_by(2).fold(0, |bits, cell| bit(bits, cell.has_transition))
        });
        // The last even cells, and the last odd ones, each with whether they are known.
        let mask = u64::MAX >> (64 - field.len() / 2);
        let mut last = [(0, 0); 2];
        let cells = self.cells.get(range.start..)?;
        let end = cells.iter().take(range.len()).enumerate().position(|(index, cell)| {
            let (bits, known) = last[index % 2];
            last[index % 2] =
                (bit(bits, cell.has_transition) & mask, bit(known, cell.is_known) & mask);
            last[index % 2] == (data_bits, mask)
                || last[(index + 1) % 2] == (clock_bits, mask)
                    && cells[index + 1..].iter().zip(crc).step_by(2).all(|(cell, other)| {
                        !cell.is_known || cell.has_transition == other.has_transition
                    })
        })?;
        Some(range.start + end.checked_sub(field.len() - 1)?)
    }
}

/// Returns the cells of a track with the given sectors, from the index hole on.
pub(super) fn cells(density: Density, sectors: &[Sector]) -> Vec<bool> {
    track_cells(density, sectors, true).iter().map(|cell| cell.has_transition).collect()
}

/// Lays out a track. If `is_strict` is set, rule 3 above applies, unless the sectors do not fit on a track of the usual
/// length then.
fn track_cells(density: Density, sectors: &[Sector], is_strict: bool) -> Vec<Cell> {
    let [fm, mfm] = [Density::Fm, Density::Mfm].map(Format::new);
    let format_of = |density| if density == Density::Fm { &fm } else { &mfm };
    // Some disks have longer tracks, which hold more sectors. The firmware of the PC-8031-2W reads a byte in 115 clock
    // periods (from 02FE to 0316), and a byte of an MFM track of the usual length passes in 128, so it can read tracks
    // that are up to 128 / 115 times longer. The same limit is assumed in FM.
    let maximum_length = TRACK_CELLS * 128 / 115;
    let format = format_of(density);
    let start =
        [format.gap(format.index), format.address_mark(mark::INDEX), format.gap(format.first)];
    let usual_start = format.encode(None, &start.concat());
    let index_distance = usual_start.len();
    let lay_out = |start: Vec<Cell>| {
        let mut layout = Layout::new(format, start, is_strict);
        let mut sectors: Vec<_> = sectors.iter().collect();
        for index in 0..sectors.len() {
            let (earlier, later) = sectors.split_at_mut(index);
            layout.push(format_of(later[0].density), earlier, later);
            if layout.mark_end > maximum_length {
                break;
            }
        }
        let start = layout.finish(sectors.first().copied(), index_distance);
        (layout, start)
    };
    let (mut layout, start) = lay_out(usual_start);
    if let Some(start) = start.filter(|_| layout.cells.len() <= maximum_length) {
        // The first sectors are laid out again over what the last ones give after the index hole.
        (layout, _) = lay_out(start);
    }

    let Layout { mut cells, mut gaps, .. } = layout;
    if is_strict && cells.len() > TRACK_CELLS {
        return track_cells(density, sectors, false);
    }
    if cells.len() > maximum_length {
        // An image can have the same sectors again, as the program that read the disk went on for more than a
        // revolution.
        let mut ids = HashSet::new();
        let unique: Vec<_> =
            sectors.iter().filter(|sector| ids.insert(sector.id)).cloned().collect();
        if unique.len() < sectors.len() {
            return track_cells(density, &unique, true);
        }
        // Otherwise, the track has its usual length, and the sectors that fit on it. One that is longer than a track is
        // cut at its end, as it fits on none.
        let is_inside = |gap: &(usize, usize, Vec<Cell>)| gap.0 <= TRACK_CELLS;
        let next = gaps.iter().find(|gap| !is_inside(gap)).map_or(cells.len(), |gap| gap.0);
        gaps.retain(is_inside);
        let end = gaps.last().map_or(0, |gap| gap.0);
        cells.truncate(if next - end > TRACK_CELLS { TRACK_CELLS } else { end });
    }

    // The gaps share the room that is left, and the last one takes the rest.
    let share = TRACK_CELLS.saturating_sub(cells.len()) / gaps.len().max(1);
    let mut added = 0;
    for (index, (position, missing, byte)) in gaps.iter().enumerate() {
        let room = TRACK_CELLS.saturating_sub(cells.len()) / byte.len();
        let length = if index + 1 < gaps.len() { (share / byte.len()).min(*missing) } else { room };
        let position = position + added;
        cells.splice(position..position, byte.repeat(length));
        added += length * byte.len();
    }
    cells
}
