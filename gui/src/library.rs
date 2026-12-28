//! The library: the folder that holds the disks, the tapes and the ROM images of the user.
//!
//! The files of other programs are imported, which only reads them. Disks become SCP images and tapes CSW images, as
//! these formats hold everything that the machine can read. The label of an item is the name of its file, so the folder
//! can also be changed outside of the program.
//!
//! The signal that the machine gets from a WAV recording depends on the load level. Its tape is a folder with a CSW
//! image for each level, named after it, until something is recorded over it. The recording goes through the circuit of
//! the model that is selected when it is imported, and has to be imported again for one with another circuit.
//!
//! A tape is protected from writes if its images are read-only, while the image of a disk has its own protection. What
//! comes from a read-only file is protected until the user removes the protection.
//!
//! ROM images are copied as they are. Each kind of image has a folder, which holds all versions. The settings tell
//! which one each machine and each disk unit has.

use crate::files;
use crate::roms::{self, checksum, known_dump, Image, Roms};
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use flate2::Compression;
use hacchi::disk::{d88, hfe, imd, scp, Disk, Id, Track};
use hacchi::tape::{
    channel_count, Check, InputCircuit, Tape, WavError, MAX_LOAD_LEVEL, NORMAL_LOAD_LEVEL,
};
use std::collections::BTreeSet;
use std::fs::DirEntry;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

/// The kinds of items.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    #[default]
    Disk,
    Tape,
}

impl Kind {
    pub const ALL: [Self; 2] = [Self::Disk, Self::Tape];

    /// Returns the kind of the medium that a file holds, according to its name.
    pub fn of(path: &Path) -> Option<Self> {
        let has_extension =
            |kind: &Self| kind.extensions().iter().any(|other| files::has_extension(path, other));
        Self::ALL.into_iter().find(has_extension)
    }

    /// Returns the extensions of the files that can be imported.
    pub fn extensions(self) -> &'static [&'static str] {
        match self {
            Self::Disk => &["d88", "hfe", "imd", "scp", "scp.gz"],
            Self::Tape => &["t88", "csw", "cmt", "wav"],
        }
    }

    /// Returns the format in which items are exported, which is also the extension of its files.
    pub fn export_extension(self) -> &'static str {
        match self {
            Self::Disk => "d88",
            Self::Tape => "t88",
        }
    }

    fn folder(self) -> &'static str {
        match self {
            Self::Disk => "Disks",
            Self::Tape => "Tapes",
        }
    }

    fn extension(self) -> &'static str {
        match self {
            Self::Disk => "scp.gz",
            Self::Tape => "csw",
        }
    }
}

/// A disk or a tape of the library.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub kind: Kind,
    pub label: String,
}

/// The images of an item: a single one, or those of a recording from load level 1 to [`MAX_LOAD_LEVEL`].
pub type Images = Vec<Vec<u8>>;

/// What a disk or a tape of a file becomes in the library.
pub struct Conversion {
    /// The item, whose label comes from the file.
    pub item: Item,
    pub images: Images,
    /// Whether a tape is protected from writes. The image of a disk has its own protection.
    is_write_protected: bool,
    differences: Differences,
}

/// What the machine does not read on a disk as it is in the file.
#[derive(Default)]
struct Differences {
    /// The sectors that do not have the same contents, each with the index of its track.
    sectors: Vec<(usize, Id)>,
    /// Whether it is a 2DD disk, whose tracks are twice as close as those of the drives.
    is_2dd: bool,
}

impl Conversion {
    /// Returns messages for the user on what the machine does not read as it is in the file. The sectors are only
    /// counted if `is_short` is set. The label can have got a number in the library.
    pub fn warnings(&self, label: &str, is_short: bool) -> Vec<String> {
        let Differences { sectors, is_2dd } = &self.differences;
        let mut warnings = Vec::new();
        if *is_2dd {
            warnings.push(format!(
                "{label} is a 2DD disk. The drives only reach every second cylinder of it."
            ));
        }
        if is_short && !sectors.is_empty() {
            let text = format!("Sectors of {label} that are not read as in the original image");
            warnings.push(format!("{text}: {}.", sectors.len()));
        } else if !sectors.is_empty() {
            let tracks = sectors.chunk_by(|(track, _), (next, _)| track == next).map(|sectors| {
                let track = sectors[0].0;
                let numbers: Vec<_> = sectors.iter().map(|(_, id)| id.r.to_string()).collect();
                format!("track {} side {} ({})", track / 2, track % 2, numbers.join(", "))
            });
            let tracks = tracks.collect::<Vec<_>>().join(", ");
            warnings.push(format!(
                "These sectors of {label} are not read as in the original image: {tracks}."
            ));
        }
        warnings
    }
}

pub struct Library {
    folder: PathBuf,
    /// The labels of the disks and those of the tapes, in alphabetical order, when they were last looked up.
    labels: [Vec<String>; 2],
    /// The kinds and the checksums of the ROM images that could not be written.
    unsaved_roms: BTreeSet<(roms::Kind, u32)>,
}

impl Library {
    /// Returns the library in the given folder, which is created once something is added to it.
    pub fn new(folder: PathBuf) -> Self {
        let mut library =
            Self { folder, labels: Default::default(), unsaved_roms: BTreeSet::new() };
        library.refresh();
        library
    }

    /// Looks up the items in the folder.
    pub fn refresh(&mut self) {
        for kind in Kind::ALL {
            let label = |entry: DirEntry| {
                let path = entry.path();
                // The host is not asked about each file, except for links.
                let file_type = entry.file_type().ok()?;
                let is_file = file_type.is_file() || file_type.is_symlink() && path.is_file();
                if is_file {
                    return files::strip_extension(&path, kind.extension());
                }
                let is_recording = kind == Kind::Tape && level_path(&path, 1).is_file();
                Some(path.file_name().filter(|_| is_recording)?.to_str()?.to_string())
            };
            let entries = std::fs::read_dir(self.folder.join(kind.folder()));
            let mut labels: Vec<_> =
                entries.into_iter().flatten().flatten().filter_map(label).collect();
            labels.sort_by_cached_key(|label| sort_key(label));
            labels.dedup();
            self.labels[kind as usize] = labels;
        }
    }

    pub fn labels(&self, kind: Kind) -> &[String] {
        &self.labels[kind as usize]
    }

    /// Returns the location of the image of an item, except for a recording.
    fn path(&self, item: &Item) -> PathBuf {
        let folder = self.folder.join(item.kind.folder());
        folder.join(format!("{}.{}", item.label, item.kind.extension()))
    }

    /// Returns the folder of a recording.
    fn recording(&self, label: &str) -> PathBuf {
        self.folder.join(Kind::Tape.folder()).join(label)
    }

    /// Returns whether an item is a recording, whose signal depends on the load level.
    pub fn is_recording(&self, item: &Item) -> bool {
        item.kind == Kind::Tape
            && !self.path(item).is_file()
            && level_path(&self.recording(&item.label), 1).is_file()
    }

