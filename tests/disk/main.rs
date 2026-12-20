use hacchi::disk::{crc, d88, Density, Disk, Drive, Id, Sector, Track, TrackByte};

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

/// The CRC that disk controllers use is CRC-16/IBM-3740, whose check value is 29B1.
#[test]
fn crc_check_value() {
    assert_eq!(0x29B1, crc(*b"123456789"));
}

/// A track of 16 sectors of 256 bytes takes 5904 bytes with the gaps of the PC-8031-2W, which leaves 200 bytes of Gap 4b
/// in a revolution of 6250 bytes.
#[test]
fn track_layout() {
    let sectors = sectors(3, 1);
    let track = Track::new(Density::Mfm, &sectors);
    assert_eq!(6250, track.bytes.len());
    assert_eq!(sectors, track.sectors());

    // The index address mark follows Gap 4a and the sync bytes, and the first ID address mark follows Gap 1.
    assert_eq!(TrackByte { value: 0xC2, is_mark: true }, track.bytes[92]);
    assert_eq!(0xFC, track.bytes[95].value);
    assert_eq!(TrackByte { value: 0xA1, is_mark: true }, track.bytes[158]);
    assert_eq!(0xFE, track.bytes[161].value);
    assert!(track.bytes[6050..].iter().all(|byte| byte.value == 0x4E));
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

#[test]
fn fm_track() {
    let sectors: Vec<Sector> = (1..=8)
        .map(|r| Sector {
            id: Id { c: 0, h: 0, r, n: 1 },
            density: Density::Fm,
            is_deleted: false,
            has_id_error: false,
            data: Some((vec![r; 256], false)),
        })
        .collect();
    let track = Track::new(Density::Fm, &sectors);
    assert_eq!(3125, track.bytes.len());
    assert_eq!(sectors, track.sectors());
}

/// Gap 3 is shortened when the sectors do not fit otherwise.
#[test]
fn long_track() {
    let sectors: Vec<Sector> = (1..=5)
        .map(|r| Sector {
            id: Id { c: 0, h: 0, r, n: 3 },
            density: Density::Mfm,
            is_deleted: false,
            has_id_error: false,
            data: Some((vec![r; 1024], false)),
        })
        .collect();
    let track = Track::new(Density::Mfm, &sectors);
    assert_eq!(6250, track.bytes.len());
    assert_eq!(sectors, track.sectors());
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

#[test]
fn d88_truncated() {
    let mut image = d88::write(&Disk::unformatted(84));
    image.truncate(100);
    assert_eq!(Err(d88::Error::Truncated), d88::read(&image));
}

/// A clock of 1 MHz gives 200000 periods per revolution.
#[test]
fn drive_rotation() {
    let mut drive = Drive::new(1_000_000, 2);
    let mut disk = Disk::unformatted(84);
    disk.tracks[0] = Some(Track::new(Density::Mfm, &sectors(0, 0)));
    drive.insert(disk);
    assert!(!drive.index());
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

    // The byte under the head moves by one every 32 µs in MFM.
    assert_eq!(Some(0x4E), drive.read(0, Density::Mfm).map(|(_, byte)| byte.value));
    assert_eq!(None, drive.read(0, Density::Fm));
    assert_eq!(None, drive.read(1, Density::Mfm));
}

#[test]
fn drive_head() {
    let mut drive = Drive::new(1_000_000, 2);
    assert!(drive.is_track_0());
    drive.step(false);
    assert_eq!(0, drive.cylinder());
    for _ in 0..50 {
        drive.step(true);
    }
    assert_eq!(41, drive.cylinder());
    drive.step(false);
    assert_eq!(40, drive.cylinder());

    // The head of a drive with one side stops at the last of its 35 tracks.
    let mut drive = Drive::new(1_000_000, 1);
    for _ in 0..50 {
        drive.step(true);
    }
    assert_eq!(34, drive.cylinder());
}

#[test]
fn drive_write() {
    let mut drive = Drive::new(1_000_000, 2);
    drive.insert(Disk::unformatted(84));
    drive.set_motor(true);
    drive.write(1, Density::Mfm, TrackByte { value: 0xA1, is_mark: true });
    assert!(drive.is_modified());
    let track = drive.track(1).unwrap();
    assert_eq!(6250, track.bytes.len());
    assert_eq!(TrackByte { value: 0xA1, is_mark: true }, track.bytes[0]);

    // A write-protected disk is left alone.
    let mut disk = Disk::unformatted(84);
    disk.is_write_protected = true;
    drive.insert(disk);
    drive.write(0, Density::Mfm, TrackByte { value: 0x00, is_mark: false });
    assert!(drive.track(0).is_none() && !drive.is_modified());
}

/// A drive with one head neither reads nor writes side 1 of a disk, even one that has it.
#[test]
fn drive_one_head() {
    let mut drive = Drive::new(1_000_000, 1);
    let mut disk = Disk::unformatted(84);
    disk.tracks[1] = Some(Track::new(Density::Mfm, &sectors(0, 1)));
    drive.insert(disk);
    drive.set_motor(true);
    assert!(drive.track(1).is_none());
    drive.write(1, Density::Mfm, TrackByte { value: 0xA1, is_mark: true });
    assert!(!drive.is_modified());
    drive.write(0, Density::Mfm, TrackByte { value: 0xA1, is_mark: true });
    assert!(drive.is_modified() && drive.track(0).is_some());
}
