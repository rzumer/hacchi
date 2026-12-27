#[path = "../common/track.rs"]
mod track;

use hacchi::disk::{
    crc, d88, hfe, imd, scp, Density, Disk, Drive, Id, Pulse, Sector, Track, TrackByte,
};
use std::ops::Range;
use track::read_byte;

/// Returns the sectors of a track of the PC-8031-2W: 16 sectors of 256 bytes, numbered from 1.
fn sectors(cylinder: u8, head: u8) -> Vec<Sector> {
    (1..=16)
        .map(|r| Sector {
            id: Id { c: cylinder, h: head, r, n: 1 },
            density: Density::Mfm,
            is_deleted: false,
            has_id_error: false,
            data: Some(((0..256).map(|byte| (byte as u8) ^ r ^ cylinder).collect(), false)),
        })
        .collect()
}

/// Returns sectors of 128 << n bytes, numbered from 1.
fn numbered_sectors(density: Density, count: u8, n: u8) -> Vec<Sector> {
    (1..=count)
        .map(|r| Sector {
            id: Id { c: 0, h: 0, r, n },
            density,
            is_deleted: false,
            has_id_error: false,
            data: Some((vec![r; 128 << n], false)),
        })
        .collect()
}

/// Returns 8 sectors of 256 bytes in FM, numbered from 1.
fn fm_sectors(cylinder: u8, head: u8) -> Vec<Sector> {
    let mut sectors = sectors(cylinder, head);
    sectors.truncate(8);
    sectors.iter_mut().for_each(|sector| sector.density = Density::Fm);
    sectors
}

/// Returns the density of the first sector of a track.
fn density(track: &Track) -> Density {
    track.sectors()[0].density
}

/// Returns the bytes of a track, from the first cell on.
fn bytes(track: &Track) -> Vec<TrackByte> {
    let (cells, density) = (track.cells(), density(track));
    let positions = (0..cells.len()).step_by(density.byte_cells());
    positions.map(|position| read_byte(&cells, density, position)).collect()
}

/// Returns the positions of the ID address marks of a track, in cells.
fn id_marks(track: &Track) -> Vec<usize> {
    let mark = |value| TrackByte { value, is_mark: true };
    let (cells, density) = (track.cells(), density(track));
    let read = |position: usize| read_byte(&cells, density, position);
    let is_id = |&position: &usize| match density {
        Density::Mfm => {
            [0, 16, 32].iter().all(|offset| read(position + offset) == mark(0xA1))
                && read(position + 48).value == 0xFE
        }
        Density::Fm => read(position) == mark(0xFE),
    };
    (0..cells.len()).filter(is_id).collect()
}

/// Returns the distances between the ID fields of a track.
fn id_distances(track: &Track) -> Vec<usize> {
    id_marks(track).windows(2).map(|ids| ids[1] - ids[0]).collect()
}

/// Records a field with its sync bytes from the given cell of an MFM track on, as a disk controller does.
fn write_field(track: &mut Track, position: usize, mark: u8, data: &[u8]) {
    let field = [&[mark], data].concat();
    let crc = crc([&[0xA1; 3][..], &field].concat()).to_be_bytes();
    let sync = [TrackByte { value: 0x00, is_mark: false }; 12];
    let mark = [TrackByte { value: 0xA1, is_mark: true }; 3];
    let field = field.into_iter().chain(crc).map(|value| TrackByte { value, is_mark: false });
    for (index, byte) in sync.into_iter().chain(mark).chain(field).enumerate() {
        track.write(Density::Mfm, (position + index * 16) as u32 * 80, byte);
    }
}

/// Returns an MFM track with another number of bytes, whose last gap is cut short or goes on.
fn resized(track: Track, length: usize) -> Track {
    let mut cells = track.cells();
    let gap = cells[..16].repeat(length.saturating_sub(cells.len() / 16));
    cells.extend(gap);
    Track::from_cells(&cells[..length * 16])
}

/// Makes some cells of a track of the usual length weak.
fn set_weak(track: &mut Track, cells: Range<u32>) {
    let is_other = |pulse: &Pulse| !cells.contains(&(pulse.time / 80));
    let weak = cells.clone().map(|cell| Pulse { time: cell * 80 + 40, is_weak: true });
    let pulses: Vec<_> = track.pulses().filter(is_other).chain(weak).collect();
    *track = Track::from_pulses(pulses);
}

/// The CRC that disk controllers use is CRC-16/IBM-3740, whose check value is 29B1.
#[test]
fn crc_check_value() {
    assert_eq!(0x29B1, crc(*b"123456789"));
}

/// The 16 sectors of 256 bytes of a track take 5952 bytes. They follow 146 bytes, which leaves 152 bytes of Gap 4b in a
/// revolution of 6250 bytes.
#[test]
fn track_layout() {
    let sectors = sectors(3, 1);
    let track = Track::new(Density::Mfm, &sectors);
    let bytes = bytes(&track);
    assert_eq!(6250, bytes.len());
    assert_eq!(sectors, track.sectors());

    // The index address mark follows Gap 4a and the sync bytes, and the first ID address mark follows Gap 1.
    assert_eq!(TrackByte { value: 0xC2, is_mark: true }, bytes[92]);
    assert_eq!(0xFC, bytes[95].value);
    assert_eq!(TrackByte { value: 0xA1, is_mark: true }, bytes[158]);
    assert_eq!(0xFE, bytes[161].value);
    assert!(bytes[6098 - 54..].iter().all(|byte| byte.value == 0x4E));
}

#[test]
fn errors_and_marks() {
    let mut sectors = sectors(0, 0);
    sectors[0].has_id_error = true;
    sectors[0].data = None;
    sectors[1].data.as_mut().unwrap().1 = true;
    sectors[2].is_deleted = true;
    sectors[3].data = None;
    let track = Track::new(Density::Mfm, &sectors);
    assert_eq!(sectors, track.sectors());
}

/// 16 sectors of 128 bytes take 2976 bytes in FM, where an address mark is a single byte. They follow 73 bytes of gaps
/// and the index address mark.
#[test]
fn fm_track() {
    let sectors = numbered_sectors(Density::Fm, 16, 0);
    let track = Track::new(Density::Fm, &sectors);
    assert_eq!(3125 * 32, track.cells().len());
    assert_eq!(sectors, track.sectors());
    let ids: Vec<_> = (0..16).map(|sector| (73 + sector * 186 + 6) * 32).collect();
    assert_eq!(ids, id_marks(&track));
}

/// A track can have sectors in both densities. On 9 of 70 recorded disks for the PC-8801, a sector of 128 bytes in FM
/// follows 16 sectors of 256 bytes in MFM.
#[test]
fn both_densities() {
    let mut sectors = sectors(0, 0);
    let fm_sector = numbered_sectors(Density::Fm, 1, 0).remove(0);
    sectors.push(Sector { id: Id { c: 0, h: 0, r: 17, n: 0 }, ..fm_sector });
    let track = Track::new(Density::Mfm, &sectors);
    assert_eq!(sectors, track.sectors());
    let cells = track.cells();
    assert_eq!(100_000, cells.len());
    // The 6 bytes of zeros before the ID address mark are in FM too, and only have clock bits.
    let is_mark = |&position: &usize| read_byte(&cells, Density::Fm, position).is_mark;
    let id = (0..cells.len()).find(is_mark).unwrap();
    assert_eq!([false, true, false, false].repeat(6 * 8), cells[id - 6 * 32..id]);

    let mut disk = Disk::unformatted(80);
    let hfe = hfe_image(&[[cells, vec![false; 100_000]]]);
    let scp = scp_image(&[flux(&[&track; 3], 1.0, [0; 2])]);
    disk.tracks[0] = Some(track);
    assert_eq!(disk.tracks, d88::read(&d88::write(&disk)).unwrap().tracks[..80]);
    assert_eq!(disk.tracks[..2], hfe::read(&hfe).unwrap().tracks);
    assert_eq!(sectors, scp::read(&scp).unwrap().track(0, 0).unwrap().sectors());
}

/// The bytes F5 and 7E have the same cells in MFM as an ID address mark in FM, but do not make another sector.
#[test]
fn fm_mark_in_mfm() {
    let mut sectors = sectors(0, 0);
    sectors[0].id = Id { c: 0xF5, h: 0x7E, r: 1, n: 1 };
    sectors[1].data = Some(([0xF5, 0x7E].repeat(128), false));
    let track = Track::new(Density::Mfm, &sectors);
    assert_eq!(sectors, track.sectors());
    let mark = TrackByte { value: 0xFE, is_mark: true };
    let cells = track.cells();
    let marks =
        (0..cells.len()).filter(|&position| read_byte(&cells, Density::Fm, position) == mark);
    assert_eq!(1 + 128, marks.count());
}

/// The fields of a track can start at any cell. A sector that contains others is read with its own alignment.
#[test]
fn alignment() {
    // The first sector has 1024 bytes, up to the fourth one.
    let mut sectors = sectors(0, 0);
    sectors[0].id.n = 3;
    let track = Track::new(Density::Mfm, &sectors);
    let ids = id_marks(&track);
    let mut cells = track.cells();
    // The third sector is a bit late, and the data field of the last one is 5 cells early.
    let gap = ids[15] + 18 * 16;
    cells.splice(gap..gap + 5, []);
    let sync = ids[2] - 12 * 16;
    cells.splice(sync..sync, [true, false]);
    let read = Track::from_cells(&cells).sectors();
    assert_eq!(sectors[1..], read[1..]);

    let data = &read[0].data.as_ref().unwrap().0;
    let data_of = |sector: usize| &sectors[sector].data.as_ref().unwrap().0;
    let distance = |sector: usize| (ids[sector] - ids[0]) / 16;
    assert_eq!(data_of(0)[..], data[..256]);
    assert_eq!(data_of(1)[..], data[distance(1)..][..256]);
    let shifted = data_of(2).windows(2).map(|bytes| bytes[0] << 7 | bytes[1] >> 1);
    assert_eq!(shifted.collect::<Vec<_>>(), data[distance(2) + 1..][..255]);
}

/// A D88 image has the whole data of a sector that goes past the index hole.
#[test]
fn d88_index_hole() {
    let mut cells = Track::new(Density::Mfm, &sectors(0, 0)).cells();
    // The index hole is between the fields of the first sector, then in its data field.
    for bytes in [175, 125] {
        cells.rotate_left(bytes * 16);
        let mut disk = Disk::unformatted(84);
        disk.tracks[0] = Some(Track::from_cells(&cells));
        let read = d88::read(&d88::write(&disk)).unwrap();
        let mut read = read.track(0, 0).unwrap().sectors();
        read.sort_by_key(|sector| sector.id.r);
        assert_eq!(sectors(0, 0), read);
    }
}

