//! The disk images that the drives of the disk unit open and save: D88 and HFE images, which are also saved, and IMD
//! and SCP images, which are only read. HFE images in version 3 are only saved if hacchi wrote them, since saving would
//! drop the changes of speed that those of other programs can have.

use crate::autosave::Autosave;
use crate::files;
use hacchi::disk::{d88, hfe, imd, scp, Disk, Drive};
use std::path::{Path, PathBuf};

/// The extensions of the disk images that can be opened, and those of the ones that are saved.
pub const EXTENSIONS: [&str; 4] = ["d88", "hfe", "imd", "scp"];
pub const SAVED_EXTENSIONS: [&str; 2] = ["d88", "hfe"];

/// The image that the disk in a drive was read from or last saved to, if any.
#[derive(Default)]
pub struct Image {
    path: Option<PathBuf>,
    /// Whether the changes to the disk can be saved to the image.
    can_save: bool,
    autosave: Autosave,
}

impl Image {
    /// Inserts the disk of an image in the drive. The error does not name the image.
    pub fn open(&mut self, path: &Path, drive: &mut Drive) -> Result<(), String> {
        let (disk, can_save) = read(path)?;
        drive.insert(disk);
        *self = Self { path: Some(path.into()), can_save, autosave: Autosave::default() };
        Ok(())
    }

    /// Saves the disk in the drive, if there is one, as an image.
    pub fn save(&mut self, path: &Path, drive: &mut Drive) -> Result<(), String> {
        let Some(disk) = drive.disk() else { return Ok(()) };
        if !has_saved_extension(path) {
            let extensions = SAVED_EXTENSIONS.join(" or .");
            return Err(format!(
                "{} cannot be written: its extension has to be .{extensions}.",
                path.display()
            ));
        }
        write(path, disk)?;
        drive.clear_modified();
        *self = Self { path: Some(path.into()), can_save: true, autosave: Autosave::default() };
        Ok(())
    }

    /// Saves the changes to the disk in the drive once writing has paused, or at once if `is_urgent`. Nothing is
    /// written if the changes cannot be saved to the image.
    pub fn save_changes(&mut self, drive: &mut Drive, is_urgent: bool) -> Result<(), String> {
        let is_due = self.autosave.is_due(drive.is_modified(), is_urgent);
        drive.clear_modified();
        let path = self.path.as_ref().filter(|_| self.can_save && is_due);
        let (Some(path), Some(disk)) = (path, drive.disk()) else { return Ok(()) };
        let result = write(path, disk);
        self.autosave.set_saved(result.is_ok());
        result
    }

