//! The ROM images of the machines and of the disk units, which have to be provided by the user. The library keeps all
//! versions of each one, from which each machine and each disk unit has its own choice.

use crate::settings::Model;
use crate::{files, library};
use hacchi::disk_unit;
use hacchi::pc8001::{
    Expansion, CHARACTER_ROM_SIZE, KANJI_ROM_SIZE, N80SR_ROM_SIZE, PC8011_PROM_AREA_SIZE,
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

/// The checksums of N-BASIC and of the characters of the PC-8001BE, and that of the characters of the PC-8001.
const PC8001BE_N_BASIC: u32 = 0x82E6_4BE3;
const PC8001BE_CHARACTERS: u32 = 0x29B2_B6F1;
const PC8001_CHARACTERS: u32 = 0x5665_3188;

/// The checksum, the kind and the label of each known dump. Those of the machines are also in the list of
/// [MAME](https://github.com/mamedev/mame/blob/master/src/mame/nec/pc8001.cpp), except for the PC-8001BE. The numbers
/// of the first versions of N-BASIC come from there, as 1.01 and 1.02 both display "Ver 1.0".
const KNOWN_DUMPS: [(u32, Kind, &str); 14] = [
    (0xA2CC_9F22, Kind::NBasic, "N-BASIC 1.01"),
    (0xED01_CA3F, Kind::NBasic, "N-BASIC 1.02"),
    (0x1E02_D93F, Kind::NBasic, "N-BASIC 1.10"),
    (PC8001BE_N_BASIC, Kind::NBasic, "PC-8001BE N-BASIC"),
    (0x03CC_E7B6, Kind::N80Basic, "N80-BASIC 1.0"),
    (0xDCB7_1282, Kind::Mk2SrN80Basic, "N80-BASIC 1.2"),
    (0xD99E_F247, Kind::N80SrBasic, "N80SR-BASIC 1.0"),
    (PC8001_CHARACTERS, Kind::Characters, "PC-8001"),
    (PC8001BE_CHARACTERS, Kind::Characters, "PC-8001BE"),
    (0x784C_0B17, Kind::Mk2SrCharacters, "PC-8001mkIISR"),
    (0x6178_BD43, Kind::KanjiRom, "JIS level 1"),
    (0xEFC0_4336, Kind::Pc8031, "PC-8031-2W"),
    (0x203F_D0C8, Kind::Pc8031, "PC-8031BE-1W"),
    (0x02E3_2CA2, Kind::Pc80S31, "PC-80S31"),
];

/// The ROMs that are also dumped in parts, with the checksum of each part. N-BASIC is in three chips (IC10 to IC12), of
/// which some versions have the same ones. The characters of the PC-8001mkIISR are those of the PC-8001 and a set with
/// hiragana.
const PARTS: [(Kind, &[u32]); 5] = [
    (Kind::NBasic, &[0x3179_16F9, 0xE2DA_E48D, 0xAE8D_4BD7]),
    (Kind::NBasic, &[0x3179_16F9, 0xE2DA_E48D, 0xE140_1ECA]),
    (Kind::NBasic, &[0x620B_83C8, 0xE2DA_E48D, 0x28F7_431D]),
    (Kind::NBasic, &[0x620B_83C8, 0x51AB_1B40, 0x3515_7A16]),
    (Kind::Mk2SrCharacters, &[PC8001_CHARACTERS, 0xFE70_59D5]),
];

/// Returns the CRC-32 of an image, which tells it from all others.
pub fn checksum(contents: &[u8]) -> u32 {
    let mut crc = flate2::Crc::new();
    crc.update(contents);
    crc.sum()
}

/// Returns the kind and the label of a known dump.
pub fn known_dump(contents: &[u8]) -> Option<(Kind, &'static str)> {
    let checksum = checksum(contents);
    let dump = KNOWN_DUMPS.into_iter().find(|(other, ..)| *other == checksum);
    dump.map(|(_, kind, label)| (kind, label))
}

/// Returns a size in bytes, in kilobytes if it is a whole number of them.
fn size(bytes: usize) -> String {
    if bytes > 0 && bytes % 1024 == 0 {
        format!("{} KB", bytes / 1024)
    } else {
        format!("{bytes} bytes")
    }
}

/// What has a ROM.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
pub enum Owner {
    Machine(Model),
    DiskUnit(disk_unit::Model),
}

impl Owner {
    /// Returns all machines and all disk units.
    pub fn all() -> impl Iterator<Item = Self> {
        let units = disk_unit::Model::ALL.map(Self::DiskUnit);
        Model::ALL.map(Self::Machine).into_iter().chain(units)
    }

    /// Returns whether an image is made for this machine or disk unit, if it is of a kind that it has. The byte at 07EF
    /// of the firmware is FF for the disk units with a single side (see [`disk_unit`]).
    pub fn suits(self, contents: &[u8]) -> bool {
        match self {
            Self::Machine(_) => true,
            Self::DiskUnit(unit) => (contents[0x07EF] == 0xFF) == (unit.heads() == 1),
        }
    }

    /// Returns whether an image can be chosen for this machine or disk unit, if it is of a kind that it has. The disk
    /// units with a single side also run with the firmware of the PC-8031-2W, but DISK BASIC for two sides does not
    /// start with theirs.
    fn accepts(self, contents: &[u8]) -> bool {
        self.suits(contents) || matches!(self, Self::DiskUnit(unit) if unit.heads() == 1)
    }
}

impl From<Model> for Owner {
    fn from(model: Model) -> Self {
        Self::Machine(model)
    }
}

impl From<disk_unit::Model> for Owner {
    fn from(unit: disk_unit::Model) -> Self {
        Self::DiskUnit(unit)
    }
}

impl fmt::Display for Owner {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::Machine(model) => model.fmt(f),
            Self::DiskUnit(unit) => unit.fmt(f),
        }
    }
}

