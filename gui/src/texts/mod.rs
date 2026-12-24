//! The texts of the interface, which each language has in its own file.
//!
//! What is the same in all languages stays in the code that shows it: the names of the models, the units of
//! measurement, and what is written on the front panels.

mod english;
mod japanese;

use crate::app::SecondaryWindow;
use crate::crt;
use crate::error::Error;
use crate::expansion::ExpansionUnit;
use crate::roms::Kind;
use crate::serial::SerialPort;
pub use english::ENGLISH;
use hacchi::disk_unit::Model;
use hacchi::pc8001::{Pc8011ResetMode, SerialRate};
use hacchi::pcg::Voices;
pub use japanese::JAPANESE;
use serde::{Deserialize, Serialize};

/// A language of the interface.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
pub enum Language {
    English,
    Japanese,
}

/// The texts of the interface in a language. Those that depend on a value are functions. The numbers of drives and
/// channels are given to them from 1.
pub struct Texts {
    pub window_title: fn(SecondaryWindow) -> &'static str,
    /// The button or the item of a menu that opens a window.
    pub show_window: fn(SecondaryWindow) -> &'static str,

    // Shared by several windows.
    pub ok: &'static str,
    pub cancel: &'static str,
    pub close: &'static str,
    pub open: &'static str,
    pub save: &'static str,
    pub save_as: &'static str,
    pub none: &'static str,
    pub motor_on: &'static str,
    pub motor_off: &'static str,

    // The Machine menu.
    pub machine: &'static str,
    pub pause: &'static str,
    pub turbo: &'static str,
    pub reset: &'static str,
    pub hard_reset: &'static str,
    pub save_state: &'static str,
    pub save_state_title: &'static str,
    pub load_state: &'static str,
    pub load_state_title: &'static str,
    pub state_files: &'static str,
    pub sound: &'static str,
    pub printer_sound: &'static str,
    pub drive_sound: &'static str,
    pub tape_sound: &'static str,
    pub pcg_sound: &'static str,
    pub no_sound: &'static str,
    pub quit: &'static str,

    // The View menu.
    pub view: &'static str,
    pub picture_size: fn(u8) -> String,
    pub aspect_ratio_correction: &'static str,
    pub monitor: &'static str,
    pub direct_output: &'static str,
    pub monitor_model: fn(crt::Model) -> &'static str,
    pub renderer: &'static str,
    pub automatic_renderer: &'static str,
    /// The graphics API and the graphics card that are in use.
    pub current_renderer: fn(&str, &str) -> String,
    pub renderer_change: &'static str,
    pub full_screen: &'static str,

    // The Peripherals menu, whose name is also that of a part of the settings.
    pub peripherals: &'static str,
    pub pcg_switch: &'static str,

    // The Keyboard menu.
    pub keyboard: &'static str,
    pub kana: &'static str,
    pub show_keyboard: &'static str,

    // The main window.
    pub missing_roms: &'static str,
    /// Why the program cannot start.
    pub launch_error: fn(&str) -> String,
    pub missing_graphics_card: &'static str,
    pub error: fn(&Error) -> String,

    // The settings of the program, of the machine and of its expansion unit.
    pub language: &'static str,
    pub system_language: &'static str,
    pub rom_images: &'static str,
    pub rom: fn(Kind) -> &'static str,
    pub browse: &'static str,
    pub choose_rom: fn(Kind) -> String,
    pub serial_port: &'static str,
    pub serial_rate: fn(SerialRate) -> &'static str,
    pub expansion_unit: &'static str,
    pub expansion_unit_kind: fn(ExpansionUnit) -> &'static str,
    pub reset_memory: &'static str,
    pub reset_mode: fn(Pc8011ResetMode) -> &'static str,
    pub needs_pc8011_proms: &'static str,
    pub serial_channel: fn(usize) -> String,
    pub ieee488_address: &'static str,
    pub ieee488_mode: &'static str,
    pub master: &'static str,
    pub slave: &'static str,
    pub ram_cards: &'static str,
    /// The size of the RAM of the cards in KB.
    pub ram_size: fn(usize) -> String,

