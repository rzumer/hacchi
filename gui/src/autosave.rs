//! Saving the changes to disks and tapes to their images, without the user having to ask for it.

use std::thread::{self, JoinHandle};

/// Decides when to save a disk or a tape that the machine writes to. This is once writing has paused, so that a series
/// of writes is saved only once. A thread saves it, as the sound would have a gap if the machine waited for it.
#[derive(Default)]
pub struct Autosave {
    /// Whether there are changes that no thread is saving.
    is_changed: bool,
    /// Whether the last attempt to save has failed. Another one is only made after other changes, or if it is urgent.
    has_failed: bool,
    /// The thread that is saving, if any.
    thread: Option<JoinHandle<Result<(), String>>>,
}

impl Autosave {
    /// Returns whether some changes are not saved yet.
    pub fn has_changes(&self) -> bool {
        self.is_changed || self.thread.is_some()
    }

    /// Takes note of a change that the machine has not made.
    pub fn set_changed(&mut self) {
        self.is_changed = true;
    }

    /// Takes note of whether something was written since the last call. If nothing was, or at once if `is_urgent`, the
    /// function that `prepare` returns saves the changes in a thread. Only an urgent call waits for it. Returns the
    /// error of the last thread that has ended.
    pub fn update<F: FnOnce() -> Result<(), String> + Send + 'static>(
        &mut self,
        is_modified: bool,
        is_urgent: bool,
        prepare: impl FnOnce() -> F,
    ) -> Result<(), String> {
        self.is_changed |= is_modified;
        self.has_failed &= !is_modified;
        let result = self.finish(is_urgent);
        let is_due = is_urgent || !(is_modified || self.has_failed);
        if !self.is_changed || self.thread.is_some() || !is_due {
            return result;
        }
        self.thread = Some(thread::spawn(prepare()));
        self.is_changed = false;
        self.finish(is_urgent)
    }

    /// Takes note of the result of the thread if it has ended, or waits for it if `is_urgent`.
    fn finish(&mut self, is_urgent: bool) -> Result<(), String> {
        let thread = self.thread.take_if(|thread| is_urgent || thread.is_finished());
        let result = thread.map_or(Ok(()), |thread| thread.join().expect("saving does not panic"));
        if result.is_err() {
            (self.is_changed, self.has_failed) = (true, !self.is_changed);
        }
        result
    }
}

impl Drop for Autosave {
    /// Waits for the thread, so that the image can be renamed or deleted once its disk or its tape is removed.
    fn drop(&mut self) {
        let _ = self.finish(true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU8, Ordering};
    use std::sync::Arc;
    use std::time::Duration;

    /// Changes are saved once writing has paused. After a failure, they are only saved again if there are others.
    #[test]
    fn autosave() {
        let count = Arc::new(AtomicU8::new(0));
        let update = |autosave: &mut Autosave, is_modified, is_urgent, is_valid: bool| {
            autosave.update(is_modified, is_urgent, || {
                let count = count.clone();
                move || {
                    thread::sleep(Duration::from_millis(20));
                    count.fetch_add(1, Ordering::Relaxed);
                    is_valid.then_some(()).ok_or("error".to_string())
                }
            })
        };
        let count = || count.load(Ordering::Relaxed);
        let mut autosave = Autosave::default();
        assert_eq!(Ok(()), update(&mut autosave, false, true, true));
        assert_eq!(Ok(()), update(&mut autosave, true, false, true));
        assert!(autosave.has_changes() && autosave.thread.is_none() && count() == 0);
        assert_eq!(Ok(()), update(&mut autosave, true, true, true));
        assert!(!autosave.has_changes() && count() == 1);

        // Changes that come while others are saved are saved after them.
        autosave.set_changed();
        assert_eq!(Ok(()), update(&mut autosave, false, false, true));
        assert!(autosave.has_changes() && autosave.thread.is_some());
        assert_eq!(Ok(()), update(&mut autosave, true, false, true));
        assert_eq!(Ok(()), update(&mut autosave, false, true, true));
        assert!(!autosave.has_changes() && count() == 3);

        autosave.set_changed();
        assert_eq!(Err("error".into()), update(&mut autosave, false, true, false));
        assert_eq!(Ok(()), update(&mut autosave, false, false, true));
        assert!(autosave.has_changes() && autosave.thread.is_none() && count() == 4);
        // The next thread fails too, and other changes come in the meantime.
        assert_eq!(Ok(()), update(&mut autosave, true, false, true));
        assert_eq!(Ok(()), update(&mut autosave, false, false, false));
        let _ = update(&mut autosave, true, false, true);
        while count() < 6 {
            assert_eq!(Ok(()), update(&mut autosave, false, false, true));
        }
        drop(autosave);
        assert_eq!(6, count());
    }
}