/// When the sectors do not fit, Gap 3 is shortened down to one byte, then the track is made longer, up to 6956 bytes. A
/// sector of 256 bytes takes 319 bytes with this byte, and the first one follows 146 bytes.
#[test]
fn long_track() {
    for (count, length) in [(17, 6250), (19, 6250), (20, 6526), (21, 6845)] {
        let sectors = numbered_sectors(Density::Mfm, count, 1);
        let track = Track::new(Density::Mfm, &sectors);
        assert_eq!(length * 16, track.cells().len());
        assert_eq!(sectors, track.sectors());
    }
    // Otherwise, it keeps its usual length and the sectors that fit on it. The others have no effect on them, even if
    // one has the ID field of the first sector in its data.
    let mut sectors = numbered_sectors(Density::Mfm, 23, 1);
    sectors[22].id.n = 6;
    sectors[22].data =
        Some(([&[0xA1, 0xA1, 0xA1, 0xFE, 0, 0, 1, 1], &[0; 8184][..]].concat(), true));
    for sectors in [&sectors[..22], &sectors] {
        let track = Track::new(Density::Mfm, sectors);
        assert_eq!(6250 * 16, track.cells().len());
        assert_eq!(sectors[..19], track.sectors());
    }
}

/// Images can have a sector more than once, as the program that read the disk went on for more than a revolution. If
/// there is no room for them all, only the first one of each ID is on the track.
#[test]
fn repeated_sectors() {
    let sectors = numbered_sectors(Density::Mfm, 16, 1);
    let mut repeated = sectors.clone();
    repeated.iter_mut().for_each(|sector| sector.data = Some((vec![0xE5; 256], true)));
    let all = [&sectors[..], &repeated[..2]].concat();
    assert_eq!(all, Track::new(Density::Mfm, &all).sectors());
    let all: Vec<_> = sectors.iter().cloned().zip(repeated).flat_map(<[_; 2]>::from).collect();
    assert_eq!(sectors, Track::new(Density::Mfm, &all).sectors());
}

/// The gap after a sector is that of most recorded disks in MFM, and the one that NEC gives for its size in FM (1984
/// Microcomputer Catalog, p. 6-11). The sectors share the room that is left if there is less.
#[test]
fn sector_gaps() {
    // Without its data and its gap, a sector takes 62 bytes in MFM and 33 in FM. The start of the track and 18 sectors
    // of 256 bytes leave 380 bytes.
    for (density, count, n, distance) in [
        (Density::Mfm, 16, 1, 62 + 256 + 54),
        (Density::Mfm, 18, 1, 62 + 256 + 21),
        (Density::Mfm, 9, 2, 62 + 512 + 84),
        (Density::Mfm, 5, 3, 62 + 1024 + 116),
        (Density::Fm, 16, 0, 33 + 128 + 25),
        (Density::Fm, 8, 1, 33 + 256 + 48),
        (Density::Fm, 4, 2, 33 + 512 + 135),
    ] {
        let distances = id_distances(&Track::new(density, &numbered_sectors(density, count, n)));
        assert_eq!(vec![distance * density.byte_cells(); usize::from(count) - 1], distances);
    }
}

/// The data field of a sector has the size that its size code gives, which is the same from 8 up.
#[test]
fn sector_sizes() {
    for (n, size) in [(0x00, 128), (0x07, 16384), (0x08, 32768), (0xFF, 32768)] {
        let mut sectors = numbered_sectors(Density::Mfm, 1, 0);
        sectors[0].id.n = n;
        let read = Track::new(Density::Mfm, &sectors).sectors();
        assert_eq!(size, read[0].data.as_ref().unwrap().0.len());
    }
}

/// Returns an MFM track of a copy-protected disk, with sectors of 1024 bytes from 1 to 5. The last one goes on over the
/// index hole into the first one. The second one has sectors 6 and 7 of 256 bytes in its data, and sector 6 is cut by
/// sector 7. All of these start a number of cells away from the bytes of the sectors that they are in.
fn overlapping_track(shift: usize) -> Track {
    let mut track = Track::new(Density::Mfm, &numbered_sectors(Density::Mfm, 4, 3));
    let ids = id_marks(&track);
    let mut write_sector = |position: usize, r: u8, n: u8| {
        write_field(&mut track, position, 0xFE, &[0, 0, r, n]);
        write_field(&mut track, position + 44 * 16, 0xFB, &vec![r; 128 << n]);
    };
    write_sector(5600 * 16 + shift, 5, 3);
    write_sector(ids[0] - 12 * 16 + 5 * shift, 1, 3);
    write_sector(ids[1] + 300 * 16 + shift, 6, 1);
    write_sector(ids[1] + 500 * 16 + 3 * shift, 7, 1);
    track
}

/// Sectors can start in the data of another one, at any cell, or the last one can go on over the index hole into the
/// first one. The data that a controller reads from the outer sectors gives the place of the inner ones. Images often
/// have no CRC error for the outer sectors, which have one on the disk.
#[test]
fn overlapping_sectors() {
    for shift in 0..16 {
        let disk = overlapping_track(shift);
        let sectors = disk.sectors();
        let errors = sectors.iter().map(|sector| (sector.id.r, sector.data.as_ref().unwrap().1));
        let expected =
            [(1, false), (2, true), (6, true), (7, false), (3, false), (4, false), (5, true)];
        assert_eq!(expected.to_vec(), errors.collect::<Vec<_>>());

        let mut image = sectors.clone();
        image.iter_mut().for_each(|sector| sector.data.as_mut().unwrap().1 = false);
        let track = Track::new(Density::Mfm, &image);
        assert_eq!(sectors, track.sectors());
        assert_eq!(6250, track.cells().len().div_ceil(16));
        // The distances from sector 2 to sectors 6 and 7, and from the last sector to the first one.
        let distances = |track: &Track| {
            let ids = id_marks(track);
            [ids[2] - ids[1], ids[3] - ids[1], track.cells().len() + ids[0] - ids[6]]
        };
        assert_eq!(distances(&disk), distances(&track));
    }
}

/// The data field of an inner sector can be some cells late, as it was written after its ID field. Its place is known
/// if the data of the outer sector ends after its address mark, by 14 cells here.
#[test]
fn overlapping_data_mark() {
    let mut disk = Track::new(Density::Mfm, &numbered_sectors(Density::Mfm, 1, 3));
    let position = id_marks(&disk)[0] + (48 + 1024 - 1 - 60) * 16;
    write_field(&mut disk, position, 0xFE, &[0, 0, 2, 1]);
    write_field(&mut disk, position + 44 * 16 + 2, 0xFB, &[2; 256]);
    let sectors = disk.sectors();
    assert_eq!(sectors, Track::new(Density::Mfm, &sectors).sectors());
}

/// The data of the outer sector also gives what follows an inner one on the disk. It is not its CRC here, as this
/// sector has 512 bytes on the disk rather than the 256 of its ID field. Of a sector with N = 0, some images only have
/// the first 40 bytes, and the others are not from the disk.
#[test]
fn overlapping_field_sizes() {
    for (n, known) in [(1, 256), (0, 40)] {
        let mut disk = Track::new(Density::Mfm, &numbered_sectors(Density::Mfm, 1, 3));
        let position = id_marks(&disk)[0] + 300 * 16 + 8;
        write_field(&mut disk, position, 0xFE, &[0, 0, 2, n]);
        write_field(&mut disk, position + 44 * 16, 0xFB, &[2; 512]);
        let sectors = disk.sectors();

        let mut image = sectors.clone();
        let (data, has_error) = image[1].data.as_mut().unwrap();
        data[known..].fill(0xE5);
        *has_error = false;
        assert_eq!(sectors, Track::new(Density::Mfm, &image).sectors());
    }
}

/// A sector can be longer than the track, and its end is then read from the start of the track again.
#[test]
fn sector_longer_than_track() {
    let mut disk = Track::new(Density::Mfm, &sectors(0, 0));
    // The first sector, which is at 158 bytes, lies in the data of one of 8192 bytes.
    write_field(&mut disk, 60 * 16, 0xFE, &[0, 0, 17, 6]);
    write_field(&mut disk, 104 * 16 + 3, 0xFB, &[]);
    let sectors = disk.sectors();
    let track = Track::new(Density::Mfm, &sectors);
    assert_eq!(sectors, track.sectors());
    assert_eq!(disk.cells().len(), track.cells().len());
}

/// If an outer sector only gives the clock bits of an ID field, those of another ID can be the same, here with the
/// records F5 and F7. Their CRCs are not, so the sector with the other ID follows the outer one.
#[test]
fn ambiguous_clock_bits() {
    let mut disk = Track::new(Density::Mfm, &numbered_sectors(Density::Mfm, 1, 3));
    let position = id_marks(&disk)[0] + 300 * 16 + 1;
    write_field(&mut disk, position, 0xFE, &[0, 0, 0xF7, 3]);
    write_field(&mut disk, position + 44 * 16, 0xFB, &[]);
    let mut image = disk.sectors();
    image[1].id = Id { c: 0, h: 0, r: 0xF5, n: 2 };
    image[1].data = Some((vec![0xE5; 512], false));
    let track = Track::new(Density::Mfm, &image);
    assert_eq!(vec![(62 + 1024 + 116) * 16], id_distances(&track));
    assert_eq!(image, track.sectors());
}

/// A wrong CRC of an ID field is not in the image, so the sector is found without it.
#[test]
fn overlapping_id_error() {
    for shift in 0..2 {
        let mut disk = Track::new(Density::Mfm, &numbered_sectors(Density::Mfm, 1, 3));
        let position = id_marks(&disk)[0] + 300 * 16 + shift;
        write_field(&mut disk, position, 0xFE, &[0, 0, 2, 1]);
        write_field(&mut disk, position + 44 * 16, 0xFB, &[2; 256]);
        disk.write(
            Density::Mfm,
            (position + 20 * 16) as u32 * 80,
            TrackByte { value: 0x55, is_mark: false },
        );
        let sectors = disk.sectors();
        assert!(sectors[1].has_id_error);
        let track = Track::new(Density::Mfm, &sectors);
        assert_eq!(id_distances(&disk), id_distances(&track));
        assert_eq!(sectors[1..], track.sectors()[1..]);
    }
}