    /// Returns the locations of the images of an item.
    fn paths(&self, item: &Item) -> Vec<PathBuf> {
        if self.is_recording(item) {
            level_paths(&self.recording(&item.label)).collect()
        } else {
            vec![self.path(item)]
        }
    }

    /// Reads the images of an item.
    fn images(&self, item: &Item) -> Result<Images, String> {
        self.paths(item).iter().map(|path| files::read(path, |image| Ok(image.to_vec()))).collect()
    }

    /// Returns the item that has the given label. Its own label can have other upper and lower case letters, which most
    /// hosts do not tell apart in the name of a file.
    pub fn item(&self, kind: Kind, label: &str) -> Option<Item> {
        let labels = self.labels(kind);
        let is_similar = |other: &&String| other.to_lowercase() == label.to_lowercase();
        let found = labels.iter().find(|other| *other == label);
        let label = found.or_else(|| labels.iter().find(is_similar))?.clone();
        Some(Item { kind, label })
    }

    /// Returns the item with the label of a converted one, and whether it has the same images. If the file was imported
    /// several times, this is the copy that has them.
    pub fn find(&self, Conversion { item, images, .. }: &Conversion) -> Option<(Item, bool)> {
        let mut copies =
            (1..).map_while(|number| self.item(item.kind, &numbered(&item.label, number)));
        let is_same = |copy: &Item| self.images(copy).is_ok_and(|other| other == *images);
        let first = self.item(item.kind, &item.label)?;
        Some(copies.find(is_same).map_or((first, false), |copy| (copy, true)))
    }

    /// Adds a converted disk or tape.
    pub fn import(&mut self, conversion: &Conversion) -> Result<Item, String> {
        let Conversion { item, images, is_write_protected, .. } = conversion;
        let item = self.add(item.kind, &item.label, images)?;
        if *is_write_protected {
            self.set_write_protected(&item, true)?;
        }
        Ok(item)
    }

    /// Returns an item that the library did not have, with the given label or with a number after it. It is listed from
    /// now on, although its image has yet to be written.
    pub fn new_item(&mut self, kind: Kind, label: &str) -> Item {
        // A file can have been added to the folder since the items were looked up.
        let is_free = |item: &Item| {
            self.item(kind, &item.label).is_none()
                && !self.path(item).exists()
                && !(kind == Kind::Tape && self.recording(&item.label).exists())
        };
        let mut items = (1..).map(|number| Item { kind, label: numbered(label, number) });
        let item = items.find(is_free).expect("there are enough numbers");
        let labels = &mut self.labels[kind as usize];
        let index = labels.partition_point(|label| sort_key(label) < sort_key(&item.label));
        labels.insert(index, item.label.clone());
        item
    }

    /// Adds an item with the given label, which gets a number if there is another one.
    fn add(&mut self, kind: Kind, label: &str, images: &Images) -> Result<Item, String> {
        let item = self.new_item(kind, label);
        let result = if let [image] = &images[..] {
            write(&self.path(&item), image)
        } else {
            let folder = self.recording(&item.label);
            let mut levels = level_paths(&folder).zip(images);
            let result = levels.try_for_each(|(path, image)| write(&path, image));
            if result.is_err() {
                // The levels that could be written would otherwise look like a recording.
                let _ = remove_recording(&folder);
            }
            result
        };
        if result.is_err() {
            self.refresh();
        }
        result.map(|()| item)
    }

    /// Adds a disk with the given label, which gets a number if there is another one.
    pub fn add_disk(&mut self, label: &str, disk: &Disk) -> Result<Item, String> {
        self.add(Kind::Disk, label, &vec![disk_image(disk)])
    }

    /// Adds a tape that is not a recording with the given label, which gets a number if there is another one.
    pub fn add_tape(&mut self, label: &str, tape: &Tape) -> Result<Item, String> {
        self.add(Kind::Tape, label, &vec![tape.to_csw()])
    }

    /// Reads a disk. It is protected from writes if its image is read-only.
    pub fn read_disk(&self, item: &Item) -> Result<Disk, String> {
        let path = self.path(item);
        let mut disk = files::read(&path, read_image)?;
        disk.is_write_protected |= files::is_read_only(&path);
        Ok(disk)
    }

