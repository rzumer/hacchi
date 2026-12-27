//! The disks in the drives of the disk unit, whose changes are saved in the library.

use crate::autosave::Autosave;
use crate::library::{Item, Library};
use hacchi::disk::Drive;

/// Where the disk in a drive is saved.
#[derive(Default)]
pub struct Image {
    /// The disk in the library, if it is there.
    pub item: Option<Item>,
    /// The label that a disk from a saved state gets once something is written to it, which adds it to the library, and
    /// that of the disk whose place it has taken.
    new_label: String,
    pub last_label: Option<String>,
    autosave: Autosave,
}

impl Image {
    /// Returns where the disk of a saved state is saved once something is written to it. It takes the place of the disk
    /// that was in the drive before.
    pub fn new(new_label: String, last: &Self) -> Self {
        Self { new_label, last_label: last.saved_label(), ..Self::default() }
    }

    /// Returns the label of the disk to insert at the next launch, which is the last one in the library.
    pub fn saved_label(&self) -> Option<String> {
        self.item.as_ref().map(|item| item.label.clone()).or(self.last_label.clone())
    }

    /// Inserts a disk of the library in the drive.
    pub fn insert(
        &mut self,
        item: &Item,
        library: &Library,
        drive: &mut Drive,
    ) -> Result<(), String> {
        drive.insert(library.read_disk(item)?);
        *self = Self { item: Some(item.clone()), ..Self::default() };
        Ok(())
    }

    /// Protects the disk in the drive from writes, or removes the protection. This is a part of the disk, so it is
    /// saved along with its data.
    pub fn set_write_protected(&mut self, drive: &mut Drive, is_protected: bool) {
        drive.set_write_protected(is_protected);
        self.autosave.has_changes |= self.item.is_some();
    }

    /// Saves the changes to the disk in the drive once writing has paused, or at once if `is_urgent`.
    pub fn save_changes(
        &mut self,
        library: &mut Library,
        drive: &mut Drive,
        is_urgent: bool,
    ) -> Result<(), String> {
        let is_due = self.autosave.is_due(drive.is_modified(), is_urgent);
        drive.clear_modified();
        let Some(disk) = drive.disk().filter(|_| is_due) else { return Ok(()) };
        let result = match &self.item {
            Some(item) => library.write_disk(item, disk),
            None => library.add_disk(&self.new_label, disk).map(|item| self.item = Some(item)),
        };
        self.autosave.set_saved(result.is_ok());
        result
    }

    /// Returns whether the disk in the drive has changes that are not saved.
    pub fn has_changes(&self, drive: &Drive) -> bool {
        drive.disk().is_some() && (drive.is_modified() || self.autosave.has_changes)
    }

    /// Returns the name of the disk in the drive.
    pub fn name<'a>(&'a self, drive: &Drive) -> &'a str {
        match &self.item {
            _ if drive.disk().is_none() => "No disk",
            Some(item) => &item.label,
            None => &self.new_label,
        }
    }
}