/// Of a sector with N = 0, an image can have what the program that read the disk had in memory. The data of the outer
/// sector shows what the disk has, here also without a data address mark. The outer sector can also go on over the
/// index hole into the inner one.
#[test]
fn unread_inner_sector() {
    for (mark, index_hole) in [(0xFB, 0), (0xFD, 0), (0xFB, 300 * 16)] {
        let mut disk = Track::new(Density::Mfm, &numbered_sectors(Density::Mfm, 1, 3));
        let position = id_marks(&disk)[0] + 300 * 16;
        write_field(&mut disk, position, 0xFE, &[0, 0, 2, 0]);
        write_field(&mut disk, position + 44 * 16, mark, &[2; 128]);
        let mut cells = disk.cells();
        cells.rotate_left(index_hole);
        let sectors = Track::from_cells(&cells).sectors();
        let mut image = sectors.clone();
        let inner = image.iter_mut().find(|sector| sector.id.r == 2).unwrap();
        assert_eq!(mark == 0xFB, inner.data.is_some());
        inner.data = Some((vec![0xE5; 128], false));
        assert_eq!(sectors, Track::new(Density::Mfm, &image).sectors());
    }
}

/// The sector after an unread one keeps its place, even if the outer sector ends before the unread one does.
#[test]
fn place_of_unread_sector() {
    let mut disk = Track::new(Density::Mfm, &numbered_sectors(Density::Mfm, 2, 3));
    let position = id_marks(&disk)[0] + 1000 * 16;
    write_field(&mut disk, position, 0xFE, &[0, 0, 3, 0]);
    write_field(&mut disk, position + 44 * 16, 0xFB, &[3; 128]);
    let mut image = disk.sectors();
    let expected = id_distances(&Track::new(Density::Mfm, &image));
    image[1].data = Some((vec![0xE5; 128], false));
    assert_eq!(expected, id_distances(&Track::new(Density::Mfm, &image)));
}

/// Two sectors an odd number of cells apart can both have zeros in their data before the address marks of a third one,
/// although one of them should have ones there. The marks still follow a byte of zeros.
#[test]
fn zeros_before_address_marks() {
    let mut disk = Track::new(Density::Mfm, &numbered_sectors(Density::Mfm, 1, 3));
    let first = id_marks(&disk)[0];
    for (r, n, position) in [(2, 2, 300 * 16 + 1), (3, 1, 600 * 16)] {
        write_field(&mut disk, first + position, 0xFE, &[0, 0, r, n]);
        write_field(&mut disk, first + position + 44 * 16, 0xFB, &vec![r; 128 << n]);
    }
    let mut image = disk.sectors();
    // The data of the second sector starts 60 bytes after its first sync byte, and the ID field and the data field of
    // the third one, 300 and 344 bytes after it.
    for start in [240, 284] {
        let zeros = &mut image[1].data.as_mut().unwrap().0[start..start + 12];
        assert_eq!([0xFF; 10], zeros[1..11]);
        zeros.fill(0x00);
    }
    let track = Track::new(Density::Mfm, &image);
    assert_eq!(id_distances(&disk), id_distances(&track));
    let cells = track.cells();
    let third = id_marks(&track)[2];
    for mark in [third, third + 44 * 16] {
        assert_eq!([true, false].repeat(8), cells[mark - 16..mark]);
    }
}

/// The data of an outer sector can end in the data address mark of the inner one, which is a few cells after its usual
/// place here.
#[test]
fn data_address_mark_at_end_of_outer_sector() {
    for n in [0, 1] {
        let mut disk = Track::new(Density::Mfm, &numbered_sectors(Density::Mfm, 1, 3));
        // The ID field of the outer sector starts 48 bytes before its data, and that of the inner one, 44 bytes before
        // its data address mark, whose first 32 cells are in the 1024 bytes.
        let position = id_marks(&disk)[0] + (48 + 1024 - 12 - 44 - 2) * 16 - 3;
        write_field(&mut disk, position, 0xFE, &[0, 0, 2, n]);
        write_field(&mut disk, position + 44 * 16 + 3, 0xFB, &vec![2; 128 << n]);
        let sectors = disk.sectors();
        assert_eq!(sectors, Track::new(Density::Mfm, &sectors).sectors());
    }
}

/// Returns a track of 16 sectors, 372 bytes apart. From the third one on, there is one with the record number 3 and the
/// given size code for each of the given bytes, which fills its first 256 bytes. The rest of its data lies over the
/// next sectors.
fn track_with_repeated_sector(n: u8, fillers: &[u8]) -> Track {
    let mut disk = Track::new(Density::Mfm, &sectors(0, 0));
    for (id, &filler) in id_marks(&disk)[2..].iter().zip(fillers) {
        write_field(&mut disk, id - 12 * 16, 0xFE, &[0, 0, 3, n]);
        write_field(&mut disk, id + 32 * 16, 0xFB, &[filler; 256]);
    }
    disk
}

/// A program that looks for a sector by its ID can find the first one of those with this ID each time. The others are
/// then copies of it in the image, and only known from the data of the sectors before them.
#[test]
fn copies_of_repeated_sector() {
    for (n, fillers) in [(2, &[0, 1][..]), (2, &[0, 0]), (3, &[0, 0, 0])] {
        let disk = track_with_repeated_sector(n, fillers);
        let sectors = disk.sectors();
        let mut image = sectors.clone();
        let end = 2 + fillers.len();
        image[2..end].fill(sectors[2].clone());
        let track = Track::new(Density::Mfm, &image);
        assert_eq!(id_distances(&disk), id_distances(&track));
        let read = track.sectors();
        assert_eq!(sectors[..3], read[..3]);
        assert_eq!(sectors[end..], read[end..]);
    }
}

/// The first sector with an ID can also be far from the next one.
#[test]
fn distant_copy_of_repeated_sector() {
    let mut disk = Track::new(Density::Mfm, &numbered_sectors(Density::Mfm, 4, 3));
    for (index, id) in id_marks(&disk)[1..3].iter().enumerate() {
        write_field(&mut disk, id + 300 * 16, 0xFE, &[0, 0, 5, 1]);
        write_field(&mut disk, id + 344 * 16, 0xFB, &[index as u8; 256]);
    }
    let sectors = disk.sectors();
    let mut image = sectors.clone();
    image[4] = image[2].clone();
    assert_eq!([5, 5], [2, 4].map(|sector| image[sector].id.r));
    assert_eq!(sectors, Track::new(Density::Mfm, &image).sectors());
}

/// Two sectors that are the same can be in the data of another one, which ends before the second one here.
#[test]
fn equal_inner_sectors() {
    let mut disk = Track::new(Density::Mfm, &numbered_sectors(Density::Mfm, 1, 3));
    let id = id_marks(&disk)[0];
    for position in [300, 800] {
        write_field(&mut disk, id + position * 16, 0xFE, &[0, 0, 2, 1]);
        write_field(&mut disk, id + (position + 44) * 16, 0xFB, &[2; 256]);
    }
    let sectors = disk.sectors();
    assert_eq!(sectors[1], sectors[2]);
    assert_eq!(sectors, Track::new(Density::Mfm, &sectors).sectors());
}

/// Several sectors in a row can be equal, each in the data of the one before it. None of them is a copy if the last one
/// differs, as its data has the ID field of the next sector.
#[test]
fn equal_sectors_in_a_row() {
    let disk = track_with_repeated_sector(2, &[0; 4]);
    let sectors = disk.sectors();
    assert_eq!([&sectors[2]; 2], [&sectors[3], &sectors[4]]);
    let track = Track::new(Density::Mfm, &sectors);
    assert_eq!(sectors, track.sectors());
    assert_eq!(id_distances(&disk), id_distances(&track));
}

/// An image can have the sectors with the same ID in another order than the disk, which the data of the sector before
/// each of them shows.
#[test]
fn order_of_repeated_sectors() {
    let disk = track_with_repeated_sector(2, &[0, 1, 2]);
    let sectors = disk.sectors();
    let mut image = sectors.clone();
    image.swap(3, 4);
    let track = Track::new(Density::Mfm, &image);
    assert_eq!(id_distances(&disk), id_distances(&track));
    assert_eq!(sectors, track.sectors());
}

/// The data of a sector can have the bytes of an ID field without another sector being there. The data after it is then
/// not that of the sector with this ID, and all sectors fit on the track without overlapping.
#[test]
fn id_field_in_ordinary_data() {
    // The last sector can also have the ID field of the first one, as if it went on over the index hole.
    for (sector, r) in [(0, 2), (15, 1)] {
        let mut sectors = sectors(0, 0);
        let field =
            [&[0xA1, 0xA1, 0xA1, 0xFE, 0, 0, r, 1][..], &[0; 36], &[0xA1, 0xA1, 0xA1, 0xFB]];
        sectors[sector].data.as_mut().unwrap().0[100..148].copy_from_slice(&field.concat());
        let track = Track::new(Density::Mfm, &sectors);
        assert_eq!(sectors, track.sectors());
        assert_eq!(vec![372 * 16; 15], id_distances(&track));
    }
}

/// The data of an inner sector can also differ because the image was changed after the disk was read. The sectors still
/// overlap if they do not fit on the track otherwise, or if the first bytes of this data are the same.
#[test]
fn changed_inner_sector() {
    for (n, byte) in [(4, 0), (1, 100)] {
        let mut disk = Track::new(Density::Mfm, &numbered_sectors(Density::Mfm, 1, 5));
        let position = id_marks(&disk)[0] + 300 * 16;
        write_field(&mut disk, position, 0xFE, &[0, 0, 2, n]);
        write_field(&mut disk, position + 44 * 16, 0xFB, &vec![2; 128 << n]);
        let mut image = disk.sectors();
        image[1].data.as_mut().unwrap().0[byte] = 0xE5;
        let track = Track::new(Density::Mfm, &image);
        assert_eq!(id_distances(&disk), id_distances(&track));
        assert_eq!(image[1..], track.sectors()[1..]);
    }
}

/// Several sectors of a disk can have the same ID. If an image only has one of them, with the next one in its data, the
/// track still has its usual length.
#[test]
fn sector_with_own_id() {
    let mut disk = Track::new(Density::Mfm, &numbered_sectors(Density::Mfm, 1, 4));
    let position = id_marks(&disk)[0] + 600 * 16;
    write_field(&mut disk, position, 0xFE, &[0, 0, 1, 4]);
    let sectors = disk.sectors();
    let track = Track::new(Density::Mfm, &sectors[..1]);
    assert_eq!(6250 * 16, track.cells().len());
    assert_eq!(sectors[0], track.sectors()[0]);
}

/// The last sector goes on over the start of the track if it does not have the first one in its data. Its data begins
/// 842 bytes after the start of the track.
#[test]
fn sector_past_end() {
    let mut sectors = numbered_sectors(Density::Mfm, 3, 1);
    sectors[2].id.n = 6;
    sectors[2].data = Some((vec![3; 8192], true));
    let track = Track::new(Density::Mfm, &sectors);
    assert_eq!(6250 * 16, track.cells().len());
    let read = track.sectors();
    assert_eq!(sectors[..2], read[..2]);
    let (data, has_error) = read[2].data.as_ref().unwrap();
    let length = 6250 - (146 + 2 * 319 + 60);
    assert!(*has_error && data[..length].iter().all(|&byte| byte == 3));
    let start: Vec<u8> = bytes(&track).iter().map(|byte| byte.value).collect();
    assert_eq!(start[..8192 - length], data[length..]);
}

