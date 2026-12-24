//! The ROM images of the machine, which have to be provided by the user.

use hacchi::disk_unit;
use hacchi::pc8001::{
    self, Expansion, CHARACTER_ROM_SIZE, KANJI_ROM_SIZE, PC8011_PROM_AREA_SIZE, PROM_SIZE,
    ROM_SIZE, ROM_SOCKETS,
};
use std::path::{Path, PathBuf};

/// The size of N-BASIC, which fills the first three ROM sockets of the PC-8001.
pub const N_BASIC_SIZE: usize = 3 * ROM_SIZE;
/// The size of the ROM of the PC-8001mkII, which holds N80-BASIC and N-BASIC.
pub const N80_BASIC_SIZE: usize = ROM_SOCKETS * ROM_SIZE;

/// The contents of a ROM image.
#[derive(Debug, PartialEq)]
enum Image {
    /// N-BASIC, from address 0.
    NBasic(Box<[u8; N_BASIC_SIZE]>),
    /// N80-BASIC and N-BASIC, from address 0.
    N80Basic(Box<[u8; N80_BASIC_SIZE]>),
    /// The contents of the character generator.
    Characters(Box<[u8; CHARACTER_ROM_SIZE]>),
}

impl Image {
    /// Identifies the contents of an image, which only depends on its size.
    fn new(contents: &[u8]) -> Option<Self> {
        if let Ok(characters) = contents.try_into() {
            return Some(Self::Characters(Box::new(characters)));
        }
        if let Ok(basic) = contents.try_into() {
            return Some(Self::NBasic(Box::new(basic)));
        }
        contents.try_into().ok().map(|basic| Self::N80Basic(Box::new(basic)))
    }

    /// Returns whether the image can be of the given kind.
    fn is_kind(&self, kind: Kind) -> bool {
        matches!(
            (self, kind),
            (Self::NBasic(_), Kind::NBasic)
                | (Self::N80Basic(_), Kind::N80Basic)
                | (Self::Characters(_), Kind::Characters | Kind::DiskUnit)
        )
    }
}

/// Returns a size in bytes, in kilobytes if it is a whole number of them.
fn size(bytes: usize) -> String {
    if bytes > 0 && bytes % 1024 == 0 {
        format!("{} KB", bytes / 1024)
    } else {
        format!("{bytes} bytes")
    }
}

/// The kinds of images: the BASIC of the PC-8001 and that of the PC-8001mkII, the character generator, the ROM in the
/// free socket of the machine, the kanji ROM of the PC-8001mkII, the firmware of the disk unit, and the contents of the
/// PROMs of a PC-8011 and of that of a PC-8012 or a PC-8013. All but the first three can have the same size as another
/// image, and are only recognized when they are chosen as such.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    NBasic,
    N80Basic,
    Characters,
    ExpansionRom,
    KanjiRom,
    DiskUnit,
    Pc8011Proms,
    Pc8012Prom,
}

impl Kind {
    pub const ALL: [Self; 8] = [
        Self::NBasic,
        Self::N80Basic,
        Self::Characters,
        Self::ExpansionRom,
        Self::KanjiRom,
        Self::DiskUnit,
        Self::Pc8011Proms,
        Self::Pc8012Prom,
    ];

    /// Returns the name of the image.
    pub fn description(self) -> &'static str {
        match self {
            Self::NBasic => "N-BASIC ROM",
            Self::N80Basic => "N80-BASIC ROM",
            Self::Characters => "Character generator ROM",
            Self::ExpansionRom => "Expansion ROM",
            Self::KanjiRom => "Kanji ROM",
            Self::DiskUnit => "Disk unit ROM",
            Self::Pc8011Proms => "PC-8011 PROMs",
            Self::Pc8012Prom => "PC-8012/PC-8013 PROM",
        }
    }

    /// Returns the name of the image within a sentence.
    fn name(self) -> &'static str {
        match self {
            Self::NBasic => "N-BASIC ROM",
            Self::N80Basic => "N80-BASIC ROM",
            Self::Characters => "character generator ROM",
            Self::ExpansionRom => "expansion ROM",
            Self::KanjiRom => "kanji ROM",
            Self::DiskUnit => "disk unit ROM",
            Self::Pc8011Proms => "image of the PC-8011 PROMs",
            Self::Pc8012Prom => "image of the PC-8012 or PC-8013 PROM",
        }
    }

    /// Returns the sizes that an image of this kind can have.
    fn sizes(self) -> &'static str {
        match self {
            Self::NBasic => "24 KB",
            Self::N80Basic => "32 KB",
            Self::Characters | Self::DiskUnit | Self::Pc8012Prom => "2 KB",
            Self::ExpansionRom => "8 KB",
            Self::KanjiRom => "128 KB",
            Self::Pc8011Proms => "2, 4, 6 or 8 KB",
        }
    }

    /// Returns whether the PC-8001mkII or the PC-8001 can use an image of this kind.
    pub fn is_for(self, is_mk2: bool) -> bool {
        match self {
            Self::N80Basic | Self::KanjiRom => is_mk2,
            Self::NBasic | Self::Pc8011Proms | Self::Pc8012Prom => !is_mk2,
            Self::Characters | Self::ExpansionRom | Self::DiskUnit => true,
        }
    }
}

