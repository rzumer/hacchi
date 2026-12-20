//! The disk images that the drives of the disk unit open and save: D88 images, which are also saved, and IMD images,
//! which are only read.

use hacchi::disk::{d88, imd, Disk};
use std::path::{Path, PathBuf};

/// The extensions of the disk images that can be opened, and that of those that are saved.
pub const EXTENSIONS: [&str; 2] = ["d88", "imd"];
pub const SAVED_EXTENSION: &str = "d88";

/// Returns the extension of a file in lower case.
fn extension(path: &Path) -> Option<String> {
    path.extension().and_then(|extension| extension.to_str()).map(str::to_lowercase)
}

/// Returns whether a file is a disk image, according to its name.
pub fn is_image(path: &Path) -> bool {
    extension(path).is_some_and(|extension| EXTENSIONS.contains(&extension.as_str()))
}

/// Reads the disk of an image, in the format that its extension gives.
pub fn read(path: &Path) -> Result<Disk, String> {
    let is_imd = extension(path).as_deref() == Some("imd");
    std::fs::read(path)
        .map_err(|error| error.to_string())
        .and_then(|image| {
            if is_imd {
                imd::read(&image).map_err(|error| error.to_string())
            } else {
                d88::read(&image).map_err(|error| error.to_string())
            }
        })
        .map_err(|error| format!("{} cannot be used: {error}.", path.display()))
}

/// Returns the name under which a disk read from an image is offered to be saved, which has the extension of the
/// images that are saved.
pub fn saved_name(path: Option<&Path>) -> PathBuf {
    let name = path.and_then(Path::file_name).map_or("disk".into(), PathBuf::from);
    name.with_extension(SAVED_EXTENSION)
}

/// Saves a disk as an image.
pub fn write(path: &Path, disk: &Disk) -> Result<(), String> {
    std::fs::write(path, d88::write(disk))
        .map_err(|error| format!("{} cannot be written: {error}.", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use hacchi::disk::{Density, Id, Sector, Track};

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
        let read = read(&path).unwrap();
        assert_eq!(disk.tracks[0], read.tracks[0]);
        assert!(super::read(&directory.path().join("missing.d88")).is_err());
    }

    /// IMD images are read, and saved as D88 images.
    #[test]
    fn imd_images() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("disk.IMD");
        assert!(is_image(&path));
        // A track of a sector of 256 bytes, all 5A.
        let image =
            [&b"IMD 1.20: 01/01/2026 00:00:00\x1A"[..], &[5, 0, 0, 1, 1, 1, 2, 0x5A]].concat();
        std::fs::write(&path, image).unwrap();
        let disk = read(&path).unwrap();
        assert_eq!(
            Some((vec![0x5A; 256], false)),
            disk.tracks[0].as_ref().unwrap().sectors()[0].data
        );
        assert_eq!(PathBuf::from("disk.d88"), saved_name(Some(&path)));
        assert_eq!(PathBuf::from("disk.d88"), saved_name(None));
    }
}