    /// Returns a function that writes a disk, for a thread.
    pub fn disk_writer(
        &self,
        item: &Item,
        disk: &Disk,
    ) -> impl FnOnce() -> Result<(), String> + Send + 'static {
        let (path, disk) = (self.path(item), disk.clone());
        move || write(&path, &disk_image(&disk))
    }

    /// Checks what a computer with the given circuit receives from a tape at each load level. Returns this and the best
    /// level, which is the closest one to the normal level if there are several.
    pub fn check_tape(&self, item: &Item, circuit: InputCircuit) -> (Vec<Check>, u8) {
        // The user is told that an image cannot be read once its level is chosen.
        let check = |level| self.read_tape_image(item, level).map(|tape| tape.check(circuit));
        if !self.is_recording(item) {
            let check = check(NORMAL_LOAD_LEVEL).unwrap_or_default();
            return (vec![check; usize::from(MAX_LOAD_LEVEL)], NORMAL_LOAD_LEVEL);
        }
        let checks = at_levels(|level| check(level).unwrap_or_default());
        let mut levels: Vec<_> = (1..=MAX_LOAD_LEVEL).collect();
        levels.sort_by_key(|level| NORMAL_LOAD_LEVEL.abs_diff(*level));
        let best = Check::best(levels.iter().map(|level| checks[usize::from(*level) - 1]));
        let level = levels[best.expect("there are several levels")];
        (checks, level)
    }

    /// Reads a tape, with the signal that a recording gives at the given load level. It has the length of a cassette.
    pub fn read_tape(&self, item: &Item, load_level: u8) -> Result<Tape, String> {
        self.read_tape_image(item, load_level).map(Tape::fit_cassette)
    }

    fn read_tape_image(&self, item: &Item, load_level: u8) -> Result<Tape, String> {
        let path = if self.is_recording(item) {
            level_path(&self.recording(&item.label), load_level)
        } else {
            self.path(item)
        };
        files::read(&path, |image| Tape::from_csw(image).map_err(|error| error.to_string()))
    }

    /// Returns a function that writes a tape, for a thread. The tape takes the place of a recording, whose other load
    /// levels are no longer those of this tape.
    pub fn tape_writer(
        &self,
        item: &Item,
        tape: Tape,
    ) -> impl FnOnce() -> Result<(), String> + Send + 'static {
        let (path, folder) = (self.path(item), self.recording(&item.label));
        move || {
            write(&path, &tape.to_csw())?;
            remove_recording(&folder)
        }
    }

    /// Returns whether a tape is protected from writes.
    pub fn is_write_protected(&self, tape: &Item) -> bool {
        files::is_read_only(&self.paths(tape)[0])
    }

    /// Protects a tape from writes, or removes the protection.
    pub fn set_write_protected(&self, tape: &Item, is_protected: bool) -> Result<(), String> {
        self.paths(tape).iter().try_for_each(|path| files::set_read_only(path, is_protected))
    }

    /// Changes the label of an item, and returns the item with the new one.
    pub fn rename(&mut self, item: &Item, label: &str) -> Result<Item, String> {
        /// The characters that Windows does not accept in the name of a file.
        const RESERVED: &str = "\\/:*?\"<>|";
        let label = label.trim();
        if label.is_empty()
            || label.ends_with('.')
            || label
                .contains(|character: char| RESERVED.contains(character) || character.is_control())
        {
            let reserved = RESERVED.chars().map(String::from).collect::<Vec<_>>().join(" ");
            return Err(format!("A name cannot be empty, end in a dot or have one of {reserved}"));
        }
        let renamed = Item { kind: item.kind, label: label.into() };
        self.refresh();
        // The item itself is found if only upper and lower case letters change.
        if self.item(item.kind, label).is_some_and(|other| other != *item) {
            return Err(format!("{label} is already in the library."));
        }
        let (from, to) = if self.is_recording(item) {
            (self.recording(&item.label), self.recording(label))
        } else {
            (self.path(item), self.path(&renamed))
        };
        std::fs::rename(from, to)
            .map_err(|error| format!("{} cannot be renamed: {error}.", item.label))?;
        self.refresh();
        Ok(renamed)
    }

    /// Adds a copy of an item.
    pub fn duplicate(&mut self, item: &Item) -> Result<Item, String> {
        self.add(item.kind, &item.label, &self.images(item)?)
    }

    pub fn delete(&mut self, item: &Item) -> Result<(), String> {
        let result = if self.is_recording(item) {
            remove_recording(&self.recording(&item.label))
        } else {
            let result = std::fs::remove_file(self.path(item));
            result.map_err(|error| format!("{} cannot be deleted: {error}.", item.label))
        };
        self.refresh();
        result
    }

    /// Returns the folder that holds the ROM images of a kind.
    fn rom_folder(&self, kind: roms::Kind) -> PathBuf {
        self.folder.join("ROMs").join(kind.folder())
    }

    /// Reads the files in the folder of a kind of ROM image. Those that cannot be read give an error.
    fn rom_files(
        &self,
        kind: roms::Kind,
    ) -> impl Iterator<Item = (PathBuf, Result<Image, String>)> {
        let files = std::fs::read_dir(self.rom_folder(kind)).into_iter().flatten().flatten();
        let paths: BTreeSet<_> = files.map(|file| file.path()).collect();
        paths.into_iter().map(|path| {
            let image = Image::read(&path);
            (path, image)
        })
    }

    /// Reads the ROM images. Returns a message for the user for each file that cannot be used, if there is no other one
    /// of the same kind.
    pub fn read_roms(&self) -> (Roms, Vec<String>) {
        let (mut roms, mut errors) = (Roms::default(), Vec::new());
        for kind in roms::Kind::ALL {
            // The user, or the host, can have put other files there.
            let mut unusable = Vec::new();
            for (path, image) in self.rom_files(kind) {
                let result = image.and_then(|image| {
                    let result = roms.insert(kind, image);
                    result.map_err(|error| files::unusable(&path, error))
                });
                unusable.extend(result.err());
            }
            if roms.images(kind).is_empty() {
                errors.append(&mut unusable);
            }
        }
        (roms, errors)
    }

    /// Writes the ROM images that are not among the previous ones, and deletes the previous ones that are gone. Returns
    /// the errors.
    pub fn write_roms(&mut self, roms: &Roms, previous: &Roms) -> Vec<String> {
        let mut errors = Vec::new();
        let keys = |roms: &Roms| roms.images.keys().copied().collect::<BTreeSet<_>>();
        let (keys, previous) = (keys(roms), keys(previous));
        // An image that could not be written is tried again.
        self.unsaved_roms.extend(&keys - &previous);
        self.unsaved_roms.retain(|key| keys.contains(key));
        for kind in roms::Kind::ALL {
            // The user can have given other names to the files, so their contents tell which images they are.
            for (path, image) in self.rom_files(kind) {
                let Ok(image) = image else { continue };
                let key = (kind, checksum(&image.contents));
                self.unsaved_roms.remove(&key);
                if previous.contains(&key) && !keys.contains(&key) {
                    let result = std::fs::remove_file(&path);
                    let result = result
                        .map_err(|error| format!("{} cannot be deleted: {error}.", path.display()));
                    errors.extend(result.err());
                }
            }
        }
        for key in self.unsaved_roms.clone() {
            let (image, folder) = (&roms.images[&key], self.rom_folder(key.0));
            // The name of a known dump has no extension.
            let extension = if known_dump(&image.contents).is_some() { ".rom" } else { "" };
            let names = (1..).map(|number| numbered(&image.label, number) + extension);
            let mut paths = names.map(|name| folder.join(name));
            let path = paths.find(|path| !path.exists()).expect("there are enough numbers");
            let result = create_folder(&folder);
            match result.and_then(|()| files::write(&path, &image.contents)) {
                Ok(()) => _ = self.unsaved_roms.remove(&key),
                Err(error) => errors.push(error),
            }
        }
        errors
    }

    /// Writes an item in the format for other programs. A tape is read by the given circuit, and a recording at the
    /// given load level, or at the best one.
    pub fn export(
        &self,
        item: &Item,
        path: &Path,
        circuit: InputCircuit,
        load_level: Option<u8>,
    ) -> Result<(), String> {
        let image = match item.kind {
            Kind::Disk => d88::write(&self.read_disk(item)?),
            Kind::Tape => {
                let level = load_level.unwrap_or_else(|| self.check_tape(item, circuit).1);
                self.read_tape(item, level)?.to_t88(circuit)
            }
        };
        files::write(path, &image)
    }
}

/// Returns what the labels are sorted by.
fn sort_key(label: &str) -> (String, String) {
    (label.to_lowercase(), label.to_string())
}

/// Returns the label that a file of a known kind gives to what it holds. Windows leaves out dots and spaces at the end
/// of a name.
fn file_label(path: &Path) -> String {
    let extensions = Kind::ALL.into_iter().flat_map(Kind::extensions);
    let mut labels = extensions.filter_map(|extension| files::strip_extension(path, extension));
    labels.next().unwrap_or_default().trim_end_matches(['.', ' ']).into()
}

/// Returns the label of one of the disks of a file or of a saved state.
pub fn disk_label(name: &str, number: usize) -> String {
    format!("{name} (disk {number})")
}

/// Returns a label with a number, which only the copies of an item have.
pub fn numbered(label: &str, number: usize) -> String {
    if number > 1 {
        format!("{label} ({number})")
    } else {
        label.into()
    }
}