/// The images that the machine runs, along with their location.
#[derive(Default)]
pub struct Roms {
    n_basic: Option<(PathBuf, Box<[u8; N_BASIC_SIZE]>)>,
    n80_basic: Option<(PathBuf, Box<[u8; N80_BASIC_SIZE]>)>,
    characters: Option<(PathBuf, Box<[u8; CHARACTER_ROM_SIZE]>)>,
    expansion_rom: Option<(PathBuf, Box<[u8; ROM_SIZE]>)>,
    kanji_rom: Option<(PathBuf, Box<[u8; KANJI_ROM_SIZE]>)>,
    disk_unit: Option<(PathBuf, Box<[u8; disk_unit::ROM_SIZE]>)>,
    pc8011_proms: Option<(PathBuf, Vec<u8>)>,
    pc8012_prom: Option<(PathBuf, Vec<u8>)>,
}

impl Roms {
    /// Opens an image, which replaces the previous one of the same kind, and returns its kind. If a kind is given, the
    /// image has to be of that one.
    pub fn open(&mut self, path: &Path, expected: Option<Kind>) -> Result<Kind, String> {
        let contents = std::fs::read(path)
            .map_err(|error| format!("{} cannot be read: {error}.", path.display()))?;
        if expected == Some(Kind::Pc8011Proms)
            && (PROM_SIZE..=PC8011_PROM_AREA_SIZE).contains(&contents.len())
            && contents.len() % PROM_SIZE == 0
        {
            self.pc8011_proms = Some((path.into(), contents));
            return Ok(Kind::Pc8011Proms);
        }
        if expected == Some(Kind::Pc8012Prom) && contents.len() == PROM_SIZE {
            self.pc8012_prom = Some((path.into(), contents));
            return Ok(Kind::Pc8012Prom);
        }
        if expected == Some(Kind::ExpansionRom) {
            if let Ok(rom) = contents.as_slice().try_into() {
                self.expansion_rom = Some((path.into(), Box::new(rom)));
                return Ok(Kind::ExpansionRom);
            }
        }
        if expected == Some(Kind::KanjiRom) && contents.len() == KANJI_ROM_SIZE {
            self.kanji_rom = contents.try_into().ok().map(|rom| (path.into(), rom));
            return Ok(Kind::KanjiRom);
        }
        let image = Image::new(&contents)
            .filter(|image| expected.is_none_or(|kind| image.is_kind(kind)))
            .ok_or_else(|| {
                let (name, sizes) = match expected {
                    Some(kind) => (kind.name(), kind.sizes()),
                    None => (
                        "ROM",
                        "24 KB for N-BASIC, 32 KB for N80-BASIC, or 2 KB for the character generator",
                    ),
                };
                format!(
                    "Invalid {name}: {} has {}, expected {sizes}.",
                    path.display(),
                    size(contents.len())
                )
            })?;
        Ok(match image {
            Image::NBasic(basic) => {
                self.n_basic = Some((path.into(), basic));
                Kind::NBasic
            }
            Image::N80Basic(basic) => {
                self.n80_basic = Some((path.into(), basic));
                Kind::N80Basic
            }
            Image::Characters(contents) if expected == Some(Kind::DiskUnit) => {
                self.disk_unit = Some((path.into(), contents));
                Kind::DiskUnit
            }
            Image::Characters(characters) => {
                self.characters = Some((path.into(), characters));
                Kind::Characters
            }
        })
    }

    /// Closes the image of the given kind, if it is open.
    pub fn close(&mut self, kind: Kind) {
        match kind {
            Kind::NBasic => self.n_basic = None,
            Kind::N80Basic => self.n80_basic = None,
            Kind::Characters => self.characters = None,
            Kind::ExpansionRom => self.expansion_rom = None,
            Kind::KanjiRom => self.kanji_rom = None,
            Kind::DiskUnit => self.disk_unit = None,
            Kind::Pc8011Proms => self.pc8011_proms = None,
            Kind::Pc8012Prom => self.pc8012_prom = None,
        }
    }

