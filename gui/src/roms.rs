//! The ROM images of the machine, which have to be provided by the user.

use hacchi::disk_unit;
use hacchi::pc8001::{CHARACTER_ROM_SIZE, ROM_SIZE, ROM_SOCKETS};
use std::path::{Path, PathBuf};

/// The contents of a ROM image.
#[derive(Debug, PartialEq)]
enum Image {
    /// The contents of the ROM sockets, starting from address 0, where N-BASIC is.
    Program(Vec<[u8; ROM_SIZE]>),
    /// The contents of the character generator.
    Characters(Box<[u8; CHARACTER_ROM_SIZE]>),
}

impl Image {
    /// Identifies the contents of an image, which only depends on its size.
    fn new(contents: &[u8]) -> Result<Self, String> {
        if let Ok(characters) = contents.try_into() {
            return Ok(Self::Characters(Box::new(characters)));
        }

        let (roms, rest) = contents.as_chunks();
        if rest.is_empty() && (1..=ROM_SOCKETS).contains(&roms.len()) {
            Ok(Self::Program(roms.to_vec()))
        } else {
            Err(format!(
                "it has {} bytes, instead of 8, 16, 24 or 32 KB for a program, or 2 KB for characters",
                contents.len()
            ))
        }
    }
}

/// The kinds of images that the machine needs, and the firmware of the disk unit, which has the same size as the
/// character generator. It is only recognized when it is chosen as such.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Program,
    Characters,
    DiskUnit,
}

impl Kind {
    pub const ALL: [Self; 3] = [Self::Program, Self::Characters, Self::DiskUnit];

    /// Returns the name of the image.
    pub fn description(self) -> &'static str {
        match self {
            Self::Program => "N-BASIC ROM",
            Self::Characters => "Character generator ROM",
            Self::DiskUnit => "Disk unit ROM",
        }
    }
}

/// The images that the machine runs, along with their location.
#[derive(Default)]
pub struct Roms {
    program: Option<(PathBuf, Vec<[u8; ROM_SIZE]>)>,
    characters: Option<(PathBuf, Box<[u8; CHARACTER_ROM_SIZE]>)>,
    disk_unit: Option<(PathBuf, Box<[u8; disk_unit::ROM_SIZE]>)>,
}

impl Roms {
    /// Opens an image, which replaces the previous one of the same kind. If a kind is given, the image has to be of
    /// that one.
    pub fn open(&mut self, path: &Path, expected: Option<Kind>) -> Result<(), String> {
        let image = std::fs::read(path)
            .map_err(|error| error.to_string())
            .and_then(|contents| Image::new(&contents))
            .and_then(|image| match (&image, expected) {
                (Image::Program(_), Some(Kind::Characters | Kind::DiskUnit)) => {
                    Err("it is too large for a ROM of 2 KB".to_string())
                }
                (Image::Characters(_), Some(Kind::Program)) => {
                    Err("it is too small for a program, which has 8 KB or more".to_string())
                }
                _ => Ok(image),
            })
            .map_err(|error| format!("{} cannot be used: {error}.", path.display()))?;
        match image {
            Image::Program(roms) => self.program = Some((path.into(), roms)),
            Image::Characters(contents) if expected == Some(Kind::DiskUnit) => {
                self.disk_unit = Some((path.into(), contents));
            }
            Image::Characters(characters) => self.characters = Some((path.into(), characters)),
        }

        Ok(())
    }

    /// Closes the image of the given kind, if it is open.
    pub fn close(&mut self, kind: Kind) {
        match kind {
            Kind::Program => self.program = None,
            Kind::Characters => self.characters = None,
            Kind::DiskUnit => self.disk_unit = None,
        }
    }

    /// Returns the location of the image of the given kind, if it is open.
    pub fn path(&self, kind: Kind) -> Option<&Path> {
        match kind {
            Kind::Program => self.program.as_ref().map(|(path, _)| path.as_path()),
            Kind::Characters => self.characters.as_ref().map(|(path, _)| path.as_path()),
            Kind::DiskUnit => self.disk_unit.as_ref().map(|(path, _)| path.as_path()),
        }
    }

    /// Returns the firmware of the disk unit, if it is open.
    pub fn disk_unit(&self) -> Option<&[u8; disk_unit::ROM_SIZE]> {
        self.disk_unit.as_ref().map(|(_, contents)| &**contents)
    }

    /// Returns the contents of the ROM sockets and of the character generator, if both are available.
    pub fn contents(&self) -> Option<(&[[u8; ROM_SIZE]], &[u8; CHARACTER_ROM_SIZE])> {
        let (_, program) = self.program.as_ref()?;
        let (_, characters) = self.characters.as_ref()?;
        Some((program, characters))
    }

    /// Returns the location of the images of the PC-8001, which are recognized by their size.
    pub fn paths(&self) -> impl Iterator<Item = &Path> {
        [Kind::Program, Kind::Characters].into_iter().filter_map(|kind| self.path(kind))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identification() {
        assert_eq!(Ok(Image::Characters(Box::new([1; 0x800]))), Image::new(&[1; 0x800]));

        let mut program = vec![1; 0x2000];
        program.extend([2; 0x2000]);
        assert_eq!(Ok(Image::Program(vec![[1; 0x2000], [2; 0x2000]])), Image::new(&program));

        for size in [0, 0x801, 0x1000, 0x2001, 0xA000] {
            assert!(Image::new(&vec![0; size]).is_err(), "{size} bytes");
        }
    }

    /// An image that is chosen for one kind is refused if it is of the other one.
    #[test]
    fn expected_kind() {
        use std::io::Write;
        let mut file = tempfile::NamedTempFile::new().unwrap();
        file.write_all(&[0; CHARACTER_ROM_SIZE]).unwrap();

        let mut roms = Roms::default();
        assert!(roms.open(file.path(), Some(Kind::Program)).is_err());
        assert_eq!(None, roms.path(Kind::Characters));
        assert_eq!(Ok(()), roms.open(file.path(), Some(Kind::Characters)));
        assert_eq!(Some(file.path()), roms.path(Kind::Characters));
        assert_eq!(None, roms.path(Kind::Program));

        // The firmware of the disk unit has the same size, and is only taken as such when it is chosen.
        assert_eq!(Ok(()), roms.open(file.path(), Some(Kind::DiskUnit)));
        assert_eq!(Some(file.path()), roms.path(Kind::DiskUnit));
        assert_eq!(Some(&[0; 0x800]), roms.disk_unit());
        assert_eq!(1, roms.paths().filter(|path| *path == file.path()).count());

        roms.close(Kind::DiskUnit);
        assert_eq!(None, roms.disk_unit());
        assert_eq!(Some(file.path()), roms.path(Kind::Characters));
    }
}