/// Returns the location of the image of a recording at a load level.
fn level_path(folder: &Path, load_level: u8) -> PathBuf {
    folder.join(format!("{load_level}.csw"))
}

/// Returns the locations of the images of a recording, from load level 1 to [`MAX_LOAD_LEVEL`].
fn level_paths(folder: &Path) -> impl Iterator<Item = PathBuf> + '_ {
    (1..=MAX_LOAD_LEVEL).map(|level| level_path(folder, level))
}

/// Writes an image, whose folder is created if it is not there yet.
fn write(path: &Path, image: &[u8]) -> Result<(), String> {
    create_folder(path.parent().expect("images are in a folder"))?;
    files::write(path, image)
}

fn create_folder(folder: &Path) -> Result<(), String> {
    std::fs::create_dir_all(folder)
        .map_err(|error| format!("{} cannot be created: {error}.", folder.display()))
}

/// Removes the images of a recording, and its folder unless the user has put something else in it.
fn remove_recording(folder: &Path) -> Result<(), String> {
    for path in level_paths(folder) {
        if path.exists() {
            std::fs::remove_file(&path)
                .map_err(|error| format!("{} cannot be deleted: {error}.", path.display()))?;
        }
    }
    let _ = std::fs::remove_dir(folder);
    Ok(())
}

/// Returns the files in a folder, and in those that it has, that hold disks or tapes, in the order of their names.
pub fn files_in(folder: &Path) -> Vec<PathBuf> {
    let mut entries: Vec<_> = std::fs::read_dir(folder).into_iter().flatten().flatten().collect();
    entries.sort_by_cached_key(|entry| entry.file_name().to_string_lossy().to_lowercase());
    let files = entries.into_iter().flat_map(|entry| {
        let path = entry.path();
        // A link to a folder is not followed, as it can lead back to this one.
        if entry.file_type().is_ok_and(|file_type| file_type.is_dir()) {
            files_in(&path)
        } else {
            Kind::of(&path).map(|_| path).into_iter().collect()
        }
    });
    files.collect()
}

/// Converts the disks or the tape of a file. A D88 file can hold several disks. The signal of a WAV recording goes
/// through the given circuit.
pub fn convert(path: &Path, circuit: InputCircuit) -> Result<Vec<Conversion>, String> {
    let kind = Kind::of(path).ok_or_else(|| files::unusable(path, "its format is not known"))?;
    let images = files::read(path, |file| match kind {
        Kind::Disk => convert_disks(path, file),
        Kind::Tape if files::has_extension(path, "wav") => {
            Ok(vec![(convert_recording(file, circuit)?, Differences::default())])
        }
        Kind::Tape => {
            let tape = Tape::from_file(file, circuit).map_err(|error| error.to_string())?;
            Ok(vec![(vec![tape.to_csw()], Differences::default())])
        }
    })?;
    let (name, count) = (file_label(path), images.len());
    let is_write_protected = kind == Kind::Tape && files::is_read_only(path);
    let conversions = (1..).zip(images).map(|(number, (images, differences))| {
        let label = if count > 1 { disk_label(&name, number) } else { name.clone() };
        Conversion { item: Item { kind, label }, images, is_write_protected, differences }
    });
    Ok(conversions.collect())
}

/// Converts the disks of a file, in the format that its extension gives. Returns their images, each with what is
/// different on the disk.
fn convert_disks(path: &Path, file: &[u8]) -> Result<Vec<(Images, Differences)>, String> {
    // The disks, and the sectors of each track if the format only has these.
    let disks = if files::has_extension(path, "hfe") {
        vec![(hfe::read(file).map_err(|error| error.to_string())?, Vec::new())]
    } else if files::has_extension(path, "imd") {
        let read = || Ok((imd::read(file)?, imd::sectors(file)?));
        vec![read().map_err(|error: imd::Error| error.to_string())?]
    } else if files::has_extension(path, "scp") {
        vec![(scp::read(file).map_err(|error| error.to_string())?, Vec::new())]
    } else if files::has_extension(path, "scp.gz") {
        vec![(read_image(file)?, Vec::new())]
    } else {
        let disks = d88::split(file).into_iter();
        let disks = disks.map(|image| Ok((d88::read(image)?, d88::sectors(image)?)));
        disks.collect::<Result<_, _>>().map_err(|error: d88::Error| error.to_string())?
    };
    let convert = |(mut disk, tracks): (Disk, Vec<_>)| {
        disk.is_write_protected |= files::is_read_only(path);
        let sectors = disk.compare(&tracks);
        let is_2dd = disk.is_96_tpi && is_2dd(&disk);
        if disk.is_96_tpi && !is_2dd {
            let mut index = 0..;
            disk.tracks.retain(|_| index.next().is_some_and(|index| index % 4 < 2));
            disk.is_96_tpi = false;
        }
        (vec![disk_image(&disk)], Differences { sectors, is_2dd })
    };
    Ok(disks.into_iter().map(convert).collect())
}

/// Returns whether a disk with the tracks of a drive for 2DD disks is one. It can also be a 2D disk that was read in
/// such a drive, which only has every second cylinder. If there are sectors on the others all the same, they come from
/// the cylinders next to them, and have the same numbers.
fn is_2dd(disk: &Disk) -> bool {
    let has_number = |index: usize, number: usize| {
        let sectors = disk.tracks.get(index).and_then(Option::as_ref).map(Track::sectors);
        sectors.into_iter().flatten().any(|sector| usize::from(sector.id.c) == number)
    };
    let mut indexes = (0..disk.tracks.len()).filter(|index| index % 4 >= 2);
    indexes.any(|index| {
        let cylinder = index / 2;
        has_number(index, cylinder)
            && !has_number(index - 2, cylinder)
            && !has_number(index + 2, cylinder)
    })
}

/// Returns the image of a disk. It is compressed, which makes that of a recorded disk 2.5 times smaller, and that of a
/// disk that was laid out from its sectors about 10 times.
fn disk_image(disk: &Disk) -> Vec<u8> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
    let result = encoder.write_all(&scp::write(disk)).and_then(|()| encoder.finish());
    result.expect("a vector can always be written")
}

/// Reads a disk from its image in the library.
fn read_image(image: &[u8]) -> Result<Disk, String> {
    let mut file = Vec::new();
    GzDecoder::new(image).read_to_end(&mut file).map_err(|error| error.to_string())?;
    scp::read(&file).map_err(|error| error.to_string())
}

