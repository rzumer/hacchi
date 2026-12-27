//! The thread of the application, which shares the work with the main thread as follows.
//!
//! - The main thread opens the windows and the file dialogs, receives the events of the host, and draws the windows on
//!   the screen. This is the work of [`crate::window_manager`].
//! - The thread of the application runs the machine with its peripherals. It also prepares the contents of the windows,
//!   such as their menus and settings, and applies what the user does in them. This is the work of [`App`].
//!
//! Opening a window can stop the main thread for several frames of the machine, which keeps running in the other one.
//! The contents of the windows are not prepared in the main thread, because they read and change the state of the
//! machine directly, and the CPU cannot be shared between threads as it uses `Rc`.
//!
//! The main thread calls the application for the contents of the windows and for keyboard events, and waits for the
//! result. The machine runs between these calls. The events of the controllers have no result to wait for.

use crate::app::App;
use std::sync::mpsc::{self, Sender};
use std::thread;
use std::time::Instant;

/// What the application receives from the other threads.
enum Message {
    /// A function to call.
    Call(Box<dyn FnOnce(&mut App) + Send>),
    /// The time of its next update has come.
    Update,
}

/// The application in its thread, which other threads can call.
#[derive(Clone)]
pub struct AppThread(Sender<Message>);

impl AppThread {
    /// Starts the thread, with the application that the given function returns. It runs until the program ends.
    pub fn new(create: impl FnOnce() -> App + Send + 'static) -> Self {
        let (sender, messages) = mpsc::channel();
        // Another thread sleeps until the time of the next update, which Rust does with a high-resolution timer on
        // Windows. Waiting for a message until then can last for 16 ms more.
        let (update_times, times) = mpsc::channel::<Instant>();
        let updates = sender.clone();
        thread::spawn(move || {
            for time in times {
                thread::sleep(time.saturating_duration_since(Instant::now()));
                if updates.send(Message::Update).is_err() {
                    return;
                }
            }
        });

        thread::spawn(move || {
            let mut app = create();
            let mut has_next_update = false;
            loop {
                // While the machine does not run, any call can start it again.
                if !has_next_update {
                    let time = app.update();
                    has_next_update = time.is_some_and(|time| update_times.send(time).is_ok());
                }
                match messages.recv() {
                    Ok(Message::Call(function)) => function(&mut app),
                    Ok(Message::Update) => has_next_update = false,
                    Err(_) => return,
                }
            }
        });
        Self(sender)
    }

    /// Calls a function in the thread of the application, and returns its result.
    ///
    /// # Panics
    ///
    /// Panics if the application has panicked.
    pub fn call<T: Send + 'static>(
        &self,
        function: impl FnOnce(&mut App) -> T + Send + 'static,
    ) -> T {
        let (sender, result) = mpsc::channel();
        // The result never comes if the thread has ended.
        self.send(move |app| {
            let _ = sender.send(function(app));
        });
        result.recv().expect("the application should be running")
    }

    /// Calls a function in the thread of the application, without waiting for the machine, which may run for a frame
    /// first.
    pub fn send(&self, function: impl FnOnce(&mut App) + Send + 'static) {
        let _ = self.0.send(Message::Call(Box::new(function)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::Library;
    use crate::roms::N_BASIC_SIZE;
    use crate::settings::Settings;
    use hacchi::pc8001::CHARACTER_ROM_SIZE;
    use std::path::PathBuf;
    use std::time::Duration;

    /// The machine runs between the calls, unless it is paused.
    #[test]
    fn run() {
        let directory = tempfile::tempdir().unwrap();
        let files = [("n-basic.rom", N_BASIC_SIZE), ("font.rom", CHARACTER_ROM_SIZE)];
        let files = files.map(|(name, size)| {
            let path = directory.path().join(name);
            std::fs::write(&path, vec![0; size]).unwrap();
            path
        });
        let app = AppThread::new(move || {
            let library = Library::new(PathBuf::new());
            App::new(&Default::default(), None, Settings::default(), library, None, files.into())
        });
        let cycles =
            || app.call(|app| app.emulator.machine.as_ref().unwrap().pc8001.elapsed_cycles());
        let wait = || thread::sleep(Duration::from_millis(100));
        // A busy computer can take longer than that to run the machine.
        let is_running = || {
            let start = cycles();
            (0..100).any(|_| {
                wait();
                cycles() > start
            })
        };

        assert!(is_running());
        app.call(|app| app.emulator.is_paused = true);
        let start = cycles();
        wait();
        assert_eq!(start, cycles());
        app.call(|app| app.emulator.is_paused = false);
        assert!(is_running());
        // The thread does not end with the test.
        app.call(|app| app.emulator.is_paused = true);
    }
}