/// Returns a D88 image whose first track has the given sectors: C, H, R and N, the status, and the data.
fn d88_image(sectors: &[([u8; 4], u8, Vec<u8>)]) -> Vec<u8> {
    let mut image = d88::write(&Disk::unformatted(84));
    let offset = image.len() as u32;
    image[0x20..0x24].copy_from_slice(&offset.to_le_bytes());
    for (id, status, data) in sectors {
        image.extend(id);
        image.extend((sectors.len() as u16).to_le_bytes());
        image.extend([0, 0, *status, 0, 0, 0, 0, 0]);
        image.extend((data.len() as u16).to_le_bytes());
        image.extend(data);
    }
    let size = image.len() as u32;
    image[0x1C..0x20].copy_from_slice(&size.to_le_bytes());
    image
}

#[test]
fn d88_round_trip() {
    let mut disk = Disk::unformatted(84);
    for cylinder in 0..40 {
        for head in 0..2 {
            disk.tracks[cylinder * 2 + head] =
                Some(Track::new(Density::Mfm, &sectors(cylinder as u8, head as u8)));
        }
    }
    disk.is_write_protected = true;

    let image = d88::write(&disk);
    // The header, then 80 tracks of 16 sectors of 256 bytes with a header of 16 bytes each.
    assert_eq!(688 + 80 * 16 * (16 + 256), image.len());
    assert_eq!(0x10, image[0x1A]);
    assert_eq!(0x00, image[0x1B]);
    assert_eq!(
        Ok(disk),
        d88::read(&image).map(|mut read| {
            read.tracks.truncate(84);
            read
        })
    );
}

/// The header of a sector in a D88 image has its density, the mark of its data field and a status. The data field of a
/// sector whose ID field has an error is kept.
#[test]
fn d88_sector_headers() {
    for (density, flag) in [(Density::Mfm, 0x00), (Density::Fm, 0x40)] {
        let mut sectors = numbered_sectors(density, 6, 0);
        sectors[1].is_deleted = true;
        sectors[2].data.as_mut().unwrap().1 = true;
        sectors[3].data = None;
        sectors[4].has_id_error = true;
        sectors[5].has_id_error = true;
        sectors[5].data = None;
        let mut disk = Disk::unformatted(164);
        disk.tracks[0] = Some(Track::new(density, &sectors));

        let mut image = d88::write(&disk);
        let mut sectors = &image[688..];
        for (r, mark, status, size) in [
            (1, 0x00, 0x00, 128),
            (2, 0x10, 0x10, 128),
            (3, 0x00, 0xB0, 128),
            (4, 0x00, 0xF0, 0),
            (5, 0x00, 0xA0, 128),
            (6, 0x00, 0xA0, 0),
        ] {
            let header = [0, 0, r, 0, 6, 0, flag, mark, status, 0, 0, 0, 0, 0, size, 0];
            assert_eq!(header, sectors[..16]);
            sectors = &sectors[16 + usize::from(size)..];
        }
        assert!(sectors.is_empty());
        assert_eq!(Ok(&disk), d88::read(&image).as_ref());
        // Some images have 01 for a deleted data address mark.
        image[688 + (16 + 128) + 7] = 0x01;
        image[688 + (16 + 128) + 8] = 0x00;
        assert_eq!(Ok(disk), d88::read(&image));
        // A sector whose ID field was not found is left out.
        image[688 + 8] = 0xE0;
        let sectors = d88::read(&image).unwrap().track(0, 0).unwrap().sectors();
        assert_eq!([2, 3, 4, 5, 6], *sectors.iter().map(|sector| sector.id.r).collect::<Vec<_>>());
    }
}

/// The sectors of an image that a program cannot get from its disk, or gets with other data, are found by comparing
/// them.
#[test]
fn different_sectors() {
    let sectors = numbered_sectors(Density::Mfm, 4, 1);
    let mut disk = Disk::unformatted(4);
    disk.tracks[3] = Some(Track::new(Density::Mfm, &sectors));
    let compare = |sectors: &[Sector]| {
        let differences = disk.compare(&[vec![], vec![], vec![], sectors.to_vec()]);
        differences.iter().map(|(track, id)| (*track, id.r)).collect::<Vec<_>>()
    };
    assert!(compare(&sectors).is_empty());

    let changes: [fn(&mut Sector); 6] = [
        |sector| sector.data.as_mut().unwrap().0[255] ^= 1,
        |sector| sector.data = None,
        |sector| sector.is_deleted = true,
        |sector| sector.has_id_error = true,
        |sector| sector.density = Density::Fm,
        |sector| sector.id.c = 9,
    ];
    for (index, change) in changes.iter().enumerate() {
        let mut image = sectors.clone();
        change(&mut image[2]);
        assert_eq!([(3, 3)], *compare(&image), "{index}");
    }

    // An image can have a sector twice, or without its CRC error. Its data can be shorter or longer, and missing after
    // an ID field with an error.
    let mut image = [&sectors[..], &sectors[1..2]].concat();
    image[0].data.as_mut().unwrap().0.truncate(128);
    image[1].data.as_mut().unwrap().0.push(0);
    image[2].data.as_mut().unwrap().1 = true;
    assert!(compare(&image).is_empty());
    let mut image = sectors.clone();
    image[3].has_id_error = true;
    disk.tracks[3] = Some(Track::new(Density::Mfm, &image));
    image[3].data = None;
    assert!(disk.compare(&[vec![], vec![], vec![], image]).is_empty());
    assert_eq!(1, Disk::unformatted(0).compare(&[sectors[..1].to_vec()]).len());
}

/// An image can have data after a sector whose size is 0. It is not taken for a header, even if it has the number of
/// sectors or a valid status where a header has them.
#[test]
fn d88_unread_sectors() {
    // The programs that made these images wrote 256 bytes if N is over 7.
    for (status, n, size, filler, number) in
        [(0xF0, 1, 256, 0xE5, 8), (0xF0, 3, 1024, 0x00, 0), (0xA0, 0xF5, 256, 0xE5, 8)]
    {
        let mut sectors: Vec<_> = (1..=8).map(|r| ([0, 0, r, 1], 0x00, vec![r; 256])).collect();
        sectors[4] = ([0, 0, 5, n], status, Vec::new());
        let mut image = d88_image(&sectors);
        let disk = d88::read(&image).unwrap();
        assert_eq!(8, disk.track(0, 0).unwrap().sectors().len());

        let mut unread = vec![filler; size];
        unread[4..6].copy_from_slice(&[number, 0]);
        let end = 688 + 4 * (16 + 256) + 16;
        image.splice(end..end, unread);
        let size = image.len() as u32;
        image[0x1C..0x20].copy_from_slice(&size.to_le_bytes());
        assert_eq!(Ok(disk), d88::read(&image));
    }

    // The headers of sectors without data can be 256 bytes apart too.
    let image = d88_image(&vec![([0, 0, 1, 1], 0xF0, Vec::new()); 20]);
    assert_eq!(20, d88::read(&image).unwrap().track(0, 0).unwrap().sectors().len());
}

/// A file can hold several disks. Bytes after the last one that do not begin with the header of another are left out.
#[test]
fn d88_files_with_several_disks() {
    let images = [1, 2, 3].map(|r| d88_image(&[([0, 0, r, 1], 0x00, vec![r; 256])]));
    for rest in [&[0; 1024][..], &[0xE5; 1024], &images[0][..100]] {
        let file = [&images.concat()[..], rest].concat();
        assert_eq!(images.to_vec(), d88::split(&file));
    }
    assert_eq!(vec![&images[0]], d88::split(&images[0]));
    // A file that is no image is left whole, so that it is refused when it is read.
    assert_eq!(vec![&[0xFF; 20]], d88::split(&[0xFF; 20]));
}

/// Some images have 160 tracks rather than 164, and a header that is 16 bytes shorter.
#[test]
fn d88_short_header() {
    let sectors: Vec<_> = (1..=9).map(|r| ([0, 0, r, 0], 0x00, vec![r; 128])).collect();
    let mut image = d88_image(&sectors);
    image[..16].copy_from_slice(b"The name, longer");
    let mut short_image = image.clone();
    short_image.drain(672..688);
    let size = short_image.len() as u32;
    short_image[0x1C..0x20].copy_from_slice(&size.to_le_bytes());
    short_image[0x20..0x24].copy_from_slice(&672u32.to_le_bytes());

    let tracks = d88::read(&short_image).unwrap().tracks;
    assert_eq!(d88::read(&image).unwrap().tracks[..160], tracks);
}

/// D88 images give the type of the disk, whose tracks are 96 per inch for 2DD. A 2D disk can have a few more cylinders
/// than 40.
#[test]
fn d88_track_pitch() {
    for (is_96_tpi, disk_type) in [(false, 0x00), (true, 0x10)] {
        let mut disk = Disk::unformatted(164);
        disk.is_96_tpi = is_96_tpi;
        disk.tracks[85] = Some(Track::new(Density::Mfm, &sectors(42, 1)));
        let image = d88::write(&disk);
        assert_eq!(disk_type, image[0x1B]);
        assert_eq!(Ok(disk), d88::read(&image));
    }
}

/// Images in the other formats are of a drive with 96 tracks per inch if they have a track that no drive with 48
/// reaches.
#[test]
fn track_pitch() {
    let track = Track::new(Density::Mfm, &sectors(0, 0));
    for (cylinder, is_96_tpi) in [(43, false), (44, true)] {
        let blank = vec![false; 100_000];
        let mut cylinders = vec![[blank.clone(), blank.clone()]; cylinder];
        cylinders.push([track.cells(), blank]);
        let hfe = hfe::read(&hfe_image(&cylinders)).unwrap();
        let imd = imd::read(&imd_image(&[&[5, cylinder as u8, 0, 1, 1, 1, 2, 0xE5]])).unwrap();
        let mut tracks = vec![vec![(0, Vec::new()); 3]; cylinder];
        tracks.push(flux(&[&track; 3], 1.0, [0; 2]));
        let scp = scp::read(&scp_image(&tracks)).unwrap();
        assert_eq!([is_96_tpi; 3], [hfe, imd, scp].map(|disk| disk.is_96_tpi));
    }
}