/// The kinds of images.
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
    /// The firmware of the disk units up to the PC-8031-2W, and that of the PC-80S31.
    Pc8031,
    Pc80S31,
    /// The contents of the PROMs of a PC-8011, and of that of a PC-8012 or a PC-8013.
    Pc8011Proms,
    Pc8012Prom,
}

impl Kind {
    pub const ALL: [Self; 12] = [
        Self::NBasic,
        Self::N80Basic,
        Self::N80SrBasic,
        Self::Mk2SrN80Basic,
        Self::Characters,
        Self::Mk2SrCharacters,
        Self::ExpansionRom,
        Self::KanjiRom,
        Self::Pc8031,
        Self::Pc80S31,
        Self::Pc8011Proms,
        Self::Pc8012Prom,
    ];

    /// Returns the kind of the firmware of a disk unit.
    pub fn firmware(unit: disk_unit::Model) -> Self {
        if unit == disk_unit::Model::Pc80S31 {
            Self::Pc80S31
        } else {
            Self::Pc8031
        }
    }

    /// Returns the name of the image of a machine or of a disk unit as a label.
    pub fn label_for(self, owner: Owner) -> String {
        match owner {
            Owner::Machine(_) => self.label().into(),
            Owner::DiskUnit(unit) => format!("{unit} ROM"),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::NBasic => "N-BASIC ROM",
            Self::N80Basic | Self::Mk2SrN80Basic => "N80-BASIC ROM",
            Self::N80SrBasic => "N80SR-BASIC ROM",
            Self::Characters | Self::Mk2SrCharacters => "Character generator ROM",
            Self::ExpansionRom => "Expansion ROM",
            Self::KanjiRom => "Kanji ROM",
            Self::Pc8031 | Self::Pc80S31 => "Disk unit ROM",
            Self::Pc8011Proms => "PC-8011 PROMs",
            Self::Pc8012Prom => "PC-8012/PC-8013 PROM",
        }
    }