    /// Returns whether the disk in the drive has changes that are not saved.
    pub fn has_changes(&self, drive: &Drive) -> bool {
        drive.disk().is_some() && (drive.is_modified() || self.autosave.has_changes)
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// Returns whether a path leads to this image. The same file can have several paths, through links or because the
    /// host does not distinguish upper case from lower case.
    pub fn is_at(&self, path: &Path) -> bool {
        let resolve = |path: &Path| path.canonicalize().unwrap_or(path.into());
        self.path.as_deref().is_some_and(|own| resolve(own) == resolve(path))
    }

    /// Returns the name of the disk in the drive.
    pub fn name(&self, drive: &Drive) -> String {
        match (&self.path, drive.disk()) {
            (_, None) => "No disk".to_string(),
            (Some(path), Some(_)) => {
                path.file_name().unwrap_or_default().to_string_lossy().into_owned()
            }
            (None, Some(_)) => "Disk".to_string(),
        }
    }

    /// Returns the name under which the disk is offered to be saved, as a D88 image unless its changes can be saved to
    /// an image in another format.
    pub fn saved_name(&self) -> PathBuf {
        let name = self.path.as_deref().and_then(Path::file_name);
        let name = name.map_or("disk".into(), PathBuf::from);
        if self.can_save {
            name
        } else {
            name.with_extension("d88")
        }
    }
}

/// Returns whether a file is a disk image, according to its name.
pub fn is_image(path: &Path) -> bool {
    EXTENSIONS.iter().any(|extension| files::has_extension(path, extension))
}

/// Returns whether a file is an image in a format that is saved, according to its name.
fn has_saved_extension(path: &Path) -> bool {
    SAVED_EXTENSIONS.iter().any(|extension| files::has_extension(path, extension))
}

/// Reads the disk of an image, in the format that its extension gives, and returns whether its changes can be saved to
/// it. The disk is protected from writes if its image cannot be written. The error does not name the image.
fn read(path: &Path) -> Result<(Disk, bool), String> {
    let image = std::fs::read(path).map_err(|error| error.to_string())?;
    let mut disk = if files::has_extension(path, "hfe") {
        hfe::read(&image).map_err(|error| error.to_string())?
    } else if files::has_extension(path, "imd") {
        imd::read(&image).map_err(|error| error.to_string())?
    } else if files::has_extension(path, "scp") {
        scp::read(&image).map_err(|error| error.to_string())?
    } else {
        d88::read(&image).map_err(|error| error.to_string())?
    };
    let is_read_only = std::fs::metadata(path).is_ok_and(|file| file.permissions().readonly());
    let can_save = has_saved_extension(path)
        && (hfe::version(&image) != Some(3) || hfe::write(&disk) == image);
    disk.is_write_protected |= is_read_only || !can_save;
    Ok((disk, can_save))
}

/// Saves a disk as an image, in the format that its extension gives. If the file already is a D88 image or an HFE image
/// in version 1, only the tracks that differ are written again. Otherwise, the whole image is written, in version 3 for
/// HFE. This is also the case for an image in version 1 if it is at 125 kbit/s, or if the disk has weak cells, which
/// only version 3 can hold.
fn write(path: &Path, disk: &Disk) -> Result<(), String> {
    let image = std::fs::read(path).ok();
    let image = if files::has_extension(path, "hfe") {
        let updated = image.and_then(|image| hfe::update(&image, disk).ok());
        updated.unwrap_or_else(|| hfe::write(disk))
    } else {
        let updated = image.and_then(|image| d88::update(&image, disk).ok());
        updated.unwrap_or_else(|| d88::write(disk))
    };
    files::write(path, &image)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hacchi::disk::{Density, Id, Sector, Track, TrackByte};

    /// A disk that is saved is read back from its image.
    #[test]
    fn images() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("disk.D88");
        assert!(is_image(&path));
        assert!(!is_image(Path::new("disk.rom")));

        let mut disk = Disk::unformatted(84);
        let sector = Sector {
            id: Id { c: 0, h: 0, r: 1, n: 1 },
            density: Density::Mfm,
            is_deleted: false,
            has_id_error: false,
            data: Some((vec![0x5A; 256], false)),
        };
        disk.tracks[0] = Some(Track::new(Density::Mfm, &[sector]));
        write(&path, &disk).unwrap();
        let (read, _) = read(&path).unwrap();
        assert_eq!(disk.tracks[0], read.tracks[0]);
        assert!(super::read(&directory.path().join("missing.d88")).is_err());
    }

    /// IMD images are read, and saved as D88 images. No other image takes their place, since it could not be read under
    /// their name.
    #[test]
    fn imd_images() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("disk.IMD");
        assert!(is_image(&path));
        // A track of a sector of 256 bytes, all 5A.
        let contents =
            [&b"IMD 1.20: 01/01/2026 00:00:00\x1A"[..], &[5, 0, 0, 1, 1, 1, 2, 0x5A]].concat();
        std::fs::write(&path, &contents).unwrap();
        let mut drive = Drive::new(1_000_000, 2);
        let mut image = Image::default();
        assert_eq!(PathBuf::from("disk.d88"), image.saved_name());
        image.open(&path, &mut drive).unwrap();
        assert_eq!(PathBuf::from("disk.d88"), image.saved_name());
        let track = drive.disk().unwrap().tracks[0].as_ref().unwrap();
        assert_eq!(Some((vec![0x5A; 256], false)), track.sectors()[0].data);