    /// Returns the location of the image of the given kind, if it is open.
    pub fn path(&self, kind: Kind) -> Option<&Path> {
        match kind {
            Kind::NBasic => self.n_basic.as_ref().map(|(path, _)| path.as_path()),
            Kind::N80Basic => self.n80_basic.as_ref().map(|(path, _)| path.as_path()),
            Kind::Characters => self.characters.as_ref().map(|(path, _)| path.as_path()),
            Kind::ExpansionRom => self.expansion_rom.as_ref().map(|(path, _)| path.as_path()),
            Kind::KanjiRom => self.kanji_rom.as_ref().map(|(path, _)| path.as_path()),
            Kind::DiskUnit => self.disk_unit.as_ref().map(|(path, _)| path.as_path()),
            Kind::Pc8011Proms => self.pc8011_proms.as_ref().map(|(path, _)| path.as_path()),
            Kind::Pc8012Prom => self.pc8012_prom.as_ref().map(|(path, _)| path.as_path()),
        }
    }

    /// Returns the ROM in the free socket of the machine, if it is open.
    pub fn expansion_rom(&self) -> Option<&[u8; ROM_SIZE]> {
        self.expansion_rom.as_ref().map(|(_, contents)| &**contents)
    }

    /// Returns the kanji ROM, if it is open.
    pub fn kanji_rom(&self) -> Option<&[u8; KANJI_ROM_SIZE]> {
        self.kanji_rom.as_ref().map(|(_, contents)| &**contents)
    }

    /// Returns the firmware of the disk unit, if it is open.
    pub fn disk_unit(&self) -> Option<&[u8; disk_unit::ROM_SIZE]> {
        self.disk_unit.as_ref().map(|(_, contents)| &**contents)
    }

    /// Returns the contents of the PROMs of an expansion unit, which are empty if it has none or if no image is open.
    pub fn expansion_proms(&self, expansion: Option<Expansion>) -> &[u8] {
        let proms = match expansion {
            Some(Expansion::Pc8011 { .. }) => &self.pc8011_proms,
            Some(Expansion::Pc8012 { .. } | Expansion::Pc8013 { .. }) => &self.pc8012_prom,
            Some(Expansion::Pc8033) | None => return &[],
        };
        proms.as_ref().map_or(&[], |(_, contents)| contents)
    }

    /// Returns the BASIC of a machine and the contents of its character generator, if both are available.
    pub fn contents(&self, model: pc8001::Model) -> Option<(&[u8], &[u8; CHARACTER_ROM_SIZE])> {
        let basic = match model {
            pc8001::Model::Pc8001(_) => &self.n_basic.as_ref()?.1[..],
            pc8001::Model::Pc8001Mk2(_) => &self.n80_basic.as_ref()?.1[..],
        };
        let (_, characters) = self.characters.as_ref()?;
        Some((basic, characters))
    }