    /// Returns the name of the folder in the library that has the images of this kind.
    pub fn folder(self) -> &'static str {
        match self {
            Self::N80Basic => "N80-BASIC ROM (PC-8001mkII)",
            Self::Mk2SrN80Basic => "N80-BASIC ROM (PC-8001mkIISR)",
            Self::Mk2SrCharacters => "Character generator ROM (PC-8001mkIISR)",
            Self::Pc8031 => "PC-8031 ROM",
            Self::Pc80S31 => "PC-80S31 ROM",
            Self::Pc8012Prom => "PC-8012 and PC-8013 PROM",
            _ => self.label(),
        }
    }

    /// Returns the sizes that an image of this kind can have.
    pub fn sizes(self) -> &'static str {
        match self {
            Self::NBasic => "24 KB",
            Self::N80Basic | Self::Mk2SrN80Basic => "32 KB",
            Self::N80SrBasic => "40 KB",
            Self::Characters | Self::Pc8031 | Self::Pc80S31 | Self::Pc8012Prom => "2 KB",
            Self::Mk2SrCharacters => "4 KB",
            Self::ExpansionRom => "8 KB",
            Self::KanjiRom => "128 KB",
            Self::Pc8011Proms => "2, 4, 6 or 8 KB",
        }
    }

    /// Returns the kind of an image according to its contents. Dumps that are not known are recognized if they are
    /// those of the BASICs, of the character generators or of the disk units.
    pub fn identify(contents: &[u8]) -> Option<Self> {
        if let Some((kind, _)) = known_dump(contents) {
            return Some(kind);
        }
        // The ROMs of the PC-8001mkII and of the PC-8001mkIISR with N80-BASIC are as large as two ROMs of the PC-8801,
        // but each machine has its own version of N-BASIC (<http://www.kiwi-us.com/~ohta/pc88/ident.htm>). The first
        // two run on either machine, but with that of the PC-8001mkII, a PC-8001mkIISR never starts N80SR-BASIC.
        let has_version = |version| contents[0x184E..].starts_with(version);
        // The character 20h is the space, whose 8 rows are blank.
        let has_space = |characters: &[u8]| characters[0x100..0x108] == [0; 8];
        match contents.len() {
            N_BASIC_SIZE => has_version(b"1.").then_some(Self::NBasic),
            N80_BASIC_SIZE if has_version(b"1.3") => Some(Self::N80Basic),
            N80_BASIC_SIZE if has_version(b"1.6") => Some(Self::Mk2SrN80Basic),
            N80SR_ROM_SIZE => Some(Self::N80SrBasic),
            // The firmware of the PC-8031-2W and that of the PC-80S31 begin with JP 007E. The latter has CALL 01AA
            // where it waits for a drive to be ready.
            disk_unit::ROM_SIZE if contents.starts_with(&[0xC3, 0x7E, 0x00]) => {
                let is_pc80s31 = contents[0x07D6..].starts_with(&[0xCD, 0xAA, 0x01]);
                Some(if is_pc80s31 { Self::Pc80S31 } else { Self::Pc8031 })
            }
            CHARACTER_ROM_SIZE if has_space(contents) => Some(Self::Characters),
            size if size == 2 * CHARACTER_ROM_SIZE => {
                let is_blank = contents.chunks(CHARACTER_ROM_SIZE).all(has_space);
                is_blank.then_some(Self::Mk2SrCharacters)
            }
            _ => None,
        }
    }

    /// Returns whether an image of this kind can have the given size.
    fn has_size(self, size: usize) -> bool {
        match self {
            Self::NBasic => size == N_BASIC_SIZE,
            Self::N80Basic | Self::Mk2SrN80Basic => size == N80_BASIC_SIZE,
            Self::N80SrBasic => size == N80SR_ROM_SIZE,
            Self::Characters => size == CHARACTER_ROM_SIZE,
            Self::Mk2SrCharacters => size == 2 * CHARACTER_ROM_SIZE,
            Self::ExpansionRom => size == ROM_SIZE,
            Self::KanjiRom => size == KANJI_ROM_SIZE,
            Self::Pc8031 | Self::Pc80S31 => size == disk_unit::ROM_SIZE,
            Self::Pc8011Proms => {
                (PROM_SIZE..=PC8011_PROM_AREA_SIZE).contains(&size) && size % PROM_SIZE == 0
            }
            Self::Pc8012Prom => size == PROM_SIZE,
        }
    }

    /// Returns whether a machine or a disk unit can have an image of this kind.
    pub fn is_for(self, owner: Owner) -> bool {
        let model = match owner {
            Owner::Machine(model) => model,
            Owner::DiskUnit(unit) => return self == Self::firmware(unit),
        };
        match self {
            Self::NBasic | Self::Pc8011Proms | Self::Pc8012Prom => model == Model::Pc8001,
            Self::N80Basic => model == Model::Pc8001Mk2,
            Self::N80SrBasic | Self::Mk2SrN80Basic | Self::Mk2SrCharacters => {
                model == Model::Pc8001Mk2Sr
            }
            Self::Characters => model != Model::Pc8001Mk2Sr,
            Self::KanjiRom => model != Model::Pc8001,
            Self::ExpansionRom => true,
            Self::Pc8031 | Self::Pc80S31 => false,
        }
    }

    /// Returns whether a machine can start without the image, and the user can leave it out.
    pub fn is_optional(self) -> bool {
        matches!(self, Self::ExpansionRom | Self::KanjiRom | Self::Pc8011Proms | Self::Pc8012Prom)
    }

    /// Returns the model whose BASIC the image holds, if it is one.
    pub fn basic_model(self) -> Option<Model> {
        match self {
            Self::NBasic => Some(Model::Pc8001),
            Self::N80Basic => Some(Model::Pc8001Mk2),
            Self::N80SrBasic | Self::Mk2SrN80Basic => Some(Model::Pc8001Mk2Sr),
            _ => None,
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
            Self::Pc8031 | Self::Pc80S31 => "disk unit ROM",
            Self::Pc8011Proms => "image of the PC-8011 PROMs",
            Self::Pc8012Prom => "image of the PC-8012 or PC-8013 PROM",
        })
    }
}

/// An image. Its label tells what it is if it is a known dump, and is the name of its file otherwise.
#[derive(Clone, Debug, PartialEq)]
pub struct Image {
    pub label: String,
    pub contents: Vec<u8>,
}

impl Image {
    fn new(file_name: &str, contents: Vec<u8>) -> Self {
        let label = known_dump(&contents).map_or(file_name, |(_, label)| label);
        Self { label: label.into(), contents }
    }

    /// Returns whether another image has the contents of this one as one of its parts.
    pub fn is_part_of(&self, other: &Self) -> bool {
        let size = self.contents.len();
        size > 0
            && other.contents.len() > size
            && other.contents.chunks(size).any(|part| part == self.contents)
    }

    /// Reads a file.
    pub fn read(path: &Path) -> Result<Self, String> {
        const ARCHIVES: [&str; 4] = ["7z", "lzh", "rar", "zip"];

        if ARCHIVES.iter().any(|extension| files::has_extension(path, extension)) {
            return Err(files::unusable(path, "its files have to be extracted first"));
        }
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        files::read(path, |contents| Ok(Self::new(&name, contents.to_vec())))
    }

    /// Returns the kind of the image, or why its contents do not tell it.
    pub fn kind(&self) -> Result<Kind, &'static str> {
        let size = self.contents.len();
        Kind::identify(&self.contents).ok_or_else(|| {
            // The images of 32 KB are only accepted if their contents are known (see `Roms::insert`).
            let has_kind =
                size != N80_BASIC_SIZE && Kind::ALL.into_iter().any(|kind| kind.has_size(size));
            if has_kind {
                "ROM images like this one have to be imported in the settings"
            } else {
                "its format is not known"
            }
        })
    }
}

