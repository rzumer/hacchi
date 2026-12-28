//! The disks in the drives of the disk unit, whose changes are saved in the library.

use crate::autosave::Autosave;
use crate::library::{Item, Library};
use hacchi::disk::{Disk, Drive};

/// Where the disk in a drive is saved.
#[derive(Default)]
pub struct Image {
    /// The disk in the library, if it is there.
    pub item: Option<Item>,
    /// The name of a disk from a saved state, which is only added to the library if the user asks for it, and the label
    /// of the disk whose place it has taken.
    state_name: String,
    pub last_label: Option<String>,
    autosave: Autosave,
}

impl Image {
    /// Returns the disk of a saved state, which takes the place of the one that was in the drive before.
    pub fn from_state(state_name: String, last: &Self) -> Self {
        Self { state_name, last_label: last.saved_label(), ..Self::default() }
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
        if self.item.is_some() {
            self.autosave.set_changed();
        }
    }

    /// Saves the changes to the disk in the drive once writing has paused, or at once if `is_urgent`. Those to a disk
    /// from a saved state are kept in the drive.
    pub fn save_changes(
        &mut self,
        library: &Library,
        drive: &mut Drive,
        is_urgent: bool,
    ) -> Result<(), String> {
        let (Some(item), Some(disk)) = (&self.item, drive.disk()) else { return Ok(()) };
        let writer = || library.disk_writer(item, disk);
        let result = self.autosave.update(drive.is_modified(), is_urgent, writer);
        drive.clear_modified();
        result
    }

    /// Saves a disk from a saved state as an item of the library.
    pub fn save_as(
        &mut self,
        item: Item,
        library: &Library,
        drive: &mut Drive,
    ) -> Result<(), String> {
        let Some(disk) = drive.disk() else { return Ok(()) };
        library.disk_writer(&item, disk)()?;
        drive.clear_modified();
        self.item = Some(item);
        Ok(())
    }

    /// Takes note that the user has saved a state with the given disk, which has the changes to one that is not in the
    /// library.
    pub fn set_saved_in_state(&self, drive: &mut Drive, disk: Option<&Disk>) {
        if self.item.is_none() && drive.disk() == disk {
            drive.clear_modified();
        }
    }

    /// Returns whether the disk in the drive has changes that are not saved.
    pub fn has_changes(&self, drive: &Drive) -> bool {
        drive.disk().is_some() && (drive.is_modified() || self.autosave.has_changes())
    }

    /// Returns the name of the disk in the drive.
    pub fn name<'a>(&'a self, drive: &Drive) -> &'a str {
        match &self.item {
            _ if drive.disk().is_none() => "No disk",
            Some(item) => &item.label,
            None => &self.state_name,
        }
    }
}