/// Images that are cut short, or of disks that the drives cannot read, are refused.
#[test]
fn d88_errors() {
    let mut image = d88::write(&Disk::unformatted(84));
    assert_eq!(Err(d88::Error::Truncated), d88::read(&image[..100]));
    for disk_type in [0x20, 0x30, 0x40] {
        image[0x1B] = disk_type;
        assert_eq!(Err(d88::Error::DiskType(disk_type)), d88::read(&image));
    }
}

/// A clock of 1 MHz gives 200000 periods per revolution.
#[test]
fn drive_rotation() {
    let mut drive = Drive::new(1_000_000, 2);
    let mut disk = Disk::unformatted(84);
    disk.tracks[0] = Some(Track::new(Density::Mfm, &sectors(0, 0)));
    drive.insert(disk);
    drive.set_motor(true);

    let mut pulses = 0;
    let mut was_index = drive.index();
    for _ in 0..1_000_000 {
        drive.tick();
        pulses += usize::from(drive.index() && !was_index);
        was_index = drive.index();
        if pulses < 2 {
            assert!(!drive.is_ready());
        }
    }
    // One second is 5 revolutions, and the first pulse began with the motor.
    assert_eq!(5, pulses);
    assert!(drive.is_ready());
    drive.set_motor(false);
    assert!(!drive.is_ready());
}

/// A drive gives the pulses of the track under each head, in either half of a clock period, while the disk turns.
#[test]
fn drive_pulses() {
    let mut drive = Drive::new(4_000_000, 2);
    let mut disk = Disk::unformatted(84);
    // A clock period lasts 10 units.
    let pulses = [0, 44, 45, 109, 7_999_999].map(|time| Pulse { time, is_weak: false });
    disk.tracks[1] = Some(Track::from_pulses(pulses));
    drive.insert(disk);
    assert_eq!([false; 2], drive.pulses(1));
    drive.set_motor(true);
    let mut periods = Vec::new();
    for period in 0..800_000 {
        assert_eq!([false; 2], drive.pulses(0));
        if drive.pulses(1) != [false; 2] {
            periods.push((period, drive.pulses(1)));
        }
        drive.tick();
    }
    // The second and the third pulse are less than 1 µs apart, of which the drive only gives the first one.
    let halves = [[true, false], [false, true]];
    assert_eq!([(0, halves[0]), (4, halves[0]), (10, halves[1]), (799_999, halves[1])], *periods);
}

/// INDEX is active for 2 ms from the hole on, and all the time without a disk.
#[test]
fn drive_index() {
    let mut drive = Drive::new(1_000_000, 2);
    assert!(drive.index());
    drive.insert(Disk::unformatted(84));
    drive.set_motor(true);
    for _ in 0..2000 {
        assert!(drive.index());
        drive.tick();
    }
    assert!(!drive.index());
    drive.eject();
    assert!(drive.index());
}

/// Weak pulses come at random in each revolution. A write leaves none.
#[test]
fn drive_weak_pulses() {
    let mut disk = Disk::unformatted(84);
    let mut track = Track::new(Density::Mfm, &sectors(0, 0));
    let written = {
        let mut track = track.clone();
        write_zeros(&mut track);
        track
    };
    // The last one precedes the index hole.
    let weak_cells = [3000 * 16..3064 * 16, 99_999..100_000];
    weak_cells.iter().for_each(|cells| set_weak(&mut track, cells.clone()));
    disk.tracks[0] = Some(track.clone());
    // A clock period lasts as long as a cell.
    let mut drive = Drive::new(500_000, 2);
    drive.insert(disk);
    drive.set_motor(true);

    let mut revolution = || -> Vec<bool> {
        let cells = (0..100_000).map(|_| {
            let has_pulse = drive.pulses(0) != [false; 2];
            // A pulse does not change until the next revolution.
            assert_eq!(has_pulse, drive.pulses(0) != [false; 2]);
            drive.tick();
            has_pulse
        });
        cells.collect()
    };
    let revolutions = [(); 4].map(|()| revolution());
    for (position, cell) in track.cells().into_iter().enumerate() {
        let is_weak = weak_cells.iter().any(|cells| cells.contains(&(position as u32)));
        assert!(is_weak || revolutions.iter().all(|cells| cells[position] == cell));
    }
    for (index, cells) in revolutions.iter().enumerate() {
        let weak_cells = &cells[3000 * 16..3064 * 16];
        let transitions = weak_cells.iter().filter(|&&cell| cell).count();
        assert!((400..624).contains(&transitions));
        assert!(revolutions[..index]
            .iter()
            .all(|other| other[3000 * 16..3064 * 16] != *weak_cells));
    }

    write_zeros(&mut track);
    assert_eq!(written, track);
}

/// Records bytes over all the weak cells of the test above.
fn write_zeros(track: &mut Track) {
    let byte = TrackByte { value: 0x00, is_mark: false };
    (3000..3064).chain([6249]).for_each(|index| track.write(Density::Mfm, index * 16 * 80, byte));
}

#[test]
fn drive_head() {
    for heads in [1, 2] {
        let mut drive = Drive::new(1_000_000, heads);
        assert!(drive.is_track_0());
        drive.step(false);
        assert_eq!(0, drive.cylinder());
        for _ in 0..50 {
            drive.step(true);
        }
        assert_eq!(41, drive.cylinder());
        drive.step(false);
        assert_eq!(40, drive.cylinder());
    }
}

/// The drive has 48 tracks per inch, and finds cylinder 2n of a disk with 96 at cylinder n, as cylinder 0 has the same
/// radius on both (TEAC, table of the FD-55 series).
#[test]
fn drive_track_pitch() {
    let mut disk = Disk::unformatted(164);
    for cylinder in 0..82 {
        disk.tracks[usize::from(cylinder) * 2] =
            Some(Track::new(Density::Mfm, &sectors(cylinder, 0)));
    }
    for (is_96_tpi, spacing) in [(false, 1), (true, 2)] {
        disk.is_96_tpi = is_96_tpi;
        let mut drive = Drive::new(1_000_000, 2);
        drive.insert(disk.clone());
        drive.set_motor(true);
        for cylinder in 0..=40 {
            assert_eq!(cylinder * spacing, drive.track(0).unwrap().sectors()[0].id.c);
            drive.step(true);
        }
        drive.write(1, Density::Mfm, TrackByte { value: 0x00, is_mark: false });
        assert!(drive.disk().unwrap().track(41 * spacing, 1).is_some());
    }
}

#[test]
fn drive_write() {
    let mut drive = Drive::new(1_000_000, 2);
    drive.insert(Disk::unformatted(84));
    drive.set_motor(true);
    drive.write(1, Density::Mfm, TrackByte { value: 0xA1, is_mark: true });
    assert!(drive.is_modified());
    let track = drive.track(1).unwrap();
    assert_eq!(6250 * 16, track.cells().len());
    assert_eq!(
        TrackByte { value: 0xA1, is_mark: true },
        read_byte(&track.cells(), Density::Mfm, 0)
    );

    // A write-protected disk is left alone.
    let mut disk = Disk::unformatted(84);
    disk.is_write_protected = true;
    drive.insert(disk);
    drive.write(0, Density::Mfm, TrackByte { value: 0x00, is_mark: false });
    assert!(drive.track(0).is_none() && !drive.is_modified());
}

/// A drive with one head reads and writes side 0 whatever side is selected, even if the disk has two.
#[test]
fn drive_one_head() {
    let mut drive = Drive::new(1_000_000, 1);
    let mut disk = Disk::unformatted(84);
    let side_1 = Track::new(Density::Mfm, &sectors(0, 1));
    disk.tracks[1] = Some(side_1.clone());
    drive.insert(disk);
    drive.set_motor(true);
    assert!(drive.track(1).is_none());

    drive.write(1, Density::Mfm, TrackByte { value: 0xA1, is_mark: true });
    assert!(drive.track(1).is_some());
    assert_eq!(drive.track(0), drive.track(1));
    assert_eq!(Some(&side_1), drive.disk().unwrap().track(0, 1));
}

/// Returns an IMD image with the given track records.
fn imd_image(tracks: &[&[u8]]) -> Vec<u8> {
    [&b"IMD 1.20: 01/01/2026 00:00:00\r\nComment\x1A"[..], &tracks.concat()].concat()
}

/// An IMD image gives each track its density and its sectors, with their IDs from the maps of the record, deleted
/// marks, data errors and data that could not be read. A track without sectors is unformatted.
#[test]
fn imd_tracks() {
    let data: Vec<u8> = (0..=255).collect();
    #[rustfmt::skip]
    let mfm = [
        &[5, 0, 0x40, 3, 1][..],      // 250 kbit/s MFM, cylinder 0, head 0 with a map of heads, 3 sectors of 256 bytes
        &[2, 1, 3],                   // R
        &[1, 1, 1],                   // H
        &[1], &data,                  // data
        &[4, 0xE5],                   // deleted data, all E5
        &[5], &data,                  // data with an error
    ]
    .concat();
    let no_sectors = [0, 1, 0, 0, 0]; // 500 kbit/s FM, cylinder 1, head 0, as for a track without an ID field
    let fm = [1, 1, 1, 1, 0, 1, 0]; // 300 kbit/s FM, cylinder 1, head 1, a sector of 128 bytes that could not be read
    let disk = imd::read(&imd_image(&[&mfm, &no_sectors, &fm])).unwrap();

    let sectors = disk.track(0, 0).unwrap().sectors();
    assert_eq!(Density::Mfm, sectors[0].density);
    let ids: Vec<_> =
        sectors.iter().map(|sector| (sector.id.c, sector.id.h, sector.id.r, sector.id.n)).collect();
    assert_eq!(vec![(0, 1, 2, 1), (0, 1, 1, 1), (0, 1, 3, 1)], ids);
    assert_eq!(Some((data.clone(), false)), sectors[0].data);
    assert!(sectors[1].is_deleted);
    assert_eq!(Some((vec![0xE5; 256], false)), sectors[1].data);
    assert_eq!(Some((data, true)), sectors[2].data);

    let sectors = disk.track(1, 1).unwrap().sectors();
    assert_eq!((Density::Fm, &None), (sectors[0].density, &sectors[0].data));
    assert!(disk.track(1, 0).is_none());
}

/// Images that are not IMD, that are cut short, or that have tracks of high density are refused.
#[test]
fn imd_errors() {
    assert_eq!(Err(imd::Error::Header), imd::read(b"D88"));
    assert_eq!(Err(imd::Error::Truncated), imd::read(&imd_image(&[&[5, 0, 0, 1, 1, 1, 1, 0]])));
    assert_eq!(Err(imd::Error::Mode(3)), imd::read(&imd_image(&[&[3, 0, 0, 1, 1, 1, 2, 0]])));
    assert_eq!(Err(imd::Error::SizeCode(7)), imd::read(&imd_image(&[&[5, 0, 0, 1, 7, 1, 2, 0]])));
    // The size code FF announces a table of sizes.
    let small_sector = imd_image(&[&[5, 0, 0, 2, 0xFF, 1, 2, 0, 1, 64, 0, 0, 0]]);
    assert_eq!(Err(imd::Error::SectorSize(64)), imd::read(&small_sector));
    assert_eq!(Err(imd::Error::Record(9)), imd::read(&imd_image(&[&[5, 0, 0, 1, 1, 1, 9]])));
}