/// Reads files, and joins those that are the parts of a ROM. Returns the images, each with the path of a file that it
/// comes from, and the errors.
pub fn open(paths: Vec<PathBuf>) -> (Vec<(PathBuf, Image)>, Vec<String>) {
    let (mut images, mut errors, mut files) = (Vec::new(), Vec::new(), Vec::new());
    for path in paths {
        match Image::read(&path) {
            Ok(image) => files.push((checksum(&image.contents), path, image)),
            Err(error) => errors.push(error),
        }
    }
    let find = |part: &u32| files.iter().find(|(checksum, ..)| checksum == part);
    for (_, parts) in PARTS {
        if let Some(parts) = parts.iter().map(find).collect::<Option<Vec<_>>>() {
            let contents: Vec<_> = parts.iter().map(|(.., image)| &image.contents[..]).collect();
            images.push((parts[0].1.clone(), Image::new("", contents.concat())));
        }
    }
    for (checksum, path, image) in &files {
        // The characters of the PC-8001 are a ROM and a part of another one.
        let set = PARTS.iter().find(|(_, parts)| parts.contains(checksum));
        let Some((kind, parts)) = set.filter(|_| known_dump(&image.contents).is_none()) else {
            images.push((path.clone(), image.clone()));
            continue;
        };
        let joined = images.iter().map(|(_, image)| image);
        let mut others = joined.chain(files.iter().map(|(.., image)| image));
        if !others.any(|other| image.is_part_of(other)) {
            let count = parts.len();
            let error = format!("all {count} files of the {kind} have to be imported at once");
            errors.push(files::unusable(path, error));
        }
    }
    (images, errors)
}

/// The checksum of the image that the user has chosen for each machine and each disk unit.
pub type Choices = BTreeMap<(Owner, Kind), u32>;

/// The images that the user has imported.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Roms {
    /// The images, by their kind and their checksum. Their labels can change, as the user can rename the files.
    pub images: BTreeMap<(Kind, u32), Image>,
    pub choices: Choices,
}

impl Roms {
    /// Adds an image, unless it is already there. The label gets a number if there is another image with the same one.
    /// Returns the checksum. The error tells why the image cannot be of this kind.
    pub fn insert(&mut self, kind: Kind, mut image: Image) -> Result<u32, String> {
        if !kind.has_size(image.contents.len()) {
            return Err(format!(
                "it has {}, expected {}",
                size(image.contents.len()),
                kind.sizes()
            ));
        }
        // A version that is not known can still be chosen, except for the BASICs that a PC-8801 has as well. The
        // contents of the other ROMs can look like anything.
        let identified = Kind::identify(&image.contents);
        let is_valid = match kind {
            Kind::ExpansionRom | Kind::KanjiRom | Kind::Pc8011Proms | Kind::Pc8012Prom => true,
            Kind::N80Basic | Kind::Mk2SrN80Basic => identified == Some(kind),
            _ => identified.is_none_or(|other| other == kind),
        };
        if !is_valid {
            let owner = Owner::all().find(|owner| kind.is_for(*owner)).expect("all kinds have one");
            return Err(format!("it is not the {kind} of a {owner}"));
        }
        let checksum = checksum(&image.contents);
        if !self.images.contains_key(&(kind, checksum)) {
            let is_free =
                |label: &String| !self.images(kind).iter().any(|(_, other)| other.label == *label);
            let mut labels = (1..).map(|number| library::numbered(&image.label, number));
            image.label = labels.find(is_free).expect("there are enough numbers");
            self.images.insert((kind, checksum), image);
        }
        Ok(checksum)
    }

    /// Adds an image and chooses it for the given machines and disk units. The others keep the ones that are made for
    /// them. The error tells why it cannot be used.
    pub fn import(&mut self, kind: Kind, image: Image, owners: &[Owner]) -> Result<(), String> {
        // Without a choice, the new image could take the place of the previous one.
        for owner in Owner::all().filter(|owner| kind.is_for(*owner)) {
            if let Some((checksum, image)) = self.image(owner, kind) {
                if owner.suits(&image.contents) {
                    self.choices.insert((owner, kind), checksum);
                }
            }
        }
        let is_refused = kind.has_size(image.contents.len())
            && owners.iter().any(|owner| !owner.accepts(&image.contents));
        if is_refused {
            return Err("it is the ROM of a disk unit with a single side".into());
        }
        let checksum = self.insert(kind, image)?;
        for owner in owners {
            self.choose(*owner, kind, Some(checksum));
        }
        Ok(())
    }

    /// Returns the images of a kind and their checksums, in the order of their labels.
    pub fn images(&self, kind: Kind) -> Vec<(u32, &Image)> {
        let images = self.images.iter().filter(|((other, _), _)| *other == kind);
        let mut images: Vec<_> = images.map(|((_, checksum), image)| (*checksum, image)).collect();
        images.sort_by_key(|(_, image)| &image.label);
        images
    }

    /// Chooses the image of a machine or of a disk unit, or none. The PC-8001BE has other characters as well, so those
    /// that come with N-BASIC change if it is replaced by that of the other machine.
    pub fn choose(&mut self, owner: Owner, kind: Kind, checksum: Option<u32>) {
        let current = |kind| self.image(owner, kind).map(|(checksum, _)| checksum);
        let is_pc8001be = checksum == Some(PC8001BE_N_BASIC);
        if kind == Kind::NBasic && is_pc8001be != (current(kind) == Some(PC8001BE_N_BASIC)) {
            let mut characters = [PC8001BE_CHARACTERS, PC8001_CHARACTERS];
            if is_pc8001be {
                characters.reverse();
            }
            let [previous, new] = characters;
            let is_available = self.images.contains_key(&(Kind::Characters, new));
            if current(Kind::Characters) == Some(previous) && is_available {
                self.choices.insert((owner, Kind::Characters), new);
            }
        }
        match checksum {
            Some(checksum) => self.choices.insert((owner, kind), checksum),
            None => self.choices.remove(&(owner, kind)),
        };
    }