/// Converts a WAV recording at each load level.
///
/// The channels are mixed, unless a single one is better at its best level. This is the case of 3 of 13 stereo
/// recordings of real tapes, where the other channel is damaged or has another signal.
fn convert_recording(file: &[u8], circuit: InputCircuit) -> Result<Images, String> {
    let convert = |channel| -> Result<(Check, Images), WavError> {
        let levels = at_levels(|level| {
            let tape = Tape::from_wav(file, circuit, level, channel)?;
            Ok((tape.check(circuit), tape.to_csw()))
        });
        let levels = levels.into_iter().collect::<Result<Vec<_>, _>>()?;
        let (checks, images): (Vec<_>, Vec<_>) = levels.into_iter().unzip();
        let best = Check::best(checks.iter().copied()).expect("there are several levels");
        Ok((checks[best], images))
    };
    let convert_all = || {
        let channels = channel_count(file)?;
        let mut versions = vec![convert(None)?];
        // Channels with opposite signals cancel each other out.
        let is_good = |check: Check| check.bytes > 0 && check.errors == 0;
        if channels > 1 && !is_good(versions[0].0) {
            for channel in 0..channels {
                versions.push(convert(Some(channel))?);
            }
        }
        let best = Check::best(versions.iter().map(|(check, _)| *check));
        Ok(versions.swap_remove(best.expect("there is a version")).1)
    };
    convert_all().map_err(|error: WavError| error.to_string())
}