/// The duration of a revolution at 300 revolutions per minute, in units of 25 ns.
const REVOLUTION: u32 = 8_000_000;

/// Returns a track whose pulses come early and late in turn, by the given time.
fn jittered(track: &Track, shift: u32) -> Track {
    Track::from_pulses((0..).zip(track.pulses()).map(|(index, pulse): (u32, _)| Pulse {
        time: pulse.time + 2 * shift * (index % 2) - shift,
        ..pulse
    }))
}

/// Returns the revolutions of a track in an SCP image: their durations, and the bytes of their intervals. A revolution
/// lasts the given number of times longer than at the nominal speed. Each index pulse between two revolutions comes the
/// given time early or late.
fn flux(revolutions: &[&Track], slowness: f64, delays: [i32; 2]) -> Vec<(u32, Vec<u8>)> {
    let time = |time: i64| (time as f64 * slowness).round() as u32;
    let start = |revolution: usize| revolution as i64 * i64::from(REVOLUTION);
    let pulses = revolutions.iter().enumerate();
    let pulses = pulses.flat_map(|(revolution, track)| {
        track.pulses().map(move |pulse| time(start(revolution) + i64::from(pulse.time)))
    });
    let mut pulses = pulses.peekable();
    let (mut last_pulse, mut last_end) = (0, 0);
    let revolution = |index: usize| {
        let delay = delays.get(index).filter(|_| index + 1 < revolutions.len()).unwrap_or(&0);
        let end = time(start(index + 1) + i64::from(*delay));
        let mut bytes = Vec::new();
        while let Some(time) = pulses.next_if(|&time| time < end) {
            let interval = time - std::mem::replace(&mut last_pulse, time);
            bytes.extend(vec![0; interval as usize / 0x10000 * 2]);
            bytes.extend((interval as u16).to_be_bytes());
        }
        (end - std::mem::replace(&mut last_end, end), bytes)
    };
    (0..revolutions.len()).map(revolution).collect()
}

/// Returns an SCP image of a side of a disk, with three revolutions of each track.
fn scp_image(tracks: &[Vec<(u32, Vec<u8>)>]) -> Vec<u8> {
    let last = tracks.len() as u8 * 2 - 2;
    let mut image = vec![0; 0x2B0];
    image[..8].copy_from_slice(&[b'S', b'C', b'P', 0x25, 0x80, 3, 0, last]);
    for (cylinder, revolutions) in tracks.iter().enumerate() {
        let offset = image.len() as u32;
        image[0x10 + cylinder * 8..][..4].copy_from_slice(&offset.to_le_bytes());
        image.extend([b'T', b'R', b'K', cylinder as u8 * 2]);
        let mut offset = 4 + 3 * 12;
        for (duration, intervals) in revolutions {
            let entry = [*duration, intervals.len() as u32 / 2, offset];
            image.extend(entry.iter().flat_map(|number| number.to_le_bytes()));
            offset += intervals.len() as u32;
        }
        image.extend(revolutions.iter().flat_map(|(_, intervals)| intervals));
    }
    image
}

/// An SCP image gives the time of each pulse of its tracks, at both densities and whatever the speed of the drive that
/// read them.
#[test]
fn scp_tracks() {
    let mut mfm = sectors(0, 0);
    mfm[1].data.as_mut().unwrap().1 = true;
    mfm[2].is_deleted = true;
    mfm[3].data = None;
    mfm[4].has_id_error = true;
    let mfm = jittered(&Track::new(Density::Mfm, &mfm), 12);
    let fm = jittered(&Track::new(Density::Fm, &fm_sectors(1, 0)), 12);
    for slowness in [1.0, 300.0 / 360.0, 1.01] {
        let tracks = [&mfm, &fm].map(|track| flux(&[track; 3], slowness, [0; 2]));
        let disk = scp::read(&scp_image(&tracks)).unwrap();
        for (cylinder, track) in [&mfm, &fm].into_iter().enumerate() {
            let read = disk.track(cylinder as u8, 0).unwrap();
            assert_eq!(track.sectors(), read.sectors());
            assert_eq!(track.pulses().count(), read.pulses().count());
            let tolerance = if slowness == 1.0 { 0 } else { 2 };
            for (pulse, read) in track.pulses().zip(read.pulses()) {
                assert!(pulse.time.abs_diff(read.time) <= tolerance && !read.is_weak);
            }
        }
        assert!(disk.track(0, 1).is_none());
    }
}

/// Where the data separator of a disk unit would not read the pulses of a field without errors, they are evened out.
/// Those of the other fields keep their times. A field can go past the index hole.
#[test]
fn scp_uneven_pulses() {
    let mut sectors = sectors(0, 0);
    sectors[2].data.as_mut().unwrap().1 = true;
    let track = Track::new(Density::Mfm, &sectors);
    let ids = id_marks(&track);
    // The data field of a sector, from the bytes A1 to the CRC.
    let field = |sector: usize| ids[sector] + 44 * 16..ids[sector] + 306 * 16;
    // Pairs of pulses in the second and in the third sector are too far apart, by 1.05 µs. Those in the fifth one come
    // early and late in turn, by 0.375 µs, which the data separator reads.
    let uneven = Track::from_pulses((0..).zip(track.pulses()).map(|(index, pulse): (u32, _)| {
        let is_in = |sector: usize| field(sector).contains(&(pulse.time as usize / 80));
        let time = match index % 8 {
            0 if is_in(1) || is_in(2) => pulse.time - 20,
            1 if is_in(1) || is_in(2) => pulse.time + 22,
            _ if is_in(4) => pulse.time + index % 2 * 30 - 15,
            _ => pulse.time,
        };
        Pulse { time, ..pulse }
    }));
    assert_ne!(sectors[1], uneven.sectors()[1]);
    assert_eq!(sectors[4], uneven.sectors()[4]);

    for index_hole in [0, 800, 3000] {
        // The index hole is at the start of the track, or in the second or the fifth sector.
        let turned = |track: &Track| {
            let time = |time: u32| (time + REVOLUTION - index_hole * 16 * 80) % REVOLUTION;
            let mut pulses: Vec<_> =
                track.pulses().map(|pulse| Pulse { time: time(pulse.time), ..pulse }).collect();
            pulses.sort_by_key(|pulse| pulse.time);
            Track::from_pulses(pulses)
        };
        let [track, uneven] = [&track, &uneven].map(turned);
        let disk = scp::read(&scp_image(&[flux(&[&uneven; 3], 1.0, [0; 2])])).unwrap();
        let read = disk.track(0, 0).unwrap();
        assert_eq!(track.pulses().count(), read.pulses().count());
        for ((pulse, uneven), read) in track.pulses().zip(uneven.pulses()).zip(read.pulses()) {
            let cell = (pulse.time / 80 + index_hole * 16) as usize % 100_000;
            if field(1).contains(&cell) {
                assert!(read.time.abs_diff(pulse.time) <= 4);
            } else {
                assert!(read == uneven || field(1).start - 64 <= cell && cell < field(1).start);
            }
        }
        let find = |r: u8| read.sectors().into_iter().find(|sector| sector.id.r == r).unwrap();
        assert_eq!([&sectors[1], &sectors[4]], [&find(2), &find(5)]);
    }
}

/// The intervals can have a larger unit than the durations of the revolutions, such as 50 ns. A track can also end
/// without transitions, which only its duration shows.
#[test]
fn scp_durations() {
    let track = Track::new(Density::Mfm, &sectors(0, 0));
    let mut cells = track.cells();
    // The gap after the ninth sector.
    cells[(146 + 9 * 372 - 20) * 16..].fill(false);
    for (track, unit) in [(track, 2), (Track::from_cells(&cells), 1)] {
        let mut revolutions = flux(&[&track; 3], 1.0, [0; 2]);
        revolutions.iter_mut().for_each(|(duration, _)| *duration *= unit);
        for count in [3, 1] {
            revolutions[count..].fill((0, Vec::new()));
            let mut image = scp_image(&[revolutions.clone()]);
            image[0x0B] = unit as u8 - 1;
            let read = scp::read(&image).unwrap();
            assert_eq!(id_distances(&track), id_distances(read.track(0, 0).unwrap()));
            assert_eq!(track.sectors(), read.track(0, 0).unwrap().sectors());
        }
    }
}

/// A pulse right between two cells is in the first one.
#[test]
fn pulse_between_cells() {
    let pulses = [40, 319, 599, 960].map(|time| Pulse { time, is_weak: false });
    let cells = Track::from_pulses(pulses).cells();
    let cells: Vec<_> = (0..16).filter(|&cell| cells[cell]).collect();
    // The intervals are 279, 280 and 361 units of 25 ns, and a cell has 80 of them.
    assert_eq!([0, 3, 6, 11], *cells);
}

/// The pulses next to the index hole can come early or late.
#[test]
fn cells_at_index_hole() {
    let mut cells = Track::new(Density::Mfm, &sectors(0, 0)).cells();
    for _ in 0..16 {
        cells.rotate_left(317);
        for shift in [0, 12, 19] {
            let track = Track::from_cells(&cells);
            let pulses: Vec<_> = track.pulses().collect();
            let count = pulses.len();
            let shifted = |first: u32, last: u32| {
                let mut pulses = pulses.clone();
                (pulses[0].time, pulses[count - 1].time) = (first, last);
                Track::from_pulses(pulses).cells()
            };
            let (first, last) = (pulses[0].time, pulses[count - 1].time);
            assert_eq!(cells, shifted(first + shift, last));
            assert_eq!(cells, shifted(first - shift, last + shift));
            assert_eq!(cells, shifted(first, last - shift));
        }
    }
}