    /// Returns the images of a kind that a machine or a disk unit can have.
    pub fn choices_for(&self, owner: Owner, kind: Kind) -> Vec<(u32, &Image)> {
        let mut images = self.images(kind);
        images.retain(|(_, image)| owner.accepts(&image.contents));
        images
    }

    /// Returns the image that a machine or a disk unit has, and its checksum. If the user has not chosen one that
    /// exists, it is preferably one that is made for it, unless it can be left out. No dump of the firmware of the
    /// Japanese disk units with a single side is known, so they are taken to have that of the PC-8031BE-1W.
    pub fn image(&self, owner: impl Into<Owner>, kind: Kind) -> Option<(u32, &Image)> {
        let owner = owner.into();
        let images = self.choices_for(owner, kind);
        let choice = self.choices.get(&(owner, kind));
        let chosen = images.iter().find(|(checksum, _)| Some(checksum) == choice);
        if chosen.is_some() || kind.is_optional() {
            return chosen.copied();
        }
        let suitable = images.iter().find(|(_, image)| owner.suits(&image.contents));
        suitable.or(images.first()).copied()
    }

    /// Returns the contents of the image that a machine or a disk unit has, which are empty if it is missing.
    pub fn contents(&self, owner: impl Into<Owner>, kind: Kind) -> &[u8] {
        self.image(owner, kind).map_or(&[], |(_, image)| &image.contents)
    }

    /// Returns the missing images that a machine with the given disk unit, if any, does not start without.
    pub fn missing(&self, model: Model, unit: Option<disk_unit::Model>) -> Vec<(Owner, Kind)> {
        let owners = [Some(model.into()), unit.map(Owner::from)].into_iter().flatten();
        let sockets = owners.flat_map(|owner| Kind::ALL.map(|kind| (owner, kind)));
        let is_missing = |(owner, kind): &(Owner, Kind)| {
            kind.is_for(*owner) && !kind.is_optional() && self.image(*owner, *kind).is_none()
        };
        sockets.filter(is_missing).collect()
    }

    /// Returns the first set of characters of the character generator of a model, if its image is available.
    pub fn characters(&self, model: Model) -> Option<&[u8; CHARACTER_ROM_SIZE]> {
        let is_sr = model == Model::Pc8001Mk2Sr;
        let kind = if is_sr { Kind::Mk2SrCharacters } else { Kind::Characters };
        self.contents(model, kind).first_chunk()
    }