    // The settings of the peripherals.
    pub printer: &'static str,
    pub country: &'static str,
    pub options: &'static str,
    pub page_length: &'static str,
    pub page_lines: fn(u8) -> String,
    pub zero: &'static str,
    pub slashed_zero: &'static str,
    pub plain_zero: &'static str,
    pub initial_pitch: &'static str,
    pub pica: &'static str,
    pub proportional: &'static str,
    pub data_bits: &'static str,
    pub device_number: &'static str,
    pub no_device_number: &'static str,
    pub return_feed: &'static str,
    pub full_line_feed: &'static str,
    pub feed_print_command: &'static str,
    pub selection_codes: &'static str,
    pub initial_selection: &'static str,
    pub plotter: &'static str,
    pub printer_port: &'static str,
    pub pc8011_parallel_port: &'static str,
    pub printer_mode: &'static str,
    pub multimeter: &'static str,
    pub needs_pc8011: &'static str,
    pub voices: fn(Voices) -> &'static str,
    pub cassette_recorder: &'static str,
    pub disk_unit: &'static str,
    pub needs_expansion_unit: &'static str,
    pub needs_disk_unit_rom: &'static str,
    pub disk_unit_drives: fn(Model) -> &'static str,
    pub added_drives: fn(usize) -> String,
    pub on_disk_unit_port: &'static str,

    // The layout of the keyboard.
    pub choose_key: &'static str,
    pub press_key: &'static str,
    pub inverted_shift: &'static str,
    pub invert_shift: &'static str,
    /// A question about a key of the host: the key itself, the one that it is bound to, and the one to bind it to.
    pub rebind_key: fn(&str, &str, &str) -> String,
    pub yes: &'static str,
    pub no: &'static str,
    pub reset_bindings: &'static str,
    pub space_key: &'static str,
    pub up_down_key: &'static str,
    pub right_left_key: &'static str,

    // The printer and the plotter.
    pub tear_off: &'static str,
    pub save_print_title: &'static str,
    pub pdf_files: &'static str,
    pub left: &'static str,
    pub up: &'static str,
    pub down: &'static str,
    pub right: &'static str,
    pub new_sheet: &'static str,
    pub save_drawing_title: &'static str,
    pub svg_files: &'static str,

    // The multimeter.
    pub function: &'static str,
    pub range: &'static str,
    pub input: &'static str,

    // The cassette recorder.
    pub blank_tape: &'static str,
    pub new_tape: &'static str,
    pub open_tape_title: &'static str,
    pub tape_files: &'static str,
    pub save_tape_title: &'static str,
    pub t88_files: &'static str,
    pub cmt_files: &'static str,
    pub wav_files: &'static str,
    pub rewind: &'static str,
    pub play: &'static str,
    pub record: &'static str,
    pub stop: &'static str,
    pub load_level: &'static str,

    // The disk unit.
    pub drive: fn(usize) -> String,
    pub drive_lamp: fn(usize) -> String,
    pub no_disk: &'static str,
    /// The name of a disk that does not come from an image.
    pub unnamed_disk: &'static str,
    pub eject: &'static str,
    pub write_protected: &'static str,
    pub open_disk_title: &'static str,
    pub disk_files: &'static str,
    pub save_disk_title: &'static str,
    pub d88_files: &'static str,

    // The serial ports. The functions take an address.
    pub serial_port_name: fn(SerialPort) -> String,
    pub connect_to: &'static str,
    pub listen_on: &'static str,
    pub host_and_port: &'static str,
    pub port: &'static str,
    pub connect: &'static str,
    pub listen: &'static str,
    pub disconnect: &'static str,
    pub not_connected: &'static str,
    pub connecting: fn(&str) -> String,
    pub listening: fn(&str) -> String,
    pub connected: fn(&str) -> String,
}

impl Texts {
    /// Returns the texts in a language, or in that of the system if none is given. This is English if the interface is
    /// not translated.
    pub fn in_language(language: Option<Language>) -> &'static Self {
        let language = language.unwrap_or_else(|| {
            let locale = sys_locale::get_locale().unwrap_or_default();
            match locale.split('-').next() {
                Some("ja") => Language::Japanese,
                _ => Language::English,
            }
        });
        match language {
            Language::English => &ENGLISH,
            Language::Japanese => &JAPANESE,
        }
    }
}
