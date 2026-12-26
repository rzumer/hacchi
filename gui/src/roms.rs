//! The ROM images of the machine, which have to be provided by the user.

use crate::settings::Model;
use hacchi::disk_unit;
use hacchi::pc8001::{
    self, Expansion, CHARACTER_ROM_SIZE, KANJI_ROM_SIZE, N80SR_ROM_SIZE, PC8011_PROM_AREA_SIZE,
    PROM_SIZE, ROM_SIZE, ROM_SOCKETS,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

/// The size of N-BASIC, which fills the first three ROM sockets of the PC-8001.
pub const N_BASIC_SIZE: usize = 3 * ROM_SIZE;
/// The size of the ROM of the PC-8001mkII and of the PC-8001mkIISR that holds N80-BASIC and N-BASIC.
pub const N80_BASIC_SIZE: usize = ROM_SOCKETS * ROM_SIZE;

/// Returns a size in bytes, in kilobytes if it is a whole number of them.
fn size(bytes: usize) -> String {
    if bytes > 0 && bytes % 1024 == 0 {
        format!("{} KB", bytes / 1024)
    } else {
        format!("{bytes} bytes")
    }
}

/// The kinds of images. Those that the machine does not start without are recognized when they are opened. The others
/// have to be chosen as such, since most of them can have the same size as another image.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
pub enum Kind {
    /// The BASIC of the PC-8001.
    NBasic,
    /// The ROM of the PC-8001mkII, which holds N80-BASIC and N-BASIC.
    N80Basic,
    /// The two BASIC ROMs of the PC-8001mkIISR. The second one holds other versions of N80-BASIC and of N-BASIC.
    N80SrBasic,
    Mk2SrN80Basic,
    /// The character generator of the PC-8001 and of the PC-8001mkII.
    Characters,
    /// The character generator of the PC-8001mkIISR, which has the same characters, followed by a set with hiragana.
    Mk2SrCharacters,
    /// The ROM in the free socket of the machine.
    ExpansionRom,
    KanjiRom,
    /// The firmware of the disk unit.
    DiskUnit,
    /// The contents of the PROMs of a PC-8011, and of that of a PC-8012 or a PC-8013.
    Pc8011Proms,
    Pc8012Prom,
}

impl Kind {
    pub const ALL: [Self; 11] = [
        Self::NBasic,
        Self::N80Basic,
        Self::N80SrBasic,
        Self::Mk2SrN80Basic,
        Self::Characters,
        Self::Mk2SrCharacters,
        Self::ExpansionRom,
        Self::KanjiRom,
        Self::DiskUnit,
        Self::Pc8011Proms,
        Self::Pc8012Prom,
    ];
    /// The kinds that the machine does not start without.
    pub const REQUIRED: [Self; 6] = [
        Self::NBasic,
        Self::N80Basic,
        Self::N80SrBasic,
        Self::Mk2SrN80Basic,
        Self::Characters,
        Self::Mk2SrCharacters,
    ];

    /// Returns the name of the image as a label.
    pub fn label(self) -> &'static str {
        match self {
            Self::NBasic => "N-BASIC ROM",
            Self::N80Basic | Self::Mk2SrN80Basic => "N80-BASIC ROM",
            Self::N80SrBasic => "N80SR-BASIC ROM",
            Self::Characters | Self::Mk2SrCharacters => "Character generator ROM",
            Self::ExpansionRom => "Expansion ROM",
            Self::KanjiRom => "Kanji ROM",
            Self::DiskUnit => "Disk unit ROM",
            Self::Pc8011Proms => "PC-8011 PROMs",
            Self::Pc8012Prom => "PC-8012/PC-8013 PROM",
        }
    }

    /// Returns the sizes that an image of this kind can have, with the name of the machine if the ROM of another one
    /// has the same size.
    fn sizes(self) -> &'static str {
        match self {
            Self::NBasic => "24 KB",
            Self::N80Basic => "the 32 KB of the PC-8001mkII, with N-BASIC 1.3",
            Self::Mk2SrN80Basic => "the 32 KB of the PC-8001mkIISR, with N-BASIC 1.6",
            Self::N80SrBasic => "40 KB",
            Self::Characters | Self::DiskUnit | Self::Pc8012Prom => "2 KB",
            Self::Mk2SrCharacters => "4 KB",
            Self::ExpansionRom => "8 KB",
            Self::KanjiRom => "128 KB",
            Self::Pc8011Proms => "2, 4, 6 or 8 KB",
        }
    }

    /// Returns whether an image of this kind can have the given contents.
    fn accepts(self, contents: &[u8]) -> bool {
        let size = contents.len();
        // The ROMs of the PC-8001mkII and of the PC-8001mkIISR with N80-BASIC are as large as two ROMs of the PC-8801,
        // but each machine has its own version of N-BASIC (<http://www.kiwi-us.com/~ohta/pc88/ident.htm>). The first
        // two run on either machine, but with that of the PC-8001mkII, a PC-8001mkIISR never starts N80SR-BASIC.
        let is_version =
            |version: &[u8; 3]| size == N80_BASIC_SIZE && contents[0x184E..0x1851] == *version;
        match self {
            Self::NBasic => size == N_BASIC_SIZE,
            Self::N80Basic => is_version(b"1.3"),
            Self::Mk2SrN80Basic => is_version(b"1.6"),
            Self::N80SrBasic => size == N80SR_ROM_SIZE,
            Self::Characters => size == CHARACTER_ROM_SIZE,
            Self::Mk2SrCharacters => size == 2 * CHARACTER_ROM_SIZE,
            Self::ExpansionRom => size == ROM_SIZE,
            Self::KanjiRom => size == KANJI_ROM_SIZE,
            Self::DiskUnit => size == disk_unit::ROM_SIZE,
            Self::Pc8011Proms => {
                (PROM_SIZE..=PC8011_PROM_AREA_SIZE).contains(&size) && size % PROM_SIZE == 0
            }
            Self::Pc8012Prom => size == PROM_SIZE,
        }
    }

    /// Returns whether a model can use an image of this kind.
    pub fn is_for(self, model: Model) -> bool {
        match self {
            Self::NBasic | Self::Pc8011Proms | Self::Pc8012Prom => model == Model::Pc8001,
            Self::N80Basic => model == Model::Pc8001Mk2,
            Self::N80SrBasic | Self::Mk2SrN80Basic | Self::Mk2SrCharacters => {
                model == Model::Pc8001Mk2Sr
            }
            Self::Characters => model != Model::Pc8001Mk2Sr,
            Self::KanjiRom => model != Model::Pc8001,
            Self::ExpansionRom | Self::DiskUnit => true,
        }
    }
}