/// The revolution with the most sectors without errors is kept.
#[test]
fn scp_revolutions() {
    let track = |errors: &[usize]| {
        let mut sectors = sectors(0, 0);
        errors.iter().for_each(|&sector| sectors[sector].data.as_mut().unwrap().1 = true);
        Track::new(Density::Mfm, &sectors)
    };
    let tracks = [
        [&[3, 4][..], &[], &[5]],
        // Images can have fewer revolutions than their header gives, or one without a transition.
        [&[3, 4], &[5], &[]],
        [&[], &[], &[3]],
    ];
    let mut tracks = tracks.map(|revolutions| {
        let revolutions = revolutions.map(track);
        flux(&revolutions.each_ref(), 1.0, [0; 2])
    });
    tracks[1][2] = (0, Vec::new());
    tracks[2][0] = (REVOLUTION, vec![0; 244]);
    let disk = scp::read(&scp_image(&tracks)).unwrap();
    assert_eq!(sectors(0, 0), disk.track(0, 0).unwrap().sectors());
    let read = disk.track(1, 0).unwrap().sectors();
    let errors = (0..16).filter(|&sector| read[sector].data.as_ref().unwrap().1);
    assert_eq!(vec![5], errors.collect::<Vec<_>>());
    assert_eq!(sectors(0, 0), disk.track(2, 0).unwrap().sectors());
}

/// The cells that change from one revolution to the next are weak in the fields that are read with errors, and in a
/// long run in a gap.
#[test]
fn scp_weak_cells() {
    let mut sectors = sectors(0, 0);
    // The first sector goes on over the next ones, and the third one has a wrong CRC.
    sectors[0].id.n = 3;
    sectors[2].data.as_mut().unwrap().1 = true;
    let track = Track::new(Density::Mfm, &sectors);
    // A sector takes 372 bytes from its sync bytes, and the first one follows 146 bytes.
    let data = |sector: usize| (146 + (sector - 1) * 372 + 60) * 16;
    let noise = data(3) + 100 * 16..data(3) + 140 * 16;
    // The gap after the last sector is the longest one. A run of 128 cells there is not weak.
    let gap = data(16) + 300 * 16;
    let (long_run, short_run) = (gap..gap + 80 * 16, gap + 100 * 16..gap + 108 * 16);
    let revolutions = [0, 1, 2].map(|seed: usize| {
        let mut cells = track.cells();
        let is_transition = |cell: usize| cell % 2 == 1 && (cell * cell * (seed + 3) / 7) % 5 < 3;
        for run in [&noise, &long_run, &short_run] {
            run.clone().for_each(|position| cells[position] = is_transition(position - run.start));
        }
        // Two revolutions have a wrong bit in the fourth sector, and another one in a gap.
        if seed > 0 {
            for position in [data(4) + 50 * 16, data(4) + 280 * 16] {
                let cell = cells[position..].iter().position(|&cell| cell).unwrap();
                cells[position + cell] = false;
            }
        }
        // The noise makes the data separator find a few more or fewer cells.
        cells.splice(noise.start + 100..noise.start + 104, vec![false; 2 + 2 * seed]);
        cells.splice(noise.end - 100..noise.end - 100, vec![false; 2 - 2 * seed.min(1)]);
        cells.resize(100_000, false);
        Track::from_cells(&cells)
    });
    let disk = scp::read(&scp_image(&[flux(&revolutions.each_ref(), 1.0, [0; 2])])).unwrap();
    let read = disk.track(0, 0).unwrap();
    let is_in_gap = |pulse: &Pulse| pulse.time / 80 > gap as u32 - 1000;
    let weak = read.pulses().filter(|pulse| pulse.is_weak);
    let (weak_gap, weak): (Vec<_>, Vec<_>) = weak.partition(is_in_gap);
    for (weak, run) in [(weak, noise), (weak_gap, long_run)] {
        let cells = run.start as u32..run.end as u32 + 4;
        assert!(weak.iter().all(|pulse| cells.contains(&(pulse.time / 80))));
        assert!((run.len() - 32..run.len() + 8).contains(&weak.len()));
    }
    assert_eq!(sectors[3..], read.sectors()[3..]);
}

/// A sector can go past the index hole, which the drive does not always see at the same place. The bytes F5 and 7E of
/// its data, 6 bytes after the hole, have the cells of an address mark in FM.
#[test]
fn scp_index_hole() {
    let mut sectors = sectors(0, 0);
    sectors[0].data.as_mut().unwrap().0[100..102].copy_from_slice(&[0xF5, 0x7E]);
    let mut cells = Track::new(Density::Mfm, &sectors).cells();
    cells.rotate_left(300 * 16);
    let track = jittered(&Track::from_cells(&cells), 12);
    let image = scp_image(&[flux(&[&track; 3], 1.0, [500, 170])]);
    assert_eq!(track.sectors(), scp::read(&image).unwrap().track(0, 0).unwrap().sectors());
}

/// A protected sector of 1024 bytes can go on past the index hole and over the first sector. Its bytes are read as on
/// the disk, whichever revolution is kept and however the index pulses come.
#[test]
fn scp_protected_sector() {
    let mut sectors = sectors(0, 0);
    sectors[15].id.n = 3;
    let track = Track::new(Density::Mfm, &sectors);
    let expected = track.sectors();
    assert_eq!(1024, expected[15].data.as_ref().unwrap().0.len());
    sectors[7].data.as_mut().unwrap().1 = true;
    let worn_track = Track::new(Density::Mfm, &sectors);
    for best in 0..3 {
        let tracks = [0, 1, 2].map(|index| if index == best { &track } else { &worn_track });
        let image = scp_image(&[flux(&tracks, 1.0, [500, -300])]);
        assert_eq!(expected, scp::read(&image).unwrap().track(0, 0).unwrap().sectors());
    }
}

/// The zeros before the first address mark are whole even if the mark comes some cells earlier in the next revolution,
/// here 7, after which the cells of A1 begin in the same way.
#[test]
fn scp_first_mark() {
    let cells = Track::new(Density::Mfm, &sectors(0, 0)).cells();
    let next = [&cells[..40], &cells[47..], &[false; 7]].concat();
    let tracks = [&cells, &next, &cells].map(|cells| Track::from_cells(cells));
    let disk = scp::read(&scp_image(&[flux(&tracks.each_ref(), 1.0, [0; 2])])).unwrap();
    let track = disk.track(0, 0).unwrap();
    let (cells, mark) = (track.cells(), id_marks(track)[0]);
    let zeros = (1..=12).map(|byte| read_byte(&cells, Density::Mfm, mark - byte * 16).value);
    assert_eq!([0; 12], *zeros.collect::<Vec<_>>());
}

/// The cells of a track that a slower drive recorded are shorter.
#[test]
fn scp_long_track() {
    let track = resized(Track::new(Density::Mfm, &sectors(0, 0)), 6307);
    let disk = scp::read(&scp_image(&[flux(&[&track; 3], 1.0, [0; 2])])).unwrap();
    assert_eq!(sectors(0, 0), disk.track(0, 0).unwrap().sectors());
    assert_eq!(track.cells(), disk.track(0, 0).unwrap().cells());
    assert_eq!(6307 * 16, track.cells().len());
}

/// Images that are not SCP, that are cut short, or that have no sector are refused.
#[test]
fn scp_errors() {
    let track = Track::new(Density::Mfm, &sectors(0, 0));
    let image = scp_image(&[flux(&[&track; 3], 1.0, [0; 2])]);
    assert_eq!(Err(scp::Error::Header), scp::read(b"D88"));
    assert_eq!(Err(scp::Error::Truncated), scp::read(&image[..10]));
    assert_eq!(Err(scp::Error::Truncated), scp::read(&image[..image.len() - 1]));
    let mut invalid = image.clone();
    invalid[0x2B0] = b'D';
    assert_eq!(Err(scp::Error::Header), scp::read(&invalid));

    // Cells of 1 µs, as at high density, a duration that is too short, and tracks without a transition, whose
    // revolutions are empty or have intervals of 0.
    let halves = flux(&[&track; 2], 0.5, [0; 2]).into_iter().flat_map(|(_, bytes)| bytes);
    let high_density = (REVOLUTION, halves.collect());
    let short = (1, flux(&[&track; 3], 1.0, [0; 2]).remove(0).1);
    let tracks = [high_density, short, (0, Vec::new()), (REVOLUTION, vec![0; 244])];
    let image = scp_image(&tracks.map(|revolution| vec![revolution; 3]));
    assert_eq!(Err(scp::Error::NoSectors), scp::read(&image));
}

/// A disk that is written as an SCP image has the same pulses when it is read back.
#[test]
fn scp_round_trip() {
    let mut disk = Disk::unformatted(80);
    for cylinder in 0..35 {
        for head in 0..2 {
            let mut sectors = sectors(cylinder, head);
            sectors[1].data.as_mut().unwrap().1 = true;
            sectors[2].is_deleted = true;
            sectors[3].data = None;
            sectors[4].has_id_error = true;
            let track = Track::new(Density::Mfm, &sectors);
            // The lengths of the tracks of a disk that was recorded in other drives.
            let track = resized(track, 6223 + usize::from(cylinder) * 3);
            disk.tracks[usize::from(cylinder * 2 + head)] = Some(jittered(&track, 20));
        }
    }
    disk.tracks[1] = Some(Track::new(Density::Fm, &fm_sectors(0, 1)));
    // A track without pulses in the data of some sectors, for more than the largest interval.
    let mut cells = Track::new(Density::Mfm, &sectors(2, 0)).cells();
    cells[50_000..60_000].fill(false);
    disk.tracks[4] = Some(Track::from_cells(&cells));
    disk.tracks[5] = None;
    let image = scp::write(&disk);
    assert_eq!(Ok(&disk), scp::read(&image).as_ref());
    // The version of the format, a disk of 5¼ inch at double density, a revolution, and the first and the last track.
    assert_eq!([b'S', b'C', b'P', 0x25, 0x80, 1, 0, 79], image[..8]);
    // The revolutions start at the index pulse, and the image is no exact recording and not of a SuperCard Pro.
    assert_eq!([0x89, 0, 0, 0], image[8..12]);
    let sum = image[16..].iter().fold(0u32, |sum, &byte| sum.wrapping_add(byte.into()));
    assert_eq!(sum.to_le_bytes(), image[12..16]);

    disk.is_write_protected = true;
    disk.is_96_tpi = true;
    assert_eq!(Ok(&disk), scp::read(&scp::write(&disk)).as_ref());

    // Tracks that are not formatted keep their pulses too, if they have any.
    disk.tracks[5] = Some(Track::from_cells(&[true, false].repeat(50_000)));
    disk.tracks[79] = Some(Track::from_pulses([]));
    // Pulses next to the index hole, and close ones.
    let pulses = [1, 41, 7_999_960, 7_999_999].map(|time| Pulse { time, is_weak: false });
    disk.tracks[78] = Some(Track::from_pulses(pulses));
    assert_eq!(Ok(&disk), scp::read(&scp::write(&disk)).as_ref());

    // The format cannot give an interval that is a multiple of 65536. The next pulse comes at its time.
    let pulses =
        |times: [u32; 3]| Track::from_pulses(times.map(|time| Pulse { time, is_weak: false }));
    disk.tracks[79] = Some(pulses([0x10000, 0x30000, 0x30100]));
    let read = scp::read(&scp::write(&disk)).unwrap();
    assert_eq!(Some(pulses([0xFFFF, 0x30000, 0x30100])), read.tracks[79]);
    // A disk that was never formatted stays so.
    let blank = scp::write(&Disk::unformatted(0));
    assert_eq!(Ok(Disk::unformatted(80)), scp::read(&blank));
}

