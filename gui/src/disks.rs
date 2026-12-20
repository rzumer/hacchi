//! The disk images that the drives of the disk unit open and save.

use hacchi::disk::{d88, Disk};
use std::path::Path;

/// The extensions of the disk images that can be opened.
pub const EXTENSIONS: [&str; 1] = ["d88"];

/// Returns whether a file is a disk image, according to its name.
pub fn is_image(path: &Path) -> bool {
    let extension = path.extension().and_then(|extension| extension.to_str());
    extension.is_some_and(|extension| EXTENSIONS.contains(&extension.to_lowercase().as_str()))
}

/// Reads the disk of an image.
pub fn read(path: &Path) -> Result<Disk, String> {
    std::fs::read(path)
        .map_err(|error| error.to_string())
        .and_then(|image| d88::read(&image).map_err(|error| error.to_string()))
        .map_err(|error| format!("{} cannot be used: {error}.", path.display()))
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
}
