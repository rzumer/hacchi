use hacchi::disk::{crc, d88, hfe, imd, scp, Density, Disk, Drive, Id, Sector, Track, TrackByte};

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
    let density = density(track);
    let positions = (0..track.length()).step_by(density.byte_cells());
    positions.map(|position| track.read(density, position)).collect()
}

/// Returns the cells of a track over one revolution. In FM, the clock and the data of a bit take two cells each, with
/// the transition in the second one.
fn cells(track: &Track) -> Vec<bool> {
    let density = density(track);
    let mut cells = Vec::new();
    let mut last_bit = 0;
    for byte in bytes(track) {
        for bit in (0..8).rev() {
            let data = byte.value >> bit & 1;
            // An address mark lacks the clock bit of bit 2 in A1 and of bit 3 in C2, or those of bits 5 to 3 in FM, of
            // which the index address mark has that of bit 4.
            let clock = match density {
                Density::Mfm if byte.is_mark && bit == if byte.value == 0xA1 { 2 } else { 3 } => 0,
                Density::Mfm => 1 & !(data | last_bit),
                Density::Fm if byte.is_mark && bit == 4 => u8::from(byte.value == 0xFC),
                Density::Fm => u8::from(!byte.is_mark || !matches!(bit, 3 | 5)),
            };
            last_bit = data;
            match density {
                Density::Mfm => cells.extend([clock == 1, data == 1]),
                Density::Fm => cells.extend([false, clock == 1, false, data == 1]),
            }
        }
    }
    cells
}

/// Returns the positions of the ID address marks of a track, in cells.
fn id_marks(track: &Track) -> Vec<usize> {
    let mark = |value| TrackByte { value, is_mark: true };
    let density = density(track);
    let is_id = |&position: &usize| match density {
        Density::Mfm => {
            let bytes = [0, 16, 32].map(|offset| track.read(density, position + offset));
            bytes == [mark(0xA1); 3] && track.read(density, position + 48).value == 0xFE
        }
        Density::Fm => track.read(density, position) == mark(0xFE),
    };
    (0..track.length()).filter(is_id).collect()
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
        track.write(Density::Mfm, position + index * 16, byte);
    }
}

/// Returns an MFM track with another number of bytes, whose last gap is cut short or goes on.
fn resized(track: Track, length: usize) -> Track {
    let mut cells = cells(&track);
    let gap = cells[..16].repeat(length.saturating_sub(cells.len() / 16));
    cells.extend(gap);
    Track::from_cells(&cells[..length * 16])
}

/// The CRC that disk controllers use is CRC-16/IBM-3740, whose check value is 29B1.
#[test]
fn crc_check_value() {
    assert_eq!(0x29B1, crc(*b"123456789"));
}

/// The 16 sectors of 256 bytes of a track take 5904 bytes with the gaps of the PC-8031-2W. They follow 146 bytes, which
/// leaves 200 bytes of Gap 4b in a revolution of 6250 bytes.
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
    assert!(bytes[6050..].iter().all(|byte| byte.value == 0x4E));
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
    assert_eq!(3125 * 32, track.length());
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
    assert_eq!(100_000, track.length());
    // The 6 bytes of zeros before the ID address mark are in FM too, and only have clock bits.
    let is_mark = |&position: &usize| track.read(Density::Fm, position).is_mark;
    let id = (0..track.length()).find(is_mark).unwrap();
    let cells: Vec<bool> = track.cells().collect();
    assert_eq!([false, true, false, false].repeat(6 * 8), cells[id - 6 * 32..id]);

    let mut disk = Disk::unformatted(80);
    let scp = scp_image(&[vec![intervals(&track, 80.0); 3]]);
    disk.tracks[0] = Some(track);
    assert_eq!(disk.tracks, d88::read(&d88::write(&disk)).unwrap().tracks[..80]);
    assert_eq!(Ok(&disk), hfe::read(&hfe::write(&disk)).as_ref());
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
    let marks = (0..track.length()).filter(|&position| track.read(Density::Fm, position) == mark);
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
    let mut cells = cells(&track);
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
    let mut cells = cells(&Track::new(Density::Mfm, &sectors(0, 0)));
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
        assert_eq!(length * 16, track.length());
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
        assert_eq!(6250 * 16, track.length());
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