        let error = image.save(&path, &mut drive).unwrap_err();
        assert!(error.ends_with("its extension has to be .d88 or .hfe."), "{error}");
        assert_eq!(contents, std::fs::read(&path).unwrap());
        image.save(&directory.path().join("disk.d88"), &mut drive).unwrap();
        assert_eq!(PathBuf::from("disk.d88"), image.saved_name());
    }

    /// Changes to a disk are saved to its HFE image, which can be write-protected.
    #[test]
    fn hfe_images() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("disk.HFE");
        assert!(is_image(&path));
        let mut disk = Disk::unformatted(80);
        disk.tracks[0] = Some(Track::new(Density::Mfm, &[]));
        let sector = Sector {
            id: Id { c: 0, h: 1, r: 1, n: 1 },
            density: Density::Mfm,
            is_deleted: false,
            has_id_error: false,
            data: Some((vec![0x5A; 256], false)),
        };
        disk.tracks[1] = Some(Track::new(Density::Mfm, &[sector]));
        write(&path, &disk).unwrap();
        // A track without sectors is read as an unformatted one.
        disk.tracks[0] = None;

        let mut drive = Drive::new(1_000_000, 2);
        let mut image = Image::default();
        image.open(&path, &mut drive).unwrap();
        assert_eq!(Some(&disk), drive.disk());
        assert_eq!(PathBuf::from("disk.HFE"), image.saved_name());

        drive.set_motor(true);
        drive.write(1, Density::Mfm, TrackByte { value: 0xE5, is_mark: false });
        let byte = TrackByte { value: 0xE5, is_mark: false };
        disk.tracks[1].as_mut().unwrap().write(Density::Mfm, 0, byte);
        image.save_changes(&mut drive, true).unwrap();
        assert_eq!(Ok((disk.clone(), true)), read(&path));

        disk.is_write_protected = true;
        std::fs::write(&path, hfe::write(&disk)).unwrap();
        assert!(read(&path).unwrap().0.is_write_protected);

        // An image in version 3 from another program, which also gives the speed of rotation, is left alone, even if
        // its disk is no longer protected.
        let mut version_3 = hfe::write(&Disk::unformatted(0));
        version_3[0x0E..0x10].copy_from_slice(&300u16.to_le_bytes());
        std::fs::write(&path, &version_3).unwrap();
        image.open(&path, &mut drive).unwrap();
        assert!(drive.is_write_protected());
        assert_eq!(PathBuf::from("disk.d88"), image.saved_name());
        drive.insert(disk.clone());
        drive.set_write_protected(false);
        drive.write(1, Density::Mfm, TrackByte { value: 0x4E, is_mark: false });
        image.save_changes(&mut drive, true).unwrap();
        assert!(image.has_changes(&drive));
        assert_eq!(version_3, std::fs::read(&path).unwrap());
        // An empty drive has no changes. The disk keeps its own when it goes to the drive of another disk unit.
        let changed = drive.eject().unwrap();
        assert!(!image.has_changes(&drive));
        drive.insert(changed);
        assert!(image.has_changes(&drive));

        // An image in version 1 stays so, unless a disk with weak cells takes its place.
        disk.is_write_protected = false;
        let mut version_1 = hfe::write(&Disk::unformatted(0));
        version_1.truncate(0x400);
        version_1[..0x0A].copy_from_slice(b"HXCPICFE\0\0");
        std::fs::write(&path, version_1).unwrap();
        for version in [1, 3] {
            write(&path, &disk).unwrap();
            assert_eq!(Some(version), hfe::version(&std::fs::read(&path).unwrap()));
            let (read, can_save) = read(&path).unwrap();
            assert_eq!(disk.tracks[..2], read.tracks[..2]);
            assert!(can_save);
            disk.tracks[1].as_mut().unwrap().set_weak(5000);
        }
    }

    /// SCP images are only read.
    #[test]
    fn scp_images() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("disk.SCP");
        assert!(is_image(&path));
        assert!(!has_saved_extension(&path));
        std::fs::write(&path, [0; 16]).unwrap();
        assert_eq!(Err(scp::Error::Header.to_string()), read(&path));
    }
}