/// The name of the image within a sentence.
impl fmt::Display for Kind {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(match self {
            Self::NBasic => "N-BASIC ROM",
            Self::N80Basic | Self::Mk2SrN80Basic => "N80-BASIC ROM",
            Self::N80SrBasic => "N80SR-BASIC ROM",
            Self::Characters | Self::Mk2SrCharacters => "character generator ROM",
            Self::ExpansionRom => "expansion ROM",
            Self::KanjiRom => "kanji ROM",
            Self::DiskUnit => "disk unit ROM",
            Self::Pc8011Proms => "image of the PC-8011 PROMs",
            Self::Pc8012Prom => "image of the PC-8012 or PC-8013 PROM",
        })
    }
}

/// A ROM image and its location.
struct Image {
    path: PathBuf,
    /// The contents, which are empty if the image was not available at launch.
    contents: Vec<u8>,
}

/// The images that the machine runs.
#[derive(Default)]
pub struct Roms {
    images: BTreeMap<Kind, Image>,
}

impl Roms {
    /// Opens the images at the locations in the settings. Returns a message for the user for each of them that is not
    /// available. Its location is kept, since it can be on a drive that is only disconnected for now.
    pub fn restore(paths: &BTreeMap<Kind, PathBuf>) -> (Self, Vec<String>) {
        let mut roms = Self::default();
        let mut errors = Vec::new();
        for (kind, path) in paths {
            roms.images.insert(*kind, Image { path: path.clone(), contents: Vec::new() });
            errors.extend(roms.open(path, Some(*kind)).err());
        }
        (roms, errors)
    }

    /// Opens an image, which replaces the previous one of the same kind, and returns its kind. If a kind is given, the
    /// image has to be of that one.
    pub fn open(&mut self, path: &Path, expected: Option<Kind>) -> Result<Kind, String> {
        let contents = std::fs::read(path)
            .map_err(|error| format!("{} cannot be read: {error}.", path.display()))?;
        let is_valid = |kind: &Kind| kind.accepts(&contents);
        let kind = match expected {
            Some(kind) => Some(kind).filter(is_valid),
            None => Kind::REQUIRED.into_iter().find(is_valid),
        };
        let kind = kind.ok_or_else(|| {
            let (name, sizes) = match expected {
                Some(kind) => (kind.to_string(), kind.sizes()),
                None => (
                    "ROM".to_string(),
                    "24 KB for N-BASIC, 32 KB for N80-BASIC with N-BASIC 1.3 or 1.6, 40 KB for N80SR-BASIC, 2 or 4 KB \
                     for the character generator",
                ),
            };
            format!(
                "Invalid {name}: {} has {}, expected {sizes}.",
                path.display(),
                size(contents.len())
            )
        })?;
        self.images.insert(kind, Image { path: path.into(), contents });
        Ok(kind)
    }

    /// Closes the image of the given kind, and forgets its location.
    pub fn close(&mut self, kind: Kind) {
        self.images.remove(&kind);
    }

    /// Returns the location of the image of the given kind, whether it is open or not, if the user has chosen one.
    pub fn path(&self, kind: Kind) -> Option<&Path> {
        self.images.get(&kind).map(|image| image.path.as_path())
    }