/// The gap after a sector is the one that NEC gives for its size (1984 Microcomputer Catalog, p. 6-11), and that of the
/// firmware of the PC-8031-2W after 256 bytes in MFM. The sectors share the room that is left if there is less.
#[test]
fn sector_gaps() {
    // Without its data and its gap, a sector takes 62 bytes in MFM and 33 in FM. The start of the track and 18 sectors
    // of 256 bytes leave 380 bytes.
    for (density, count, n, distance) in [
        (Density::Mfm, 16, 1, 62 + 256 + 51),
        (Density::Mfm, 18, 1, 62 + 256 + 21),
        (Density::Mfm, 8, 2, 62 + 512 + 80),
        (Density::Mfm, 4, 3, 62 + 1024 + 240),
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
        assert_eq!(6250, track.length().div_ceil(16));
        // The distances from sector 2 to sectors 6 and 7, and from the last sector to the first one.
        let distances = |track: &Track| {
            let ids = id_marks(track);
            [ids[2] - ids[1], ids[3] - ids[1], track.length() + ids[0] - ids[6]]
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
    assert_eq!(disk.length(), track.length());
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
    assert_eq!(vec![(62 + 1024 + 240) * 16], id_distances(&track));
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
        disk.write(Density::Mfm, position + 20 * 16, TrackByte { value: 0x55, is_mark: false });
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
        let mut cells: Vec<_> = disk.cells().collect();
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
    let cells: Vec<_> = track.cells().collect();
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

/// Returns a track of 16 sectors, 369 bytes apart. From the third one on, there is one with the record number 3 and the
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

        // Each sector of the track can be written and saved.
        let records = image.iter().map(|sector| {
            let Id { c, h, r, n } = sector.id;
            ([c, h, r, n], 0x00, sector.data.as_ref().unwrap().0.clone())
        });
        let image = d88_image(&records.collect::<Vec<_>>());
        let mut disk = d88::read(&image).unwrap();
        for id in id_marks(&track) {
            let mut track = track.clone();
            write_field(&mut track, id + 32 * 16, 0xFB, &[0xE5; 256]);
            disk.tracks[0] = Some(track);
            let saved = d88::read(&d88::update(&image, &disk).unwrap()).unwrap();
            let [written, saved] = [&disk, &saved].map(|disk| disk.track(0, 0).unwrap().sectors());
            assert_eq!(written, saved);
        }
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
        assert_eq!(vec![369 * 16; 15], id_distances(&track));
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
    assert_eq!(6250 * 16, track.length());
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
    assert_eq!(6250 * 16, track.length());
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
    }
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

/// A track that was formatted again is replaced. The name of the disk, the other tracks and a second disk image in the
/// same file stay as they are.
#[test]
fn d88_update() {
    let mut disk = Disk::unformatted(84);
    for head in 0..2 {
        disk.tracks[usize::from(head)] = Some(Track::new(Density::Mfm, &sectors(0, head)));
    }
    let mut image = d88::write(&disk);
    image[..4].copy_from_slice(b"NAME");
    let track_length = 16 * (16 + 256);
    let second = 688 + track_length;
    // A reserved byte in the header of a sector.
    image[second + 9] = 0x77;
    let other = d88::write(&Disk::unformatted(84));
    image.extend(&other);
    assert_eq!(Ok(image.clone()), d88::update(&image, &disk));

    // The first track loses a sector.
    disk.tracks[0] = Some(Track::new(Density::Mfm, &sectors(0, 0)[..15]));
    let updated = d88::update(&image, &disk).unwrap();
    let second_updated = second - (16 + 256);
    assert_eq!(b"NAME", &updated[..4]);
    assert_eq!(&image[second..], &updated[second_updated..]);
    assert_eq!(disk.tracks, d88::read(&updated).unwrap().tracks[..84]);
}

/// A write to a sector does not change the other ones in a D88 image, even if they are not on the track of the disk, or
/// if their headers have something that is not read.
#[test]
fn d88_update_sector() {
    // The first sector has no ID field. The data of sector 17 is shorter than N calls for. The last two do not fit.
    let mut sectors = vec![([0, 0, 0, 1], 0xE0, vec![0; 256])];
    sectors.extend((1..=16).map(|r| ([0, 0, r, 1], 0x00, vec![r; 256])));
    sectors.push(([0, 0, 17, 5], 0xB0, vec![17; 256]));
    sectors.extend([18, 19].map(|r| ([0, 0, r, 3], 0x00, vec![r; 1024])));
    let mut image = d88_image(&sectors);
    let offset = |sector: usize| 688 + sector * (16 + 256);
    // A status that does not describe the disk, and a reserved byte.
    image[offset(2) + 8..][..2].copy_from_slice(&[0xC0, 0x77]);

    let mut disk = d88::read(&image).unwrap();
    assert_eq!(17, disk.track(0, 0).unwrap().sectors().len());
    assert_eq!(Ok(&image), d88::update(&image, &disk).as_ref());

    // The data field follows the ID field and 22 bytes, and the controller is 3 cells late.
    let mut expected = image.clone();
    let track = disk.tracks[0].as_mut().unwrap();
    let ids = id_marks(track);
    for sector in [1, 16] {
        write_field(track, ids[sector - 1] + 32 * 16 + 3, 0xFB, &[0xE5; 256]);
        expected[offset(sector) + 16..][..256].fill(0xE5);
    }
    // The disk can be saved again to the new image.
    for image in [&image, &expected] {
        assert_eq!(Ok(&expected), d88::update(image, &disk).as_ref());
    }
}

/// A write to a sector also changes the data of the sectors that contain it, where the image keeps the rest of their
/// records, and the disk is the same when the new image is read.
#[test]
fn d88_update_overlapping_sectors() {
    for shift in 0..16 {
        let mut disk = Disk::unformatted(84);
        disk.tracks[0] = Some(overlapping_track(shift));
        let mut image = d88::write(&disk);
        // The sizes of sectors 1, 2, 6, 7, 3, 4 and 5. Sector 2 has no CRC error in the image, and a reserved byte.
        let records = |image: &[u8]| {
            let mut records = &image[688..];
            [1024, 1024, 256, 256, 1024, 1024, 1024].map(|size| {
                let (record, rest) = records.split_at(16 + size);
                records = rest;
                record.to_vec()
            })
        };
        image[688 + 16 + 1024 + 8..][..2].copy_from_slice(&[0x00, 0x77]);

        // Sector 7, whose data field the controller writes 22 bytes after its ID field.
        let mut disk = d88::read(&image).unwrap();
        let track = disk.tracks[0].as_mut().unwrap();
        let id = id_marks(track)[3];
        write_field(track, id + 32 * 16 + 1, 0xFB, &[0xE5; 256]);
        let updated = d88::update(&image, &disk).unwrap();
        let read = d88::read(&updated).unwrap();
        assert_eq!(disk.track(0, 0).unwrap().sectors(), read.track(0, 0).unwrap().sectors());
        let (old, new) = (records(&image), records(&updated));
        let are_same = old.iter().zip(&new).map(|(old, new)| old == new).collect::<Vec<_>>();
        assert_eq!(vec![true, false, false, false, true, true, true], are_same);
        assert_eq!(old[1][..16], new[1][..16]);
        assert_eq!([0xE5; 256], new[3][16..]);
        assert_eq!(Ok(&updated), d88::update(&updated, &disk).as_ref());
    }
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

    let disk = d88::read(&short_image).unwrap();
    assert_eq!(d88::read(&image).unwrap().tracks[..160], disk.tracks);
    assert_eq!(Ok(image), d88::update(&short_image, &disk));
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

/// Images in the other formats are of a disk of 96 tracks per inch if they have a track that no drive of 48 reaches.
#[test]
fn track_pitch() {
    let track = Track::new(Density::Mfm, &sectors(0, 0));
    for (cylinder, is_96_tpi) in [(43, false), (44, true)] {
        let mut disk = Disk::unformatted(164);
        disk.tracks[cylinder * 2] = Some(track.clone());
        let hfe = hfe::read(&hfe::write(&disk)).unwrap();
        let imd = imd::read(&imd_image(&[&[5, cylinder as u8, 0, 1, 1, 1, 2, 0xE5]])).unwrap();
        let mut flux = vec![vec![Vec::new(); 3]; cylinder];
        flux.push(vec![intervals(&track, 80.0); 3]);
        let scp = scp::read(&scp_image(&flux)).unwrap();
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

    assert_eq!(Some(0x4E), drive.read(0, Density::Mfm).map(|byte| byte.value));
    assert_eq!(None, drive.read(1, Density::Mfm));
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

/// Weak cells are read at random at each revolution, but do not change until the next one.
#[test]
fn drive_weak_cells() {
    let mut disk = Disk::unformatted(84);
    let mut track = Track::new(Density::Mfm, &sectors(0, 0));
    // The last one precedes the index hole.
    let weak_cells = [3000 * 16..3064 * 16, 99_999..100_000];
    weak_cells.iter().cloned().flatten().for_each(|position| track.set_weak(position));
    let written = Track::from_cells(&track.cells().collect::<Vec<_>>());
    disk.tracks[0] = Some(track);
    let mut drive = Drive::new(500_000, 2);
    drive.insert(disk);
    drive.set_motor(true);

    let mut revolutions = Vec::new();
    for _ in 0..4 {
        let mut bytes = Vec::new();
        for position in 0..100_000 {
            assert_eq!(Some(position), drive.position(0));
            bytes.push(drive.read(0, Density::Mfm).unwrap().value);
            drive.tick();
        }
        // The bits that overlap are the same.
        for position in 0..bytes.len() - 2 {
            assert_eq!(bytes[position] << 1, bytes[position + 2] & 0xFE);
        }
        // The first bit of a byte is its second cell.
        let mut cells: Vec<bool> = bytes.iter().map(|byte| byte & 0x80 != 0).collect();
        cells.rotate_right(1);
        let transitions = cells[weak_cells[0].clone()].iter().filter(|&&cell| cell).count();
        assert!((400..624).contains(&transitions));
        revolutions.push(cells);
    }
    let track = drive.track(0).unwrap();
    for (position, is_weak) in track.weak_cells().enumerate() {
        let is_same = revolutions.iter().all(|cells| cells[position] == revolutions[0][position]);
        assert!(is_same || is_weak);
    }

    // A write leaves none.
    let byte = TrackByte { value: 0x00, is_mark: false };
    let mut track = track.clone();
    (3000..3064).chain([6249]).for_each(|index| track.write(Density::Mfm, index * 16, byte));
    let mut expected = written;
    (3000..3064).chain([6249]).for_each(|index| expected.write(Density::Mfm, index * 16, byte));
    assert_eq!(expected, track);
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
    assert_eq!(6250 * 16, track.length());
    assert_eq!(TrackByte { value: 0xA1, is_mark: true }, track.read(Density::Mfm, 0));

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
    assert_eq!(None, drive.read(1, Density::Mfm));

    let byte = TrackByte { value: 0xA1, is_mark: true };
    drive.write(1, Density::Mfm, byte);
    assert_eq!([Some(byte); 2], [0, 1].map(|head| drive.read(head, Density::Mfm)));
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

/// Returns the intervals of a revolution of a track in an SCP image, with cells of the given duration. Transitions are
/// late and early in turn, by a fifth of a cell. The last one is always late, so that different revolutions can follow
/// one another. The first interval begins before the index hole.
fn intervals(track: &Track, cell: f64) -> Vec<u8> {
    let cells: Vec<bool> = track.cells().collect();
    let mut transitions = Vec::new();
    for index in (0..cells.len()).rev().filter(|&index| cells[index]) {
        let shift = if transitions.len() % 2 == 0 { 0.2 } else { -0.2 };
        transitions.push(f64::round(((index + 1) as f64 + shift) * cell));
    }
    transitions.reverse();
    let last = transitions.last().unwrap() - (cells.len() as f64 * cell).round();
    let previous = std::iter::once(last).chain(transitions.iter().copied());
    let intervals = transitions.iter().zip(previous).map(|(time, previous)| time - previous);
    intervals.flat_map(|interval| (interval as u16).to_be_bytes()).collect()
}

/// Returns an SCP image of a side of a disk, with the intervals of three revolutions of each track.
fn scp_image(tracks: &[Vec<Vec<u8>>]) -> Vec<u8> {
    let last = tracks.len() as u8 * 2 - 2;
    let mut image = vec![0; 0x2B0];
    image[..8].copy_from_slice(&[b'S', b'C', b'P', 0x25, 0x80, 3, 0, last]);
    for (cylinder, revolutions) in tracks.iter().enumerate() {
        let offset = image.len() as u32;
        image[0x10 + cylinder * 8..][..4].copy_from_slice(&offset.to_le_bytes());
        image.extend([b'T', b'R', b'K', cylinder as u8 * 2]);
        let mut offset = 4 + 3 * 12;
        for intervals in revolutions {
            let entry = [8_000_000, intervals.len() / 2, offset];
            image.extend(entry.iter().flat_map(|&number| (number as u32).to_le_bytes()));
            offset += intervals.len();
        }
        image.extend(revolutions.concat());
    }
    image
}

/// An SCP image gives the cells of its tracks, at both densities and whatever the speed of the drive that read them.
#[test]
fn scp_tracks() {
    let mut mfm = sectors(0, 0);
    mfm[1].data.as_mut().unwrap().1 = true;
    mfm[2].is_deleted = true;
    mfm[3].data = None;
    mfm[4].has_id_error = true;
    let mfm = Track::new(Density::Mfm, &mfm);
    let fm = Track::new(Density::Fm, &fm_sectors(1, 0));

    // Cells of 2 µs, which a drive reads in 1.67 µs at 360 revolutions per minute, in units of 25 ns.
    let flux = [intervals(&mfm, 80.0), intervals(&fm, 80.0 * 300.0 / 360.0)];
    let disk = scp::read(&scp_image(&flux.map(|flux| vec![flux; 3]))).unwrap();
    for (cylinder, track) in [mfm, fm].iter().enumerate() {
        // The track starts after the last transition before the index hole.
        let mut cells = cells(track);
        let last = cells.iter().rposition(|&cell| cell).unwrap();
        cells.rotate_left(last + 1);
        let expected = Track::from_cells(&cells);
        assert_eq!(Some(&expected), disk.track(cylinder as u8, 0));
    }
    assert!(disk.track(0, 1).is_none());
}

/// The revolution with the most sectors without errors is kept.
#[test]
fn scp_revolutions() {
    let flux = |errors: &[usize]| {
        let mut sectors = sectors(0, 0);
        errors.iter().for_each(|&sector| sectors[sector].data.as_mut().unwrap().1 = true);
        intervals(&Track::new(Density::Mfm, &sectors), 80.0)
    };
    let image = scp_image(&[
        vec![flux(&[3, 4]), flux(&[]), flux(&[5])],
        // Images can have fewer revolutions than their header gives, or one without a transition.
        vec![flux(&[3, 4]), flux(&[5]), Vec::new()],
        vec![vec![0; 244], flux(&[]), flux(&[3])],
    ]);
    let disk = scp::read(&image).unwrap();
    assert_eq!(sectors(0, 0), disk.track(0, 0).unwrap().sectors());
    let read = disk.track(1, 0).unwrap().sectors();
    let errors = (0..16).filter(|&sector| read[sector].data.as_ref().unwrap().1);
    assert_eq!(vec![5], errors.collect::<Vec<_>>());
    assert_eq!(sectors(0, 0), disk.track(2, 0).unwrap().sectors());
}

/// Cells that change from one revolution to the next are weak, in the fields that are read with errors.
#[test]
fn scp_weak_cells() {
    let mut sectors = sectors(0, 0);
    // The first sector goes on over the next ones, and the third one has a wrong CRC.
    sectors[0].id.n = 3;
    sectors[2].data.as_mut().unwrap().1 = true;
    let track = Track::new(Density::Mfm, &sectors);
    // A sector takes 369 bytes from its sync bytes, and the first one follows 146 bytes.
    let data = |sector: usize| (146 + (sector - 1) * 369 + 60) * 16;
    let noise = data(3) + 100 * 16..data(3) + 140 * 16;
    let revolution = |seed: usize| {
        let mut cells = cells(&track);
        // The number of cells of the weak area changes too.
        let noise_cells = (0..noise.len() - 8 + 8 * seed)
            .map(|cell| cell % 2 == 1 && (cell * cell * (seed + 3) / 7) % 5 < 3);
        cells.splice(noise.clone(), noise_cells);
        // Two revolutions have a wrong bit in the fourth sector, and another one in a gap.
        if seed > 0 {
            for position in [data(4) + 50 * 16, data(4) + 280 * 16] {
                let cell = cells[position..].iter().position(|&cell| cell).unwrap();
                cells[position + cell] = false;
            }
        }
        let cells = Track::from_cells(&cells);
        intervals(&cells, 80.0)
    };
    let disk = scp::read(&scp_image(&[(0..3).map(revolution).collect()])).unwrap();
    let read = disk.track(0, 0).unwrap();
    let weak_cells: Vec<bool> = read.weak_cells().collect();
    // The track starts a few cells late, after the last transition before the index hole.
    assert!(!weak_cells[..noise.start - 4].contains(&true));
    assert!(!weak_cells[noise.end + 4..].contains(&true));
    let count = weak_cells.iter().filter(|&&is_weak| is_weak).count();
    assert!((noise.len() - 32..noise.len() + 8).contains(&count));
    assert_eq!(sectors[3..], read.sectors()[3..]);
}

/// A sector can go past the index hole, which the drive does not always see at the same cell. The bytes F5 and 7E of
/// its data, 6 bytes after the hole, have the cells of an address mark in FM.
#[test]
fn scp_index_hole() {
    let mut sectors = sectors(0, 0);
    sectors[0].data.as_mut().unwrap().0[100..102].copy_from_slice(&[0xF5, 0x7E]);
    let mut cells = cells(&Track::new(Density::Mfm, &sectors));
    cells.rotate_left(300 * 16);
    let track = Track::from_cells(&cells);
    let flux = intervals(&track, 80.0);
    let (length, flux) = (flux.len(), flux.repeat(3));
    let index_holes = [0, length + 6, 2 * length + 2, 3 * length];
    let revolutions = index_holes.windows(2).map(|ends| flux[ends[0]..ends[1]].to_vec());
    let disk = scp::read(&scp_image(&[revolutions.collect()])).unwrap();
    assert_eq!(track.sectors(), disk.track(0, 0).unwrap().sectors());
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
        let flux = [0, 1, 2]
            .map(|index| intervals(if index == best { &track } else { &worn_track }, 80.0));
        let ends = [flux[0].len(), flux[0].len() + flux[1].len()];
        let flux = flux.concat();
        let index_holes = [0, ends[0] + 6, ends[1] - 4, flux.len()];
        let revolutions = index_holes.windows(2).map(|ends| flux[ends[0]..ends[1]].to_vec());
        let disk = scp::read(&scp_image(&[revolutions.collect()])).unwrap();
        assert_eq!(expected, disk.track(0, 0).unwrap().sectors());
    }
}

/// The zeros before the first address mark are whole even if the mark comes some cells earlier in the next revolution,
/// here 7, after which the cells of A1 begin in the same way.
#[test]
fn scp_first_mark() {
    let cells = cells(&Track::new(Density::Mfm, &sectors(0, 0)));
    let next = [&cells[..40], &cells[47..]].concat();
    let revolutions =
        [&cells, &next, &cells].map(|cells| intervals(&Track::from_cells(cells), 80.0));
    let disk = scp::read(&scp_image(&[revolutions.to_vec()])).unwrap();
    let track = disk.track(0, 0).unwrap();
    let mark = id_marks(track)[0];
    let zeros: Vec<u8> =
        (1..=12).map(|byte| track.read(Density::Mfm, mark - byte * 16).value).collect();
    assert_eq!([0; 12], *zeros);
}

/// A track that is longer than at 300 revolutions per minute keeps its length.
#[test]
fn scp_long_track() {
    let mut flux = intervals(&Track::new(Density::Mfm, &sectors(0, 0)), 80.0);
    // 73728 units without a transition, which take 57.6 bytes.
    flux.extend([0x00, 0x00, 0x20, 0x00]);
    let disk = scp::read(&scp_image(&[vec![flux; 3]])).unwrap();
    let track = disk.track(0, 0).unwrap();
    assert_eq!(sectors(0, 0), track.sectors());
    assert_eq!(6307, track.length() / 16);
}

/// Images that are not SCP, that are cut short, or that have no sector are refused.
#[test]
fn scp_errors() {
    let flux = intervals(&Track::new(Density::Mfm, &sectors(0, 0)), 80.0);
    let image = scp_image(&[vec![flux.clone(); 3]]);
    assert_eq!(Err(scp::Error::Header), scp::read(b"D88"));
    assert_eq!(Err(scp::Error::Truncated), scp::read(&image[..10]));
    assert_eq!(Err(scp::Error::Truncated), scp::read(&image[..image.len() - 1]));
    let mut invalid = image.clone();
    invalid[0x2B0] = b'D';
    assert_eq!(Err(scp::Error::Header), scp::read(&invalid));

    // Cells of 1 µs, as at high density, and tracks without a transition, whose revolutions are empty or have intervals
    // of 0.
    let flux = [flux.clone(), flux].concat();
    let image = scp_image(&[vec![flux; 3], vec![Vec::new(); 3], vec![vec![0; 244]; 3]]);
    assert_eq!(Err(scp::Error::NoSectors), scp::read(&image));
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
    let blank = vec![false; long.length()];
    let image = hfe_image(&[[cells(&mfm), cells(&fm)], [cells(&long), blank]]);
    let mut disk = Disk::unformatted(4);
    disk.tracks[..3].clone_from_slice(&[Some(mfm), Some(fm), Some(long)]);
    assert_eq!(Ok(&disk), hfe::read(&image).as_ref());

    // The image is write-protected, and has a single side.
    let mut protected = image.clone();
    (protected[0x14], protected[0x0A]) = (0x00, 1);
    disk.is_write_protected = true;
    disk.tracks[1] = None;
    assert_eq!(Ok(&disk), hfe::read(&protected).as_ref());

    // The tracks do not have any cells.
    assert_eq!(Ok(Disk::unformatted(2)), hfe::read(&hfe_image(&[[vec![], vec![]]])));
}

/// The index hole can be anywhere, such as in the middle of an address mark.
#[test]
fn hfe_index_hole() {
    let track = Track::new(Density::Mfm, &sectors(0, 0));
    let id = bytes(&track).iter().position(|byte| byte.value == 0xA1 && byte.is_mark).unwrap();
    for offset in 0..100 {
        let mut cells = cells(&track);
        cells.rotate_left(id * 16 - 20 + offset);
        let disk = hfe::read(&hfe_image(&[[cells.clone(), cells]])).unwrap();
        let mut read = disk.track(0, 0).unwrap().sectors();
        read.sort_by_key(|sector| sector.id.r);
        assert_eq!(sectors(0, 0), read);
    }
}

/// Images at 125 kbit/s have cells of 4 µs, and the changes to a disk are not written to them.
#[test]
fn hfe_single_density() {
    let fm = Track::new(Density::Fm, &fm_sectors(0, 0));
    let bits: Vec<bool> = cells(&fm).chunks(2).map(|cells| cells[1]).collect();
    let mut image = hfe_image(&[[bits.clone(), bits]]);
    image[0x0C] = 125;
    let disk = hfe::read(&image).unwrap();
    assert_eq!(vec![Some(fm); 2], disk.tracks);
    assert_eq!(Err(hfe::Error::Version(1)), hfe::update(&image, &disk));
}

/// Images in version 3 have commands between the cells, among them one where the index pulse starts, which can be
/// anywhere. The changes to a disk are not written to them.
#[test]
fn hfe_version_3() {
    let mfm = Track::new(Density::Mfm, &sectors(0, 0));
    let fm = Track::new(Density::Fm, &fm_sectors(0, 1));
    let byte_bits = |byte: u8| (0..8).map(move |bit| byte & 0x80 >> bit != 0);
    // The revolutions do not have a whole number of bytes, and begin in the data of a sector.
    let tracks = [cells(&mfm), cells(&fm)].map(|mut cells| {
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
    let mut mfm = Track::from_cells(&cells(&mfm)[..99_997]);
    (47_997..48_013).for_each(|position| mfm.set_weak(position));
    assert_eq!(Some(&mfm), disk.track(0, 0));
    assert_eq!(fm_sectors(0, 1), disk.track(0, 1).unwrap().sectors());
    assert_eq!(Err(hfe::Error::Version(3)), hfe::update(&image, &disk));
}

/// Images that are not HFE, that are in another version of the format, that are cut short, or that are of high density
/// are refused.
#[test]
fn hfe_errors() {
    let track = cells(&Track::new(Density::Mfm, &sectors(0, 0)));
    let image = hfe_image(&[[track.clone(), track]]);
    let changed = |offset: usize, bytes: &[u8]| {
        let mut image = image.clone();
        image[offset..][..bytes.len()].copy_from_slice(bytes);
        hfe::read(&image)
    };
    assert_eq!(Err(hfe::Error::Header), hfe::read(b"D88"));
    assert_eq!(Err(hfe::Error::Version(2)), changed(8, &[1]));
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

/// A disk that is written as an HFE image has the same tracks when it is read back.
#[test]
fn hfe_round_trip() {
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
            disk.tracks[usize::from(cylinder * 2 + head)] = Some(track);
        }
    }
    disk.tracks[1] = Some(Track::new(Density::Fm, &fm_sectors(0, 1)));
    disk.tracks[0] = Some(Track::new(Density::Mfm, &sectors(0, 0)));
    disk.tracks[4] = None;
    // Every ID field of a track has an error.
    let with_id_errors = |mut sectors: Vec<Sector>| {
        sectors.iter_mut().for_each(|sector| sector.has_id_error = true);
        sectors
    };
    let track = Track::new(Density::Mfm, &with_id_errors(sectors(2, 1)));
    disk.tracks[5] = Some(resized(track, 6229));
    disk.is_write_protected = true;
    let image = hfe::write(&disk);
    assert_eq!(Some(3), hfe::version(&image));
    assert_eq!(Ok(&disk), hfe::read(&image).as_ref());

    // 40 cylinders at 250 kbit/s, in MFM apart from side 1 of cylinder 0.
    assert_eq!([0, 40, 2, 0x00, 250, 0], image[0x08..0x0E]);
    assert_eq!([0x00, 0xFF, 0xFF, 0xFF, 0x00, 0x02], image[0x14..0x1A]);
    // Cells of 2 µs and the index pulse, then the gaps, which begin with 4E in MFM, whose cells are
    // 1001 0010 0101 0100, and with FF in FM.
    let bytes = |offset: usize| [0, 1, 2, 3, 4].map(|index| image[offset + index].reverse_bits());
    assert_eq!([0xF2, 72, 0xF1, 0x92, 0x54], bytes(0x400));
    assert_eq!([0xF2, 72, 0xF1, 0x55, 0x55], bytes(0x500));

    // The disk that is read gives the same image. A track without sectors, or in FM without a valid ID field, is
    // written as the unformatted one that it is read as.
    assert_eq!(image, hfe::write(&hfe::read(&image).unwrap()));
    let invalid = Track::new(Density::Fm, &with_id_errors(fm_sectors(2, 0)));
    for track in [Track::new(Density::Mfm, &[]), Track::new(Density::Fm, &[]), invalid] {
        disk.tracks[4] = Some(track);
        assert_eq!(image, hfe::write(&disk));
    }

    // A disk that was never formatted stays so.
    let blank = hfe::write(&Disk::unformatted(0));
    assert_eq!(Ok(Disk::unformatted(80)), hfe::read(&blank));
    // Greaseweazle needs transitions on every track.
    assert!(blank[0x400..].iter().all(|&byte| byte != 0x00));
}

/// Weak cells are written to an image, with both sides at the same cell in the whole image.
#[test]
fn hfe_weak_cells() {
    let mut mfm = Track::new(Density::Mfm, &sectors(0, 0));
    // Cells that look like a command.
    let mut cells: Vec<bool> = mfm.cells().collect();
    cells[4000..4008].copy_from_slice(&[true, true, true, true, false, true, false, false]);
    mfm = Track::from_cells(&cells);
    [48_003..48_100, 48_102..48_104, 99_999..100_000]
        .into_iter()
        .flatten()
        .for_each(|position| mfm.set_weak(position));
    let mut fm = Track::new(Density::Fm, &fm_sectors(0, 1));
    (30_001..30_020).for_each(|position| fm.set_weak(position));
    let mut disk = Disk::unformatted(80);
    disk.tracks[..2].clone_from_slice(&[Some(mfm), Some(fm)]);
    disk.tracks[2] = Some(Track::new(Density::Mfm, &sectors(1, 0)));
    let image = hfe::write(&disk);
    assert_eq!(Ok(&disk), hfe::read(&image).as_ref());

    let side = |head: usize| -> Vec<u8> {
        let length = usize::from(u16::from_le_bytes([image[0x202], image[0x203]])) / 2;
        let blocks = image[0x400..].chunks(256).skip(head).step_by(2).flatten();
        blocks.take(length).map(|byte| byte.reverse_bits()).collect()
    };
    let sides = [side(0), side(1)];
    // The first 3 bytes are commands.
    let command = sides[0].windows(6).position(|bytes| bytes == [0xF3, 4, 0x0F, 0xF3, 4, 0x04]);
    assert_eq!(Some(3 + 500), command);
    assert_eq!([0xF0; 5], sides[1][3 + 501..][..5]);

    // An image in version 1 cannot have them.
    assert_eq!(Err(hfe::Error::Version(1)), hfe::update(&hfe_image(&[]), &disk));
}

/// The tracks keep their lengths in an HFE image, even if they do not have whole bytes, so that a sector can go past
/// the index hole.
#[test]
fn hfe_track_lengths() {
    let mut disk = Disk::unformatted(80);
    // The last tracks end with cells that look like a command.
    let lengths = [99_997, 100_002, 100_000, 99_991, 100_008, 100_004];
    for (index, length) in lengths.into_iter().enumerate() {
        let mut cells =
            cells(&Track::new(Density::Mfm, &sectors(index as u8 / 2, index as u8 % 2)));
        cells.truncate(length);
        cells.resize(length, false);
        cells.rotate_left(23_995);
        if index >= 4 {
            cells[length - 8..].fill(true);
        }
        disk.tracks[index] = Some(Track::from_cells(&cells));
    }
    let fm_cells = cells(&Track::new(Density::Fm, &fm_sectors(3, 1)));
    let mut weak = Track::from_cells(&fm_cells[..99_997]);
    weak.set_weak(99_996);
    disk.tracks[7] = Some(weak);
    let image = hfe::write(&disk);
    assert_eq!(Ok(&disk), hfe::read(&image).as_ref());
    assert_eq!(image, hfe::write(&hfe::read(&image).unwrap()));
}

/// The sides of a cylinder have the same length in version 1 of HFE images, so the gap of the shorter one goes on.
#[test]
fn hfe_unequal_sides() {
    let mut disk = Disk::unformatted(80);
    let tracks = [0, 1].map(|head| Some(Track::new(Density::Mfm, &sectors(0, head))));
    disk.tracks[0].clone_from(&tracks[0]);
    disk.tracks[1] = tracks[1].clone().map(|track| resized(track, 6200));
    let image = hfe::update(&hfe_image(&[]), &disk).unwrap();
    assert_eq!(tracks, hfe::read(&image).unwrap().tracks[..2]);
    assert_eq!(Ok(&image), hfe::update(&image, &disk).as_ref());
}

/// Only the tracks that changed are replaced in an HFE image in version 1. The other fields of its header and the other
/// tracks stay as they are, including what is not decoded.
#[test]
fn hfe_update() {
    let track = |cylinder, head| Track::new(Density::Mfm, &sectors(cylinder, head));
    // A cell more than whole bytes, after the first sector, and a cell without a transition in the last gap.
    let mut shifted = cells(&track(0, 0));
    shifted.insert(8000, false);
    shifted.truncate(100_000);
    shifted[99_000] = false;
    let sides = |cylinder| [0, 1].map(|head| cells(&track(cylinder, head)));
    let mut image = hfe_image(&[[shifted, cells(&track(0, 1))], sides(1), sides(2)]);
    image[0x10] = 0x00;
    let original = hfe::read(&image).unwrap();
    assert_eq!(Ok(&image), hfe::update(&image, &original).as_ref());

    // Side 1 of cylinder 0 changes, in place.
    let mut disk = original.clone();
    let mut changed = sectors(0, 1);
    changed[5].data.as_mut().unwrap().0.fill(0xE5);
    disk.tracks[1] = Some(Track::new(Density::Mfm, &changed));
    let updated = hfe::update(&image, &disk).unwrap();
    assert_eq!(Ok(&disk), hfe::read(&updated).as_ref());
    assert_eq!(image.len(), updated.len());
    let end = 0x400 + 25000_usize.next_multiple_of(512);
    assert_eq!(image[..0x400], updated[..0x400]);
    assert_eq!(image[end..], updated[end..]);
    // Side 0 has the first half of each block, up to its length.
    let side_0 = |image: &[u8]| {
        let blocks = image[0x400..end].chunks(256).step_by(2);
        blocks.flatten().copied().take(12500).collect::<Vec<_>>()
    };
    assert_eq!(side_0(&image), side_0(&updated));

    // A longer track does not fit in the place of the old one, and new cylinders are added.
    disk.tracks[2] = Some(resized(track(1, 0), 6500));
    disk.tracks[3] = None;
    disk.tracks.resize(10, None);
    disk.tracks[9] = Some(Track::new(Density::Fm, &fm_sectors(4, 1)));
    let updated = hfe::update(&image, &disk).unwrap();
    assert_eq!(Ok(&disk), hfe::read(&updated).as_ref());
    assert_eq!(image[end..], updated[end..image.len()]);

    // What an image with one side has in the place of the other one does not become tracks when that side is added.
    image[0x0A] = 1;
    let mut disk = hfe::read(&image).unwrap();
    disk.tracks[3] = Some(track(1, 1));
    assert_eq!(Ok(&disk), hfe::read(&hfe::update(&image, &disk).unwrap()).as_ref());
}