    /// Returns the location of the images that are recognized by their size.
    pub fn paths(&self) -> impl Iterator<Item = &Path> {
        let kinds = [Kind::NBasic, Kind::N80Basic, Kind::Characters];
        kinds.into_iter().filter_map(|kind| self.path(kind))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identification() {
        assert_eq!(Some(Image::Characters(Box::new([1; 0x800]))), Image::new(&[1; 0x800]));

        assert_eq!(Some(Image::NBasic(Box::new([1; 0x6000]))), Image::new(&[1; 0x6000]));

        assert_eq!(Some(Image::N80Basic(Box::new([1; 0x8000]))), Image::new(&[1; 0x8000]));

        for size in [0, 0x801, 0x1000, 0x2000, 0x6001, 0x8001] {
            assert!(Image::new(&vec![0; size]).is_none(), "{size} bytes");
        }
    }

    /// An image whose size fits no kind is refused, with its size and the ones that would fit.
    #[test]
    fn invalid_size() {
        use std::io::Write;
        let mut file = tempfile::NamedTempFile::new().unwrap();
        file.write_all(&[0; 0x801]).unwrap();
        let path = file.path().display();

        let mut roms = Roms::default();
        let error = format!("Invalid disk unit ROM: {path} has 2049 bytes, expected 2 KB.");
        assert_eq!(Err(error), roms.open(file.path(), Some(Kind::DiskUnit)));
        let error = format!(
            "Invalid ROM: {path} has 2049 bytes, expected 24 KB for N-BASIC, 32 KB for N80-BASIC, or 2 KB for the \
             character generator."
        );
        assert_eq!(Err(error), roms.open(file.path(), None));
    }

    /// The PROMs of a PC-8011 fill from one to four sockets of 2 KB, and that of a PC-8012 or a PC-8013 only one. Each
    /// unit has its own.
    #[test]
    fn expansion_proms() {
        use hacchi::pc8001::{Pc8011ResetMode, RamCardJumpers, PC8012_SLOTS, PC8013_SLOTS};
        use std::io::Write;
        let pc8011 =
            Some(Expansion::Pc8011 { reset_mode: Pc8011ResetMode::default(), memory_packs: 0 });
        let pc8012 = Some(Expansion::Pc8012 { ram_cards: [None; PC8012_SLOTS] });
        let ram_cards = [None; PC8013_SLOTS];
        let pc8013 = Some(Expansion::Pc8013 { ram_card: RamCardJumpers::bank(0), ram_cards });
        for (size, is_valid) in [(0x800, true), (0x1800, true), (0x2000, true), (0x2800, false)] {
            let mut file = tempfile::NamedTempFile::new().unwrap();
            file.write_all(&vec![0x5A; size]).unwrap();
            let mut roms = Roms::default();
            assert_eq!(is_valid, roms.open(file.path(), Some(Kind::Pc8011Proms)).is_ok());
            assert_eq!(if is_valid { size } else { 0 }, roms.expansion_proms(pc8011).len());
            for expansion in [None, Some(Expansion::Pc8033), pc8012, pc8013] {
                assert!(roms.expansion_proms(expansion).is_empty());
            }

            let is_valid = size == 0x800;
            assert_eq!(is_valid, roms.open(file.path(), Some(Kind::Pc8012Prom)).is_ok());
            for expansion in [pc8012, pc8013] {
                assert_eq!(!is_valid, roms.expansion_proms(expansion).is_empty());
            }
        }
    }

    /// The expansion ROM of the PC-8001 has the size of one socket, and does not replace N-BASIC.
    #[test]
    fn expansion_rom() {
        use std::io::Write;
        for (size, is_valid) in [(0x800, false), (0x2000, true), (0x4000, false)] {
            let mut file = tempfile::NamedTempFile::new().unwrap();
            file.write_all(&vec![0x5A; size]).unwrap();
            let mut roms = Roms::default();
            assert_eq!(is_valid, roms.open(file.path(), Some(Kind::ExpansionRom)).is_ok());
            assert_eq!(is_valid, roms.expansion_rom().is_some());
            assert_eq!(None, roms.path(Kind::NBasic));
        }
    }

    /// Only an image of 128 KB is taken as a kanji ROM.
    #[test]
    fn kanji_rom() {
        use std::io::Write;
        for (size, is_valid) in [(0x1_0000, false), (0x2_0000, true), (0x4_0000, false)] {
            let mut file = tempfile::NamedTempFile::new().unwrap();
            file.write_all(&vec![0x5A; size]).unwrap();
            let mut roms = Roms::default();
            assert_eq!(is_valid, roms.open(file.path(), Some(Kind::KanjiRom)).is_ok());
            assert_eq!(is_valid, roms.kanji_rom().is_some());
            assert_eq!(is_valid.then_some(file.path()), roms.path(Kind::KanjiRom));
        }
    }

    /// An image that is chosen for one kind is refused if it is of the other one.
    #[test]
    fn expected_kind() {
        use std::io::Write;
        let mut file = tempfile::NamedTempFile::new().unwrap();
        file.write_all(&[0; CHARACTER_ROM_SIZE]).unwrap();

        let mut roms = Roms::default();
        let error =
            format!("Invalid N-BASIC ROM: {} has 2 KB, expected 24 KB.", file.path().display());
        assert_eq!(Err(error), roms.open(file.path(), Some(Kind::NBasic)));
        assert_eq!(None, roms.path(Kind::Characters));
        assert_eq!(Ok(Kind::Characters), roms.open(file.path(), Some(Kind::Characters)));
        assert_eq!(Some(file.path()), roms.path(Kind::Characters));
        assert_eq!(None, roms.path(Kind::NBasic));

        // The firmware of the disk unit has the same size, and is only taken as such when it is chosen.
        assert_eq!(Ok(Kind::DiskUnit), roms.open(file.path(), Some(Kind::DiskUnit)));
        assert_eq!(Some(file.path()), roms.path(Kind::DiskUnit));
        assert_eq!(Some(&[0; 0x800]), roms.disk_unit());
        assert_eq!(1, roms.paths().filter(|path| *path == file.path()).count());

        roms.close(Kind::DiskUnit);
        assert_eq!(None, roms.disk_unit());
        assert_eq!(Some(file.path()), roms.path(Kind::Characters));
    }
}
