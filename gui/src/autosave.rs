//! Saving the changes to disks and tapes to their images, without the user having to ask for it.

use std::path::Path;

/// Decides when to save a disk or a tape that the machine writes to: once writing has paused, so that a series of
/// writes only makes one.
#[derive(Clone, Copy, Default)]
pub struct Autosave {
    has_changes: bool,
    /// Whether the last attempt to save has failed. Another one is only made after other changes, or if it is urgent.
    has_failed: bool,
}

impl Autosave {
    /// Takes note of whether something was written since the last call. Returns whether it is time to save, which is
    /// when nothing was, or at once if `is_urgent`.
    pub fn is_due(&mut self, is_modified: bool, is_urgent: bool) -> bool {
        self.has_changes |= is_modified;
        self.has_failed &= !is_modified;
        self.has_changes && (is_urgent || !(is_modified || self.has_failed))
    }

    /// Takes note of whether the changes could be saved.
    pub fn set_saved(&mut self, is_saved: bool) {
        (self.has_changes, self.has_failed) = (!is_saved, !is_saved);
    }

    /// Returns whether there are changes that are not saved.
    pub fn has_changes(&self) -> bool {
        self.has_changes
    }
}

/// Writes a file. The previous one stays whole if the program stops in the meantime.
pub fn write(path: &Path, contents: &[u8]) -> Result<(), String> {
    // A link stays one, and its target is written.
    let target = path.canonicalize().unwrap_or(path.into());
    let mut temporary = target.clone().into_os_string();
    temporary.push(".tmp");
    std::fs::write(&temporary, contents)
        .and_then(|()| std::fs::rename(&temporary, &target))
        .map_err(|error| {
            let _ = std::fs::remove_file(&temporary);
            format!("{} cannot be written: {error}.", path.display())
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Changes are saved once writing has paused. After a failure, they are only saved again if there are others.
    #[test]
    fn autosave() {
        let mut autosave = Autosave::default();
        assert!(!autosave.is_due(false, true));
        assert!(!autosave.is_due(true, false));
        assert!(autosave.has_changes());
        assert!(autosave.is_due(true, true));
        assert!(autosave.is_due(false, false));

        autosave.set_saved(false);
        assert!(autosave.has_changes());
        assert!(!autosave.is_due(false, false));
        assert!(autosave.is_due(false, true));
        assert!(!autosave.is_due(true, false));
        assert!(autosave.is_due(false, false));
        autosave.set_saved(true);
        assert!(!autosave.has_changes() && !autosave.is_due(false, true));
    }
}