    /// Returns the location of all images, whether they are open or not.
    pub fn paths(&self) -> BTreeMap<Kind, PathBuf> {
        self.images.iter().map(|(kind, image)| (*kind, image.path.clone())).collect()
    }

    /// Returns the contents of the image of the given kind, which are empty if it is not open.
    pub fn image(&self, kind: Kind) -> &[u8] {
        self.images.get(&kind).map_or(&[], |image| &image.contents)
    }

    /// Returns the contents of the PROMs of an expansion unit, which are empty if it has none or if no image is open.
    pub fn expansion_proms(&self, expansion: Option<Expansion>) -> &[u8] {
        match expansion {
            Some(Expansion::Pc8011 { .. }) => self.image(Kind::Pc8011Proms),
            Some(Expansion::Pc8012 { .. } | Expansion::Pc8013 { .. }) => {
                self.image(Kind::Pc8012Prom)
            }
            Some(Expansion::Pc8033) | None => &[],
        }
    }

    /// Returns the ROM of a machine that holds N-BASIC, and the first set of characters of its generator, if both are
    /// available.
    pub fn contents(&self, model: pc8001::Model) -> Option<(&[u8], &[u8; CHARACTER_ROM_SIZE])> {
        let (basic, characters) = match model {
            pc8001::Model::Pc8001(_) => (Kind::NBasic, Kind::Characters),
            pc8001::Model::Pc8001Mk2(_) => (Kind::N80Basic, Kind::Characters),
            pc8001::Model::Pc8001Mk2Sr(_) => (Kind::Mk2SrN80Basic, Kind::Mk2SrCharacters),
        };
        let (basic, characters) = (self.image(basic), self.image(characters).first_chunk()?);
        (!basic.is_empty()).then_some((basic, characters))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each BASIC and each character generator are recognized by the size of their image. N80-BASIC has the same size
    /// on two machines, whose images have another version of N-BASIC. Neither can be chosen for the other machine, and
    /// an image with the version of a PC-8801 can be chosen for none.
    #[test]
    fn identification() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("image.rom");
        let kinds = [
            (0x800, Kind::Characters),
            (0x1000, Kind::Mk2SrCharacters),
            (0x6000, Kind::NBasic),
            (0xA000, Kind::N80SrBasic),
        ];
        let sizes = kinds.map(|(size, kind)| (size, Some(kind)));
        let invalid_sizes = [0, 0x801, 0x2000, 0x6001, 0x8001, 0xA001].map(|size| (size, None));
        for (size, kind) in sizes.into_iter().chain(invalid_sizes) {
            std::fs::write(&path, vec![1; size]).unwrap();
            let mut roms = Roms::default();
            assert_eq!(kind, roms.open(&path, None).ok(), "{size} bytes");
            for other in Kind::ALL {
                let length = if Some(other) == kind { size } else { 0 };
                assert_eq!(length, roms.image(other).len());
            }
        }

        for (version, kind) in
            [(b"1.3", Some(Kind::N80Basic)), (b"1.6", Some(Kind::Mk2SrN80Basic)), (b"1.8", None)]
        {
            let mut contents = vec![0; 0x8000];
            contents[0x184E..0x1851].copy_from_slice(version);
            std::fs::write(&path, contents).unwrap();
            assert_eq!(kind, Roms::default().open(&path, None).ok());
            for (chosen, rom) in [
                (Kind::N80Basic, "PC-8001mkII, with N-BASIC 1.3"),
                (Kind::Mk2SrN80Basic, "PC-8001mkIISR, with N-BASIC 1.6"),
            ] {
                let error = format!(
                    "Invalid N80-BASIC ROM: {} has 32 KB, expected the 32 KB of the {rom}.",
                    path.display()
                );
                let result = if Some(chosen) == kind { Ok(chosen) } else { Err(error) };
                assert_eq!(result, Roms::default().open(&path, Some(chosen)));
            }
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
            "Invalid ROM: {path} has 2049 bytes, expected 24 KB for N-BASIC, 32 KB for N80-BASIC with N-BASIC 1.3 or \
             1.6, 40 KB for N80SR-BASIC, 2 or 4 KB for the character generator."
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
            assert_eq!(is_valid, !roms.image(Kind::ExpansionRom).is_empty());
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
            assert_eq!(is_valid, !roms.image(Kind::KanjiRom).is_empty());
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
        assert_eq!([0; 0x800], roms.image(Kind::DiskUnit));
        let paths = [Kind::Characters, Kind::DiskUnit].map(|kind| (kind, file.path().into()));
        assert_eq!(BTreeMap::from(paths), roms.paths());

        roms.close(Kind::DiskUnit);
        assert!(roms.image(Kind::DiskUnit).is_empty());
        assert_eq!(Some(file.path()), roms.path(Kind::Characters));
    }
}