/// The image of a disk with weak pulses has a list of them, and a second revolution in which some of them come, for
/// other programs.
#[test]
fn scp_weak_pulses() {
    let mut disk = Disk::unformatted(80);
    let mut sectors = sectors(0, 0);
    // A sector without a CRC error stays as it is if the list is missing.
    sectors[7].data.as_mut().unwrap().1 = true;
    let mut track = Track::new(Density::Mfm, &sectors);
    let position = id_marks(&track)[7] as u32 + 144 * 16;
    let cells = position..position + 40 * 16;
    set_weak(&mut track, cells.clone());
    disk.tracks[0] = Some(track.clone());
    disk.tracks[2] = Some(Track::new(Density::Mfm, &sectors));
    // The last cell of a track.
    let mut track = Track::new(Density::Fm, &fm_sectors(1, 1));
    set_weak(&mut track, 99_999..100_000);
    disk.tracks[3] = Some(track);
    let image = scp::write(&disk);
    assert_eq!(2, image[5]);
    assert_eq!(Ok(&disk), scp::read(&image).as_ref());

    // Another program puts a chunk of its own first.
    let mut extended = image.clone();
    let chunk = [&b"WRSP"[..], &8u32.to_le_bytes(), &[0; 8]].concat();
    let length = u32::from_le_bytes(image[0x2B4..0x2B8].try_into().unwrap()) + 16;
    extended[0x2B4..0x2B8].copy_from_slice(&length.to_le_bytes());
    extended.splice(0x2B8..0x2B8, chunk);
    for entry in extended[0x10..0x2B0].as_chunks_mut().0 {
        let offset = u32::from_le_bytes(*entry);
        *entry = if offset == 0 { offset } else { offset + 16 }.to_le_bytes();
    }
    assert_eq!(Ok(&disk), scp::read(&extended).as_ref());

    // Without the list, the weak pulses are found where the revolutions differ.
    let mut other = image.clone();
    other[0x2B8..0x2BC].copy_from_slice(b"NONE");
    let read = scp::read(&other).unwrap();
    let weak = read.track(0, 0).unwrap().pulses().filter(|pulse| pulse.is_weak);
    let weak: Vec<_> = weak.map(|pulse| pulse.time / 80).collect();
    assert!(weak.iter().all(|cell| cells.contains(cell)));
    assert!(weak.len() > 40 * 16 * 2 / 5);
    assert_eq!(disk.tracks[2], read.tracks[2]);
}

/// Returns an HFE image with the bits of both sides of each cylinder, which have the same length.
fn hfe_image(cylinders: &[[Vec<bool>; 2]]) -> Vec<u8> {
    let mut image = vec![0xFF; 0x400];
    image[..8].copy_from_slice(b"HXCPICFE");
    let count = cylinders.len() as u8;
    image[8..0x15].copy_from_slice(&[0, count, 2, 0, 250, 0, 0, 0, 7, 1, 1, 0, 0xFF]);
    for (cylinder, sides) in cylinders.iter().enumerate() {
        let entry = [image.len() / 512, sides[0].len() / 8 * 2];
        let entry: Vec<u8> = entry.iter().flat_map(|&n| (n as u16).to_le_bytes()).collect();
        image[0x200 + cylinder * 4..][..4].copy_from_slice(&entry);
        for (blocks_0, blocks_1) in sides[0].chunks(256 * 8).zip(sides[1].chunks(256 * 8)) {
            for bits in [blocks_0, blocks_1] {
                let end = image.len() + 256;
                image.extend(
                    bits.chunks(8)
                        .map(|bits| (0..8).fold(0, |byte, bit| byte | u8::from(bits[bit]) << bit)),
                );
                image.resize(end, 0);
            }
        }
    }
    image
}

/// An HFE image gives the bytes of its tracks, at both densities and whatever their length.
#[test]
fn hfe_tracks() {
    let mfm = Track::new(Density::Mfm, &sectors(0, 0));
    let fm = Track::new(Density::Fm, &fm_sectors(0, 1));
    let long = resized(Track::new(Density::Mfm, &sectors(1, 0)), 6307);
    let blank = vec![false; long.cells().len()];
    let image = hfe_image(&[[mfm.cells(), fm.cells()], [long.cells(), blank]]);
    let mut disk = Disk::unformatted(4);
    disk.tracks[..3].clone_from_slice(&[Some(mfm), Some(fm), Some(long)]);
    assert_eq!(Ok(&disk), hfe::read(&image).as_ref());

    // The image is write-protected, and has a single side.
    let mut protected = image.clone();
    (protected[0x14], protected[0x0A]) = (0x00, 1);
    disk.is_write_protected = true;
    disk.tracks[1] = None;
    assert_eq!(Ok(&disk), hfe::read(&protected).as_ref());

    // A track cannot have twice as many cells, or half as many, so its cells last as long as those of the others.
    let cells = [&disk.tracks[0].as_ref().unwrap().cells()[..], &[false; 100_000]].concat();
    for length in [200_000, 88_000] {
        let read =
            hfe::read(&hfe_image(&[[cells[..length].to_vec(), vec![false; length]]])).unwrap();
        let sectors = read.track(0, 0).unwrap().sectors();
        assert_eq!(disk.tracks[0].as_ref().unwrap().sectors()[..7], sectors[..7]);
    }

    // The tracks do not have any cells.
    assert_eq!(Ok(Disk::unformatted(2)), hfe::read(&hfe_image(&[[vec![], vec![]]])));
}

/// The index hole can be anywhere, such as in the middle of an address mark.
#[test]
fn hfe_index_hole() {
    let track = Track::new(Density::Mfm, &sectors(0, 0));
    let id = bytes(&track).iter().position(|byte| byte.value == 0xA1 && byte.is_mark).unwrap();
    for offset in 0..100 {
        let mut cells = track.cells();
        cells.rotate_left(id * 16 - 20 + offset);
        let disk = hfe::read(&hfe_image(&[[cells.clone(), cells]])).unwrap();
        let mut read = disk.track(0, 0).unwrap().sectors();
        read.sort_by_key(|sector| sector.id.r);
        assert_eq!(sectors(0, 0), read);
    }
}

/// Images at 125 kbit/s have cells of 4 µs.
#[test]
fn hfe_single_density() {
    let fm = Track::new(Density::Fm, &fm_sectors(0, 0));
    let bits: Vec<bool> = fm.cells().chunks(2).map(|cells| cells[1]).collect();
    let mut image = hfe_image(&[[bits.clone(), bits]]);
    image[0x0C] = 125;
    assert_eq!(vec![Some(fm); 2], hfe::read(&image).unwrap().tracks);
}

/// Images in version 3 have commands between the cells, among them one where the index pulse starts, which can be
/// anywhere.
#[test]
fn hfe_version_3() {
    let mfm = Track::new(Density::Mfm, &sectors(0, 0));
    let fm = Track::new(Density::Fm, &fm_sectors(0, 1));
    let byte_bits = |byte: u8| (0..8).map(move |bit| byte & 0x80 >> bit != 0);
    // The revolutions do not have a whole number of bytes, and begin in the data of a sector.
    let tracks = [mfm.cells(), fm.cells()].map(|mut cells| {
        cells.truncate(99_997);
        cells.rotate_left(23_992);
        cells
    });
    let sides = [0, 1].map(|head| {
        // The bit rate, and the last 5 cells of a byte.
        let mut side: Vec<bool> = [0xF2, 72, 0xF3, 3].into_iter().flat_map(byte_bits).collect();
        side.extend([false; 3].iter().chain(&tracks[head][..5]));
        for (index, cells) in tracks[head][5..].chunks(8).enumerate() {
            if index % 100 == 0 {
                side.extend([0xF2, 71, 0xF0].into_iter().flat_map(byte_bits));
            }
            // The index pulse is at cell 5 + 9500 * 8 of the image, where the tracks start.
            if index == 9500 {
                side.extend(byte_bits(0xF1));
            }
            // 16 cells of the MFM track are weak, from cell 5 + 3000 * 8 of the image on.
            if head == 0 && matches!(index, 3000 | 3001) {
                side.extend(byte_bits(0xF4));
            } else {
                side.extend(cells);
            }
        }
        // The files of HxC's software can end in the middle of a command.
        side.extend(byte_bits(0xF2));
        side
    });
    let mut image = hfe_image(&[sides]);
    image[..8].copy_from_slice(b"HXCHFEV3");

    let disk = hfe::read(&image).unwrap();
    let weak_cells: Vec<bool> = (0..99_997).map(|cell| (47_997..48_013).contains(&cell)).collect();
    let mfm = Track::from_weak_cells(&mfm.cells()[..99_997], &weak_cells);
    assert_eq!(Some(&mfm), disk.track(0, 0));
    assert_eq!(fm_sectors(0, 1), disk.track(0, 1).unwrap().sectors());
}

/// Images that are not HFE, that are in another version of the format, that are cut short, or that are of high density
/// are refused.
#[test]
fn hfe_errors() {
    let track = Track::new(Density::Mfm, &sectors(0, 0)).cells();
    let image = hfe_image(&[[track.clone(), track]]);
    let changed = |offset: usize, bytes: &[u8]| {
        let mut image = image.clone();
        image[offset..][..bytes.len()].copy_from_slice(bytes);
        hfe::read(&image)
    };
    assert_eq!(Err(hfe::Error::Header), hfe::read(b"D88"));
    assert_eq!(Err(hfe::Error::Version), changed(8, &[1]));
    assert_eq!(Err(hfe::Error::Header), changed(8, &[2]));
    assert_eq!(Err(hfe::Error::BitRate(500)), changed(0x0C, &500u16.to_le_bytes()));
    // The header, the track list or a track ends too early, or a track is after the end.
    for length in [10, 0x202, image.len() - 512] {
        assert_eq!(Err(hfe::Error::Truncated), hfe::read(&image[..length]));
    }
    assert_eq!(Err(hfe::Error::Truncated), changed(0x200, &[0xFF, 0xFF]));

    // The last block of side 1 can be cut short, which only leaves out the end of the last gap here.
    let disk = hfe::read(&image[..0x400 + 25000]).unwrap();
    assert_eq!(sectors(0, 0), disk.track(0, 1).unwrap().sectors());
}