    /// Returns the contents of the PROMs of an expansion unit of the PC-8001, which are empty if it has none or if
    /// their image is missing.
    pub fn expansion_proms(&self, expansion: Option<Expansion>) -> &[u8] {
        let kind = match expansion {
            Some(Expansion::Pc8011 { .. }) => Kind::Pc8011Proms,
            Some(Expansion::Pc8012 { .. } | Expansion::Pc8013 { .. }) => Kind::Pc8012Prom,
            Some(Expansion::Pc8033) | None => return &[],
        };
        self.contents(Model::Pc8001, kind)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Returns an image that begins with the given bytes, and is blank after them except for what identifies its kind.
    pub(crate) fn image(kind: Kind, start: &[u8]) -> Image {
        let sizes = [0x800, 0x1000, 0x2000, 0x6000, 0x8000, 0xA000, 0x2_0000];
        let size = sizes.into_iter().find(|size| kind.has_size(*size)).unwrap();
        let mut contents = vec![0; size];
        contents[..start.len()].copy_from_slice(start);
        match kind {
            Kind::NBasic => contents[0x184E..0x1851].copy_from_slice(b"1.0"),
            Kind::N80Basic => contents[0x184E..0x1851].copy_from_slice(b"1.3"),
            Kind::Mk2SrN80Basic => contents[0x184E..0x1851].copy_from_slice(b"1.6"),
            Kind::Pc8031 => contents[..3].copy_from_slice(&[0xC3, 0x7E, 0x00]),
            Kind::Pc80S31 => {
                contents[..3].copy_from_slice(&[0xC3, 0x7E, 0x00]);
                contents[0x07D6..0x07D9].copy_from_slice(&[0xCD, 0xAA, 0x01]);
            }
            _ => {}
        }
        Image { label: format!("{kind:?}.rom"), contents }
    }

    /// Adds an image that a machine or a disk unit then has.
    pub(crate) fn add(roms: &mut Roms, owner: impl Into<Owner>, kind: Kind, image: Image) {
        roms.import(kind, image, &[owner.into()]).unwrap();
    }

    /// Removes all images of a kind.
    pub(crate) fn remove(roms: &mut Roms, kind: Kind) {
        roms.images.retain(|(other, _), _| *other != kind);
    }

    /// Changes the last 4 bytes of an image so that it has the checksum of a known dump.
    pub(crate) fn forge(mut contents: Vec<u8>, expected: u32) -> Vec<u8> {
        // Each step of the CRC without data can be undone, as only the reversed polynomial has the highest bit.
        const POLYNOMIAL: u32 = 0xEDB8_8320;
        let last = contents.len() - 4;
        let mut state = (0..32).fold(!expected, |state, _| {
            if state & 0x8000_0000 != 0 {
                (state ^ POLYNOMIAL) << 1 | 1
            } else {
                state << 1
            }
        });
        state ^= !checksum(&contents[..last]);
        contents[last..].copy_from_slice(&state.to_le_bytes());
        assert_eq!(expected, checksum(&contents));
        contents
    }

    /// The BASICs, the character generators and the firmware of the disk units are recognized. Other files of the same
    /// sizes are not, such as the BASIC of a PC-8801.
    #[test]
    fn identification() {
        let known = |kind: &Kind| !kind.is_optional();
        for kind in Kind::ALL {
            let identified = Kind::identify(&image(kind, &[]).contents);
            // The other blank images of 2 KB look like a character generator.
            if kind != Kind::Pc8011Proms && kind != Kind::Pc8012Prom {
                assert_eq!(Some(kind).filter(known), identified);
            }
        }
        for size in [0, 0x800, 0x801, 0x1000, 0x2000, 0x6000, 0x6001, 0x8000, 0x8001, 0xA001] {
            assert_eq!(None, Kind::identify(&vec![0x5A; size]), "{size}");
        }
        let mut contents = image(Kind::N80Basic, &[]).contents;
        contents[0x1850] = b'8';
        assert_eq!(None, Kind::identify(&contents));
    }

    /// Known dumps have the kind and the label of the list, whatever their files are called.
    #[test]
    fn known_dumps() {
        for (checksum, kind, label) in KNOWN_DUMPS {
            let sizes = [0x800, 0x1000, 0x2000, 0x6000, 0x8000, 0xA000, 0x2_0000];
            let size = sizes.into_iter().find(|size| kind.has_size(*size)).unwrap();
            let image = Image::new("file.bin", forge(vec![0; size], checksum));
            assert_eq!((label, Ok(kind)), (&image.label[..], image.kind()));
            let labels = KNOWN_DUMPS.into_iter().filter(|(_, other, _)| *other == kind);
            assert_eq!(1, labels.filter(|(.., other)| *other == label).count());
        }
        assert_eq!("file.bin", Image::new("file.bin", vec![0; 0x800]).label);
    }

    /// The contents of a file tell its kind. The user is told what to do with those that are not recognized.
    #[test]
    fn files() {
        let directory = tempfile::tempdir().unwrap();
        let firmware = image(Kind::Pc80S31, &[]);
        let path = directory.path().join(&firmware.label);
        std::fs::write(&path, &firmware.contents).unwrap();
        assert_eq!((vec![(path.clone(), firmware)], vec![]), open(vec![path]));

        let path = directory.path().join("a.zip");
        std::fs::write(&path, [0; 0x800]).unwrap();
        let expected = files::unusable(&path, "its files have to be extracted first");
        assert_eq!((vec![], vec![expected]), open(vec![path]));
        for (size, error) in [
            (0x800, "ROM images like this one have to be imported in the settings"),
            (0x2_0000, "ROM images like this one have to be imported in the settings"),
            (0x900, "its format is not known"),
        ] {
            assert_eq!(Err(error), Image::new("a.bin", vec![0x5A; size]).kind());
        }
    }

    /// The chips of N-BASIC are joined in the right order. The user is told if some are missing.
    #[test]
    fn parts() {
        let directory = tempfile::tempdir().unwrap();
        let write = |name: &str, contents: &[u8]| {
            let path = directory.path().join(name);
            std::fs::write(&path, contents).unwrap();
            path
        };
        // The first chip is that of 1.10 and of the PC-8001BE, and the others are those of the latter.
        let (_, chips) = PARTS[3];
        let contents =
            [1, 2, 3].map(|byte| forge(vec![byte; ROM_SIZE], chips[usize::from(byte) - 1]));
        let paths = [("c", 0), ("a", 1), ("b", 2)].map(|(name, chip)| write(name, &contents[chip]));
        let (images, errors) = open(paths.to_vec());
        assert_eq!((1, 0), (images.len(), errors.len()));
        assert_eq!(contents.concat(), images[0].1.contents);

        let error = "all 3 files of the N-BASIC ROM have to be imported at once";
        for count in [1, 2] {
            let expected = paths[..count].iter().map(|path| files::unusable(path, error));
            assert_eq!((vec![], expected.collect()), open(paths[..count].to_vec()));
        }
        // Another file can already have them all.
        let whole = Image::new("whole", contents.concat());
        let path = write("whole", &whole.contents);
        assert_eq!((vec![(path.clone(), whole)], vec![]), open(vec![paths[1].clone(), path]));

        // The first half of the characters of the PC-8001mkIISR is also the ROM of the PC-8001.
        let (_, halves) = PARTS[4];
        let halves = [0, 1].map(|half| {
            write(
                &half.to_string(),
                &forge(vec![half; CHARACTER_ROM_SIZE], halves[usize::from(half)]),
            )
        });
        let (images, errors) = open(halves.to_vec());
        let sizes: Vec<_> = images.iter().map(|(_, image)| image.contents.len()).collect();
        assert_eq!((vec![0x1000, 0x800], vec![]), (sizes, errors));
    }

    /// An image is refused if it cannot be of the chosen kind, and the previous one stays.
    #[test]
    fn chosen_images() {
        let mut roms = Roms::default();
        for (kind, sizes) in [
            (Kind::NBasic, &[0x6000][..]),
            (Kind::Characters, &[0x800]),
            (Kind::Pc8031, &[0x800]),
            (Kind::Pc80S31, &[0x800]),
            (Kind::ExpansionRom, &[0x2000]),
            (Kind::KanjiRom, &[0x2_0000]),
            // The PROMs of a PC-8011 fill from one to four sockets of 2 KB, and that of a PC-8012 or a PC-8013 only
            // one.
            (Kind::Pc8011Proms, &[0x800, 0x1000, 0x1800, 0x2000]),
            (Kind::Pc8012Prom, &[0x800]),
        ] {
            for size in
                [0, 0x800, 0x801, 0x1000, 0x1800, 0x2000, 0x2800, 0x6000, 0x1_0000, 0x2_0000]
            {
                let image = Image { label: size.to_string(), contents: vec![0x5A; size] };
                assert_eq!(sizes.contains(&size), roms.insert(kind, image).is_ok(), "{kind}");
            }
            assert_eq!(sizes.len(), roms.images(kind).len());
        }

        for (kind, other, error) in [
            (Kind::Pc8031, Kind::NBasic, "it has 24 KB, expected 2 KB"),
            (Kind::Pc8031, Kind::Pc80S31, "it is not the disk unit ROM of a PC-8031"),
            (Kind::Pc80S31, Kind::Characters, "it is not the disk unit ROM of a PC-80S31"),
            (Kind::Characters, Kind::Pc8031, "it is not the character generator ROM of a PC-8001"),
            (Kind::N80Basic, Kind::Mk2SrN80Basic, "it is not the N80-BASIC ROM of a PC-8001mkII"),
        ] {
            assert_eq!(Err(error.to_string()), roms.insert(kind, image(other, &[])));
        }
    }

    /// Returns the label of the image that a machine or a disk unit has.
    fn label(roms: &Roms, owner: impl Into<Owner>, kind: Kind) -> Option<&str> {
        roms.image(owner, kind).map(|(_, image)| &image.label[..])
    }

    /// There are several versions of an image, from which each model has its own choice. An image keeps its label if it
    /// is imported again, and another one with the same label gets a number.
    #[test]
    fn versions() {
        const KIND: Kind = Kind::Characters;
        let mut roms = Roms::default();
        let missing = |roms: &Roms, model| -> Vec<_> {
            roms.missing(model, None).into_iter().map(|(_, kind)| kind).collect()
        };
        assert_eq!([Kind::NBasic, KIND], *missing(&roms, Model::Pc8001));
        let labels = |roms: &Roms| {
            [Model::Pc8001, Model::Pc8001Mk2]
                .map(|model| label(roms, model, KIND).unwrap().to_string())
        };
        let mut import = |label: &str, byte, model: Model| {
            add(&mut roms, model, KIND, Image { label: label.into(), ..image(KIND, &[byte]) });
            labels(&roms)
        };
        assert_eq!(["b", "b"], import("b", 0, Model::Pc8001));
        assert_eq!(["b", "b"], import("c", 0, Model::Pc8001));
        // The other model keeps its image, even if the new one comes before it in the list.
        assert_eq!(["a", "b"], import("a", 1, Model::Pc8001));
        assert_eq!(["a", "a (2)"], import("a", 2, Model::Pc8001Mk2));
        assert_eq!([Kind::NBasic], *missing(&roms, Model::Pc8001));
        assert_eq!(3, missing(&roms, Model::Pc8001Mk2Sr).len());

        // Another one takes the place of an image that is gone, unless it can be left out.
        let (checksum, _) = roms.image(Model::Pc8001, KIND).unwrap();
        roms.images.remove(&(KIND, checksum));
        assert_eq!(["a (2)", "a (2)"], labels(&roms));
        roms.insert(Kind::KanjiRom, image(Kind::KanjiRom, &[])).unwrap();
        assert_eq!(None, roms.image(Model::Pc8001Mk2, Kind::KanjiRom));
    }

    /// The characters change along with N-BASIC between those of the PC-8001 and those of the PC-8001BE, but others
    /// stay.
    #[test]
    fn characters_of_the_pc8001be() {
        const OWNER: Owner = Owner::Machine(Model::Pc8001);
        const N_BASIC: u32 = 0x1E02_D93F;
        let other_n_basic = checksum(&image(Kind::NBasic, &[]).contents);
        let other_characters = checksum(&image(Kind::Characters, &[]).contents);
        let mut roms = Roms::default();
        let mut insert = |kind, checksum| {
            let image =
                Image { contents: forge(image(kind, &[]).contents, checksum), label: "".into() };
            roms.insert(kind, image).unwrap();
        };
        insert(Kind::NBasic, N_BASIC);
        insert(Kind::NBasic, PC8001BE_N_BASIC);
        insert(Kind::Characters, PC8001_CHARACTERS);
        insert(Kind::Characters, other_characters);
        let characters = |roms: &Roms| roms.image(OWNER, Kind::Characters).unwrap().0;
        roms.choose(OWNER, Kind::Characters, Some(PC8001_CHARACTERS));
        roms.choose(OWNER, Kind::NBasic, Some(PC8001BE_N_BASIC));
        assert_eq!(PC8001_CHARACTERS, characters(&roms));

        let be = forge(image(Kind::Characters, &[]).contents, PC8001BE_CHARACTERS);
        roms.insert(Kind::Characters, Image { contents: be, label: "".into() }).unwrap();
        roms.insert(Kind::NBasic, image(Kind::NBasic, &[])).unwrap();
        for (basic, expected) in [
            // It was already chosen, so these characters are what the user wants.
            (PC8001BE_N_BASIC, PC8001_CHARACTERS),
            (N_BASIC, PC8001_CHARACTERS),
            (PC8001BE_N_BASIC, PC8001BE_CHARACTERS),
            (other_n_basic, PC8001_CHARACTERS),
        ] {
            roms.choose(OWNER, Kind::NBasic, Some(basic));
            assert_eq!(expected, characters(&roms));
        }
        for (characters_before, basic) in
            [(PC8001BE_CHARACTERS, N_BASIC), (other_characters, PC8001BE_N_BASIC)]
        {
            roms.choose(OWNER, Kind::Characters, Some(characters_before));
            roms.choose(OWNER, Kind::NBasic, Some(basic));
            assert_eq!(characters_before, characters(&roms));
        }
    }

    /// Each disk unit has the firmware that is made for it, unless the user chooses another one. The units with a
    /// single side also run with that of the PC-8031-2W.
    #[test]
    fn firmware() {
        use disk_unit::Model::*;
        let label = |roms: &Roms, unit| {
            label(roms, unit, Kind::firmware(unit)).unwrap_or("none").to_string()
        };
        let labels = |roms: &Roms| [Pc8031, Pc8031_2W, Pc80S31].map(|unit| label(roms, unit));
        let [one_sided, two_sided, pc80s31] = ["1W", "2W", "S31"].map(|label| {
            let kind = if label == "S31" { Kind::Pc80S31 } else { Kind::Pc8031 };
            let mut contents = image(kind, &[]).contents;
            contents[0x07EF] = if label == "1W" { 0xFF } else { 0xEF };
            Image { label: label.into(), contents }
        });
        let mut roms = Roms::default();
        add(&mut roms, Pc8031_2W, Kind::Pc8031, two_sided.clone());
        assert_eq!(["2W", "2W", "none"], labels(&roms));
        add(&mut roms, Model::Pc8001, Kind::NBasic, image(Kind::NBasic, &[]));
        add(&mut roms, Model::Pc8001, Kind::Characters, image(Kind::Characters, &[]));
        for unit in [None, Some(Pc8031), Some(Pc80S31)] {
            let expected =
                unit.filter(|unit| *unit == Pc80S31).map(|unit| (unit.into(), Kind::Pc80S31));
            assert_eq!(expected.into_iter().collect::<Vec<_>>(), roms.missing(Model::Pc8001, unit));
        }
        let one = checksum(&one_sided.contents);
        let two = checksum(&two_sided.contents);
        roms.import(Kind::Pc8031, one_sided, &[]).unwrap();
        add(&mut roms, Pc80S31, Kind::Pc80S31, pc80s31);
        assert_eq!(["1W", "2W", "S31"], labels(&roms));
        roms.choose(Pc8031_1W.into(), Kind::Pc8031, Some(two));
        assert_eq!(["1W", "2W"], [Pc8031_1V, Pc8031_1W].map(|unit| label(&roms, unit)));
        // The PC-8031-2W does not take the other one.
        roms.images.remove(&(Kind::Pc8031, two));
        roms.choose(Pc8031_2W.into(), Kind::Pc8031, Some(one));
        assert_eq!(["1W", "none"], [Pc8031_1W, Pc8031_2W].map(|unit| label(&roms, unit)));
        assert!(roms.choices_for(Pc8031_2W.into(), Kind::Pc8031).is_empty());
        let one_sided = roms.images[&(Kind::Pc8031, one)].clone();
        for (unit, is_accepted) in [(Pc8031, true), (Pc8031_2W, false)] {
            let result = roms.import(Kind::Pc8031, one_sided.clone(), &[unit.into()]);
            assert_eq!(is_accepted, result.is_ok());
        }
    }

    /// Each expansion unit has its own PROMs.
    #[test]
    fn expansion_proms() {
        use hacchi::pc8001::{Pc8011ResetMode, RamCardJumpers, PC8012_SLOTS, PC8013_SLOTS};
        let pc8011 =
            Some(Expansion::Pc8011 { reset_mode: Pc8011ResetMode::default(), memory_packs: 0 });
        let pc8012 = Some(Expansion::Pc8012 { ram_cards: [None; PC8012_SLOTS] });
        let ram_cards = [None; PC8013_SLOTS];
        let pc8013 = Some(Expansion::Pc8013 { ram_card: RamCardJumpers::bank(0), ram_cards });
        let mut roms = Roms::default();
        let proms = Image { label: "proms".into(), contents: vec![0; 0x1800] };
        add(&mut roms, Model::Pc8001, Kind::Pc8011Proms, proms);
        let prom = image(Kind::Pc8012Prom, &[]);
        add(&mut roms, Model::Pc8001, Kind::Pc8012Prom, prom);
        let lengths = [None, Some(Expansion::Pc8033), pc8011, pc8012, pc8013]
            .map(|expansion| roms.expansion_proms(expansion).len());
        assert_eq!([0, 0, 0x1800, 0x800, 0x800], lengths);
    }
}