/// Calls a function for each load level. Half of the levels are handled at the same time, as each one takes up to a
/// second and 200 MB for a long recording.
fn at_levels<T: Send>(function: impl Fn(u8) -> T + Sync) -> Vec<T> {
    let function = &function;
    let levels: Vec<_> = (1..=MAX_LOAD_LEVEL).collect();
    let halves = levels.chunks(levels.len().div_ceil(2)).flat_map(|levels| {
        std::thread::scope(|scope| {
            let threads: Vec<_> =
                levels.iter().map(|&level| scope.spawn(move || function(level))).collect();
            let results = threads.into_iter().map(|thread| thread.join());
            results.map(|result| result.expect("the function returns")).collect::<Vec<_>>()
        })
    });
    halves.collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use hacchi::disk::{Density, Sector};
    use tempfile::{tempdir, TempDir};

    const CIRCUIT: InputCircuit = InputCircuit::PC8001;

    fn library(directory: &TempDir) -> Library {
        Library::new(directory.path().join("library"))
    }

    fn item(kind: Kind, label: &str) -> Item {
        Item { kind, label: label.into() }
    }

    /// Writes a file outside of the library, and returns its location.
    fn file(directory: &TempDir, name: &str, contents: &[u8]) -> PathBuf {
        let path = directory.path().join(name);
        std::fs::write(&path, contents).unwrap();
        path
    }

    /// Imports a file, and returns its items.
    fn import(library: &mut Library, path: &Path) -> Result<Vec<Item>, String> {
        convert(path, CIRCUIT)?.iter().map(|conversion| library.import(conversion)).collect()
    }

    /// Returns a WAV file whose channels have the signals of the given tapes.
    pub(crate) fn recording(tapes: &[&Tape]) -> Vec<u8> {
        const RATE: u32 = 44_100;

        let channel = |tape: &&Tape| {
            let mut samples = Vec::<u8>::new();
            let mut time = 0;
            for (index, interval) in tape.intervals().iter().enumerate() {
                time += interval;
                let count = (time * u64::from(RATE)).div_ceil(Tape::RATE.into());
                samples.resize(count as usize, [0x40, 0xC0][index % 2]);
            }
            samples
        };
        let channels: Vec<_> = tapes.iter().map(channel).collect();
        let length = channels.iter().map(Vec::len).min().unwrap();
        let samples =
            (0..length).flat_map(|index| channels.iter().map(move |samples| samples[index]));

        // Samples of 8 bits without compression.
        let mut file = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0".to_vec();
        file.extend([channels.len() as u8, 0]);
        file.extend(RATE.to_le_bytes());
        file.extend([0, 0, 0, 0, channels.len() as u8, 0, 8, 0]);
        file.extend(b"data");
        file.extend(((length * channels.len()) as u32).to_le_bytes());
        file.extend(samples);
        file
    }

    /// Returns a disk that has a sector with the given record number on a track.
    fn disk(track: usize, r: u8) -> Disk {
        let sector = Sector {
            id: Id { c: 0, h: 0, r, n: 1 },
            density: Density::Mfm,
            is_deleted: false,
            has_id_error: false,
            data: Some((vec![r; 256], false)),
        };
        let mut disk = Disk::unformatted(80);
        disk.tracks[track] = Some(Track::new(Density::Mfm, &[sector]));
        disk
    }

    /// Returns an HFE image of the first 4 tracks of a disk.
    fn hfe_image(disk: &Disk) -> Vec<u8> {
        let mut image = vec![0xFF; 0x400];
        image[..8].copy_from_slice(b"HXCPICFE");
        let write_allowed = if disk.is_write_protected { 0x00 } else { 0xFF };
        image[8..0x15].copy_from_slice(&[0, 2, 2, 0, 250, 0, 0, 0, 7, 1, 1, 0, write_allowed]);
        for cylinder in 0..2u8 {
            let entry = [image.len() as u16 / 512, 25_000].map(u16::to_le_bytes);
            image[0x200 + usize::from(cylinder) * 4..][..4].copy_from_slice(entry.as_flattened());
            let sides = [0, 1].map(|head| {
                let track = disk.track(cylinder, head);
                let cells = track.map_or(vec![false; 100_000], Track::cells);
                let byte = |cells: &[bool]| {
                    (0..8).fold(0, |byte, cell| byte | u8::from(cells[cell]) << cell)
                };
                let mut bytes: Vec<u8> = cells.chunks(8).map(byte).collect();
                bytes.resize(12_544, 0);
                bytes
            });
            let blocks = sides[0].chunks(256).zip(sides[1].chunks(256));
            image.extend(blocks.flat_map(|(side_0, side_1)| [side_0, side_1].concat()));
        }
        image
    }

    /// Disks are imported from all formats, and keep their protection from writes. The files are left alone.
    #[test]
    fn disks() {
        let directory = tempdir().unwrap();
        let mut library = library(&directory);
        let mut expected = disk(3, 1);
        expected.is_write_protected = true;
        let images = [("d88.D88", d88::write(&expected)), ("hfe.hfe", hfe_image(&expected))];
        for (name, image) in images {
            let path = file(&directory, name, &image);
            let items = import(&mut library, &path).unwrap();
            assert_eq!([item(Kind::Disk, &name[..3])], *items);
            let read = library.read_disk(&items[0]).unwrap();
            assert!(read.is_write_protected);
            assert_eq!(expected.tracks, read.tracks[..80]);
            assert_eq!(image, std::fs::read(&path).unwrap());
        }
        // A track of a sector of 256 bytes, all 5A.
        let image = [&b"IMD 1.20: 01/01/2026 00:00:00\x1A"[..], &[5, 0, 0, 1, 1, 1, 2, 0x5A]];
        let path = file(&directory, "imd.imd", &image.concat());
        // The image is not protected, but the file is.
        files::set_read_only(&path, true).unwrap();
        let items = import(&mut library, &path).unwrap();
        let read = library.read_disk(&items[0]).unwrap();
        assert!(read.is_write_protected);
        assert_eq!(
            Some((vec![0x5A; 256], false)),
            read.tracks[0].as_ref().unwrap().sectors()[0].data
        );
        // The compressed images of the library can be imported as well.
        let path = file(&directory, "scp.scp", &scp::write(&expected));
        let items = import(&mut library, &path).unwrap();
        let path =
            file(&directory, "other.SCP.gz", &std::fs::read(library.path(&items[0])).unwrap());
        for item in [&items[0], &import(&mut library, &path).unwrap()[0]] {
            assert_eq!(Ok(&expected), library.read_disk(item).as_ref());
        }
        assert_eq!(["d88", "hfe", "imd", "other", "scp"], *library.labels(Kind::Disk));

        for name in ["invalid.scp", "invalid.scp.gz", "invalid.d88", "invalid.rom"] {
            let error = import(&mut library, &file(&directory, name, &[0; 16])).unwrap_err();
            assert!(error.contains(&format!("{name} cannot be used: ")), "{error}");
        }
        assert_eq!(5, library.labels(Kind::Disk).len());
    }

    /// Each disk of a D88 file is imported.
    #[test]
    fn several_disks() {
        let directory = tempdir().unwrap();
        let mut library = library(&directory);
        let images = [1, 2].map(|r| {
            let mut image = d88::write(&disk(0, r));
            let size = image.len() as u32;
            image[0x1C..0x20].copy_from_slice(&size.to_le_bytes());
            image
        });
        let path = file(&directory, "game.d88", &[&images.concat()[..], &[0; 32]].concat());
        let items = import(&mut library, &path).unwrap();
        assert_eq!(["game (disk 1)", "game (disk 2)"], *library.labels(Kind::Disk));
        for (r, item) in (1..).zip(&items) {
            assert_eq!(disk(0, r).tracks[0], library.read_disk(item).unwrap().tracks[0]);
        }
    }

    /// A 2D disk that was read in a drive for 2DD disks only keeps its own cylinders, and a 2DD disk keeps all.
    #[test]
    fn track_pitch() {
        let directory = tempdir().unwrap();
        let mut library = library(&directory);
        // The drive finds cylinder 1 of the disk at its cylinders 1 and 2, and cylinder 2 at its cylinders 4 and 5.
        let [other, track] = [3, 5].map(|index| disk(index, 1).tracks[index].take());
        let mut image = Disk { is_96_tpi: true, ..Disk::unformatted(80) };
        for (index, track) in [(3, &other), (5, &other), (9, &track), (11, &track)] {
            image.tracks[index].clone_from(track);
        }
        for is_2dd in [false, true] {
            if is_2dd {
                let mut sectors = track.as_ref().unwrap().sectors();
                sectors[0].id.c = 3;
                image.tracks[7] = Some(Track::new(Density::Mfm, &sectors));
            }
            let path = file(&directory, &format!("{is_2dd}.d88"), &d88::write(&image));
            let conversion = &convert(&path, CIRCUIT).unwrap()[0];
            let warning = "a is a 2DD disk. The drives only reach every second cylinder of it.";
            assert_eq!(&[warning][..usize::from(is_2dd)], conversion.warnings("a", false));
            let item = library.import(conversion).unwrap();
            let read = library.read_disk(&item).unwrap();
            assert_eq!(is_2dd, read.is_96_tpi);
            assert_eq!(track, read.tracks[if is_2dd { 9 } else { 5 }]);
            assert_eq!(if is_2dd { 5 } else { 2 }, read.tracks.iter().flatten().count());
        }
    }

    /// Labels that only differ in upper and lower case letters are the same one. A disk that is imported again is found
    /// with its own label, also if it is one of several with this label. It is no longer the same once it is written.
    #[test]
    fn known_items() {
        let directory = tempdir().unwrap();
        let mut library = library(&directory);
        let conversion = |kind, label: &str, r| {
            let images = vec![disk_image(&disk(0, r))];
            Conversion {
                item: item(kind, label),
                images,
                is_write_protected: false,
                differences: Differences::default(),
            }
        };
        let [new, other, changed] = [1, 2, 3].map(|r| conversion(Kind::Disk, "game", r));
        assert_eq!(None, library.find(&new));
        let first = library.import(&conversion(Kind::Disk, "Game", 1)).unwrap();
        let second = library.import(&other).unwrap();
        assert_eq!(["Game", "game (2)"], *library.labels(Kind::Disk));
        assert_eq!(Some((first.clone(), true)), library.find(&new));
        assert_eq!(Some((second, true)), library.find(&other));
        assert_eq!(Some((first.clone(), false)), library.find(&changed));
        library.disk_writer(&first, &disk(0, 3))().unwrap();
        assert_eq!(Some((first.clone(), false)), library.find(&new));
        assert_eq!(None, library.find(&conversion(Kind::Tape, "game", 1)));

        // Lower case letters are the same for both of these, but Windows has two files.
        let greek = library.add_disk("\u{3C9}", &disk(0, 3)).unwrap();
        std::fs::copy(library.path(&first), directory.path().join("library/Disks/\u{2126}.scp.gz"))
            .unwrap();
        assert!(library
            .rename(&greek, "\u{2126}")
            .unwrap_err()
            .ends_with(" is already in the library."));
        assert_eq!(Some(greek), library.item(Kind::Disk, "\u{3C9}"));
        // Windows leaves out the dots and spaces at the end of a name.
        assert_eq!("take", file_label(Path::new("take. .wav")));
    }

    /// Tapes are imported from all formats, and are protected from writes if the file is. A recording has a signal for
    /// each load level until something is recorded over it.
    #[test]
    fn tapes() {
        let directory = tempdir().unwrap();
        let mut library = library(&directory);
        let tape = Tape::from_cmt(b"tape").unwrap();
        let images = [
            ("t88", tape.to_t88(CIRCUIT)),
            ("csw", tape.to_csw()),
            ("cmt", b"tape".to_vec()),
            ("wav", recording(&[&tape])),
        ];
        for (extension, image) in images {
            let expected = Tape::from_file(&image, CIRCUIT).unwrap().fit_cassette().to_csw();
            let path = file(&directory, &format!("{extension}.{extension}"), &image);
            files::set_read_only(&path, extension == "csw").unwrap();
            let items = import(&mut library, &path).unwrap();
            assert_eq!([item(Kind::Tape, extension)], *items);
            let read = library.read_tape(&items[0], NORMAL_LOAD_LEVEL).unwrap();
            assert_eq!(expected, read.to_csw());
            assert_eq!(extension == "wav", library.is_recording(&items[0]));
            assert_eq!(extension == "csw", library.is_write_protected(&items[0]));
            let conversion = &convert(&path, CIRCUIT).unwrap()[0];
            assert_eq!(Some((items[0].clone(), true)), library.find(conversion));
        }

        let wav = recording(&[&tape]);
        let [single, item] = ["csw", "wav"].map(|label| item(Kind::Tape, label));
        for level in [1, NORMAL_LOAD_LEVEL, MAX_LOAD_LEVEL] {
            let expected = Tape::from_wav(&wav, CIRCUIT, level, None).unwrap().fit_cassette();
            assert_eq!(expected.to_csw(), library.read_tape(&item, level).unwrap().to_csw());
        }
        let copy = library.duplicate(&item).unwrap();
        assert_eq!("wav (2)", copy.label);
        assert!(library.is_recording(&copy));
        assert!(library.tape_writer(&single, tape.clone())().is_err());
        library.tape_writer(&item, tape.clone())().unwrap();
        assert!(!library.is_recording(&item) && !library.recording("wav").exists());
        assert_eq!(Ok(tape.fit_cassette()), library.read_tape(&item, 1));
        assert!(library.is_recording(&copy));
        library.delete(&copy).unwrap();
        assert_eq!(["cmt", "csw", "t88", "wav"], *library.labels(Kind::Tape));
    }

    /// The channels of a recording are mixed, unless a single one is better at every load level.
    #[test]
    fn channels() {
        let directory = tempdir().unwrap();
        let mut library = library(&directory);
        let tape = Tape::from_cmt(&b"tape".repeat(100)).unwrap();
        // Noise, which lasts for longer than the tape.
        let intervals = (0..40_000u64).map(|index| (index * index % 7 + 1) * 500);
        let noise = Tape::from_intervals(intervals.collect());
        // The opposite signal, which begins with a high level.
        let opposite = Tape::from_intervals([&[0], tape.intervals()].concat());
        for (name, channels, expected) in [
            ("same", [&tape, &tape], None),
            ("first", [&tape, &noise], Some(0)),
            ("second", [&noise, &tape], Some(1)),
            ("opposite", [&tape, &opposite], Some(0)),
        ] {
            let wav = recording(&channels);
            let path = file(&directory, &format!("{name}.wav"), &wav);
            let item = &import(&mut library, &path).unwrap()[0];
            let expected = Tape::from_wav(&wav, CIRCUIT, NORMAL_LOAD_LEVEL, expected).unwrap();
            let read = library.read_tape(item, NORMAL_LOAD_LEVEL).unwrap();
            assert_eq!(expected.fit_cassette().to_csw(), read.to_csw(), "{name}");
            let checks = vec![Check { bytes: 400, errors: 0 }; 10];
            assert_eq!((checks, NORMAL_LOAD_LEVEL), library.check_tape(item, CIRCUIT), "{name}");
        }
    }

    /// The sectors that a converted disk does not have as they are in the image are named.
    #[test]
    fn differences() {
        let directory = tempdir().unwrap();
        // A D88 image with 5, 8 or 7 sectors of 1024 bytes on tracks 5 and 6. A track has room for 5 of them.
        let image = |counts: [u8; 2]| {
            let mut image = d88::write(&Disk::unformatted(80));
            for (track, count) in (11..).zip(counts) {
                let offset = image.len() as u32;
                image[0x20 + track * 4..][..4].copy_from_slice(&offset.to_le_bytes());
                for r in 1..=count {
                    image.extend([0, 0, r, 3, count, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 4]);
                    image.extend([r; 1024]);
                }
            }
            let size = image.len() as u32;
            image[0x1C..0x20].copy_from_slice(&size.to_le_bytes());
            image
        };
        let warnings = |name: &str, counts, is_short| {
            let conversion = &convert(&file(&directory, name, &image(counts)), CIRCUIT).unwrap()[0];
            conversion.warnings(&conversion.item.label, is_short)
        };
        assert!(warnings("same.d88", [5, 5], false).is_empty());
        let expected = "These sectors of other are not read as in the original image: \
                        track 5 side 1 (6, 7, 8), track 6 side 0 (6, 7).";
        assert_eq!([expected], *warnings("other.d88", [8, 7], false));
        let expected = "Sectors of other that are not read as in the original image: 5.";
        assert_eq!([expected], *warnings("other.d88", [8, 7], true));
    }

    /// Items get a number if their label is taken. They can be renamed, copied, exported and deleted.
    #[test]
    fn items() {
        let directory = tempdir().unwrap();
        let mut library = library(&directory);
        let first = library.add_disk("Disk", &disk(0, 1)).unwrap();
        let second = library.add_disk("Disk", &disk(0, 2)).unwrap();
        assert_eq!("Disk (2)", second.label);
        for label in ["", " ", "..", "a/b", "a\\b", "C:a", "a?", "a\nb"] {
            let error = library.rename(&first, label).unwrap_err();
            assert!(error.starts_with("A name cannot"), "{error}");
        }
        assert_eq!(
            Err("Disk (2) is already in the library.".into()),
            library.rename(&first, "Disk (2)")
        );
        let first = library.rename(&first, " disk v1.0 ").unwrap();
        assert_eq!(item(Kind::Disk, "disk v1.0"), first);
        let first = library.rename(&first, "Disk v1.0").unwrap();
        assert_eq!(["Disk (2)", "Disk v1.0"], *library.labels(Kind::Disk));

        let copy = library.duplicate(&first).unwrap();
        assert_eq!("Disk v1.0 (2)", copy.label);
        library.disk_writer(&first, &disk(0, 3))().unwrap();
        assert_eq!(disk(0, 1).tracks[0], library.read_disk(&copy).unwrap().tracks[0]);

        let path = directory.path().join("exported.d88");
        library.export(&first, &path, CIRCUIT, None).unwrap();
        let exported = d88::read(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(disk(0, 3).tracks[0], exported.tracks[0]);
        let tape = Tape::from_cmt(b"tape").unwrap();
        let item = library.add_tape("Tape", &tape).unwrap();
        let path = directory.path().join("exported.t88");
        library.export(&item, &path, CIRCUIT, None).unwrap();
        assert_eq!(tape.fit_cassette().to_t88(CIRCUIT), std::fs::read(&path).unwrap());

        library.delete(&second).unwrap();
        assert!(library.item(Kind::Disk, "Disk (2)").is_none() && library.delete(&second).is_err());
        assert_eq!(["Disk v1.0", "Disk v1.0 (2)"], *library.labels(Kind::Disk));
    }

    /// The disks and the tapes in a folder are found in the order of their names, along with those in the folders in
    /// it.
    #[test]
    fn files() {
        let directory = tempdir().unwrap();
        let path = |name: &str| directory.path().join(name);
        std::fs::create_dir_all(path("b/c")).unwrap();
        let names = ["d.d88", "C.WAV", "b/c/b.imd", "b/a.t88", "a.hfe"];
        for name in names.iter().chain(&["a.txt", "b/b.rom"]) {
            std::fs::write(path(name), "").unwrap();
        }
        let expected = ["a.hfe", "b/a.t88", "b/c/b.imd", "C.WAV", "d.d88"].map(path);
        assert_eq!(expected, *files_in(directory.path()));
        assert!(files_in(&path("e")).is_empty());
    }

    /// Each ROM image is in the folder of its kind, under its label. Files that are not valid are left out, with an
    /// error.
    #[test]
    fn roms() {
        use crate::roms::tests::{image, remove};
        use crate::roms::Kind::*;

        let directory = tempdir().unwrap();
        let mut library = library(&directory);
        assert_eq!((Roms::default(), vec![]), library.read_roms());
        let mut roms = Roms::default();
        for kind in [NBasic, Pc8012Prom, Characters, Pc80S31] {
            roms.insert(kind, image(kind, &[])).unwrap();
        }
        assert!(library.write_roms(&roms, &Roms::default()).is_empty());
        assert_eq!((roms.clone(), vec![]), library.read_roms());
        let path = |name: &str| directory.path().join("library/ROMs").join(name);
        assert!(path("PC-8012 and PC-8013 PROM/Pc8012Prom.rom").exists());
        assert!(path("PC-80S31 ROM/Pc80S31.rom").exists());

        // A file is deleted along with its image, even if the user has given it another name. Others are added.
        let previous = roms.clone();
        let folder = path("N-BASIC ROM");
        std::fs::rename(folder.join("NBasic.rom"), folder.join("renamed.rom")).unwrap();
        remove(&mut roms, NBasic);
        remove(&mut roms, Characters);
        for kind in [NBasic, Pc8012Prom] {
            roms.insert(kind, Image { label: "other.rom".into(), ..image(kind, &[1]) }).unwrap();
        }
        assert!(library.write_roms(&roms, &previous).is_empty());
        assert_eq!((roms.clone(), vec![]), library.read_roms());
        assert_eq!(4, roms.images.len());

        // Other files only matter if there is no valid one.
        std::fs::write(folder.join("a.rom"), [0; 3]).unwrap();
        assert_eq!((roms.clone(), vec![]), library.read_roms());
        std::fs::remove_file(folder.join("other.rom")).unwrap();
        let (read, errors) = library.read_roms();
        assert!(read.images(NBasic).is_empty() && read.images.len() == 3);
        let error = "a.rom cannot be used: it has 3 bytes, expected 24 KB.";
        assert!(errors.len() == 1 && errors[0].ends_with(error), "{errors:?}");
        // A file that the user has deleted does not come back.
        assert!(library.write_roms(&roms, &roms).is_empty());
        assert!(!folder.join("other.rom").exists());

        // An image that cannot be written does not keep the others from it, and is tried again the next time.
        std::fs::remove_dir_all(path("")).unwrap();
        std::fs::create_dir(path("")).unwrap();
        std::fs::write(&folder, []).unwrap();
        assert_eq!(1, library.write_roms(&roms, &Roms::default()).len());
        assert!(path("PC-80S31 ROM/Pc80S31.rom").exists());
        std::fs::remove_file(&folder).unwrap();
        assert!(library.write_roms(&roms, &roms).is_empty());
        assert_eq!((roms, vec![]), library.read_roms());
    }

    /// An image never takes the place of another file, even if this one has the name of a known dump.
    #[test]
    fn rom_names() {
        use crate::roms::tests::{forge, image};
        use crate::roms::Kind::NBasic;

        let directory = tempdir().unwrap();
        let mut library = library(&directory);
        let mut roms = Roms::default();
        let mut import = |name: &str, contents: Vec<u8>| {
            let path = directory.path().join(name);
            std::fs::write(&path, contents).unwrap();
            let previous = roms.clone();
            roms.insert(NBasic, Image::read(&path).unwrap()).unwrap();
            assert!(library.write_roms(&roms, &previous).is_empty());
        };
        let known = |checksum| forge(image(NBasic, &[]).contents, checksum);
        import("n80v102.rom", known(0xED01_CA3F));
        import("N-BASIC 1.02.rom", image(NBasic, &[1]).contents);
        // The user can put files there as well, while the program runs.
        let folder = directory.path().join("library/ROMs/N-BASIC ROM");
        std::fs::write(folder.join("N-BASIC 1.10.rom"), image(NBasic, &[2]).contents).unwrap();
        import("n80v110.rom", known(0x1E02_D93F));

        let (roms, errors) = library.read_roms();
        let labels = roms.images(NBasic).into_iter().map(|(_, image)| image.label.clone());
        let expected = ["N-BASIC 1.02", "N-BASIC 1.02.rom (2)", "N-BASIC 1.10", "N-BASIC 1.10.rom"];
        assert_eq!((expected.map(String::from).to_vec(), vec![]), (labels.collect(), errors));
    }

    /// The folder can be changed outside of the program. What does not belong there is left out.
    #[test]
    fn folder() {
        let directory = tempdir().unwrap();
        let mut library = library(&directory);
        assert!(library.labels(Kind::Disk).is_empty() && library.labels(Kind::Tape).is_empty());
        let disk = library.add_disk("b", &disk(0, 1)).unwrap();
        let folder = directory.path().join("library/Disks");
        std::fs::copy(folder.join("b.scp.gz"), folder.join("A.SCP.GZ")).unwrap();
        std::fs::write(folder.join("c.txt"), "c").unwrap();
        std::fs::create_dir(folder.join("d")).unwrap();
        assert_eq!(["b"], *library.labels(Kind::Disk));
        library.refresh();
        assert_eq!(["A", "b"], *library.labels(Kind::Disk));

        // A disk whose image is read-only is protected.
        assert!(!library.read_disk(&disk).unwrap().is_write_protected);
        let path = folder.join("b.scp.gz");
        let writable = std::fs::metadata(&path).unwrap().permissions();
        let mut read_only = writable.clone();
        read_only.set_readonly(true);
        std::fs::set_permissions(&path, read_only).unwrap();
        assert!(library.read_disk(&disk).unwrap().is_write_protected);
        std::fs::set_permissions(&path, writable).unwrap();
        std::fs::remove_file(path).unwrap();
        assert!(library.read_disk(&disk).unwrap_err().contains("b.scp.gz cannot be used: "));

        // The folder of a recording stays if it has another file, but it is no longer a tape.
        let tape = Tape::from_cmt(b"tape").unwrap();
        let path = file(&directory, "tape.wav", &recording(&[&tape]));
        let item = &import(&mut library, &path).unwrap()[0];
        let notes = directory.path().join("library/Tapes/tape/notes.txt");
        std::fs::write(&notes, "").unwrap();
        library.tape_writer(item, tape.clone())().unwrap();
        library.refresh();
        assert_eq!(["tape"], *library.labels(Kind::Tape));
        library.delete(item).unwrap();
        assert!(library.labels(Kind::Tape).is_empty() && notes.exists());
    }
}
