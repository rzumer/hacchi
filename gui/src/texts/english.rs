//! The texts of the interface in English.

use super::Texts;
use crate::app::SecondaryWindow;
use crate::crt;
use crate::error::{Error, FileError};
use crate::expansion::ExpansionUnit;
use crate::machine::PrinterPort;
use crate::roms::Kind;
use crate::serial::SerialPort;
use hacchi::disk_unit::Model;
use hacchi::pc8001::{Pc8011ResetMode, SerialRate};
use hacchi::pcg::Voices;

pub static ENGLISH: Texts = Texts {
    window_title: |window| match window {
        SecondaryWindow::Settings => "Settings",
        SecondaryWindow::KeyboardLayout => "Keyboard layout",
        SecondaryWindow::Printer(PrinterPort::Machine) => "Printer",
        SecondaryWindow::Printer(PrinterPort::DiskUnit) => "Disk unit printer",
        SecondaryWindow::Plotter => "Plotter",
        SecondaryWindow::Multimeter => "Multimeter",
        SecondaryWindow::CassetteRecorder => "Cassette recorder",
        SecondaryWindow::DiskUnit => "Disk unit",
        SecondaryWindow::SerialPorts => "Serial ports",
    },
    show_window: |window| match window {
        SecondaryWindow::Settings => "Settings…",
        SecondaryWindow::KeyboardLayout => "Layout…",
        SecondaryWindow::Printer(PrinterPort::Machine) => "Show the printer…",
        SecondaryWindow::Printer(PrinterPort::DiskUnit) => "Show the disk unit printer…",
        SecondaryWindow::Plotter => "Show the plotter…",
        SecondaryWindow::Multimeter => "Show the multimeter…",
        SecondaryWindow::CassetteRecorder => "Show the cassette recorder…",
        SecondaryWindow::DiskUnit => "Show the disk unit…",
        SecondaryWindow::SerialPorts => "Show the serial ports…",
    },

    ok: "OK",
    cancel: "Cancel",
    close: "Close",
    open: "Open…",
    save: "Save…",
    save_as: "Save as…",
    none: "None",
    motor_on: "Motor on",
    motor_off: "Motor off",

    machine: "Machine",
    pause: "Pause",
    turbo: "Turbo",
    reset: "Reset",
    hard_reset: "Hard reset",
    save_state: "Save state…",
    save_state_title: "Save the state of the machine",
    load_state: "Load state…",
    load_state_title: "Load a state of the machine",
    state_files: "State",
    sound: "Sound",
    printer_sound: "Printer sound",
    drive_sound: "Drive sound",
    tape_sound: "Tape sound",
    pcg_sound: "PCG-8100 sound",
    no_sound: "Off",
    quit: "Quit",

    view: "View",
    picture_size: |scale| format!("Size {scale}×"),
    aspect_ratio_correction: "Aspect ratio correction",
    monitor: "Monitor",
    direct_output: "Direct output",
    monitor_model: |model| match model {
        crt::Model::Pc8041 => "PC-8041 (monochrome)",
        crt::Model::Pc8042 => "PC-8042 (color)",
        crt::Model::Pc8043 => "PC-8043 (color)",
    },
    renderer: "Renderer",
    automatic_renderer: "Automatic",
    current_renderer: |api, card| format!("In use: {api} on {card}"),
    renderer_change: "The change takes effect at the next launch.",
    full_screen: "Full screen",

    peripherals: "Peripherals",
    pcg_switch: "PCG-8100 switch",

    keyboard: "Keyboard",
    kana: "KANA",
    show_keyboard: "Show the keyboard",

    missing_roms: "The ROM images of the PC-8001 are not set",
    launch_error: |error| {
        format!(
            "The window could not be created: {error}.\n\
             The driver of the graphics card may be missing."
        )
    },
    missing_graphics_card: "No graphics card can draw the window.",
    error: |error| match error {
        Error::File(path, error) => {
            format!("{} cannot be used: {}.", path.display(), file_error(error))
        }
        Error::Write(path, error) => format!("{} cannot be written: {error}.", path.display()),
        Error::Rom(path, error) => format!("{} cannot be read: {error}.", path.display()),
        Error::RomSize { path, size, kind } => {
            let (name, sizes) = match kind {
                Some(Kind::Program) => ("N-BASIC ROM", "24 KB"),
                Some(Kind::Characters) => ("character generator ROM", "2 KB"),
                Some(Kind::ExpansionRom) => ("expansion ROM", "8 KB"),
                Some(Kind::DiskUnit) => ("disk unit ROM", "2 KB"),
                Some(Kind::Pc8011Proms) => ("image of the PC-8011 PROMs", "2, 4, 6 or 8 KB"),
                Some(Kind::Pc8012Prom) => ("image of the PC-8012 or PC-8013 PROM", "2 KB"),
                None => ("ROM", "24 KB for N-BASIC, or 2 KB for the character generator"),
            };
            let size = match size {
                1.. if size % 1024 == 0 => format!("{} KB", size / 1024),
                _ => format!("{size} bytes"),
            };
            format!("Invalid {name}: {} has {size}, expected {sizes}.", path.display())
        }
        Error::StateWithoutRoms => {
            "A state can only be loaded once the ROM images are open.".to_string()
        }
        Error::SnapshotWithoutRoms => {
            "A snapshot can only be loaded once the ROM images are open.".to_string()
        }
        Error::MissingDiskUnit => {
            "A disk can only be inserted once the disk unit is connected.".to_string()
        }
        Error::MissingDrive(drive) => format!("The disk unit has no drive {}.", drive + 1),
        Error::DiskInDrive(path, drive) => {
            format!("{} is in drive {}.", path.display(), drive + 1)
        }
        Error::LostDisk { drive, path, error } => format!(
            "Disk {} could not be loaded from {}: {}.",
            drive + 1,
            path.display(),
            file_error(error)
        ),
        Error::Connect(address, error) => format!("Cannot connect to {address}: {error}."),
        Error::Listen(address, error) => format!("Cannot listen on {address}: {error}."),
        Error::Connection(address, error) => {
            format!("The connection to {address} cannot be used: {error}.")
        }
        Error::LostConnection(address, error) => {
            format!("The connection to {address} was lost: {error}.")
        }
        Error::Window(error) => format!("The window cannot be opened: {error}."),
    },

    language: "Language",
    system_language: "System",
    rom_images: "ROM images",
    rom,
    browse: "Browse…",
    choose_rom: |kind| format!("Choose the {}", rom(kind)),
    serial_port: "Serial port",
    serial_rate: |rate| match rate {
        SerialRate::Baud300 => "300 baud",
        SerialRate::Baud600 => "600 baud",
        SerialRate::Baud1200 => "1200 baud",
        SerialRate::Baud2400 => "2400 baud",
        SerialRate::Baud4800 => "4800 baud",
    },
    expansion_unit: "Expansion unit",
    expansion_unit_kind: |unit| match unit {
        ExpansionUnit::None => "",
        ExpansionUnit::Pc8033 => "FDC I/O port",
        ExpansionUnit::Pc8011 => "Expansion unit",
        ExpansionUnit::Pc8012 | ExpansionUnit::Pc8013 => "I/O unit",
    },
    reset_memory: "Memory at reset",
    reset_mode: |mode| match mode {
        Pc8011ResetMode::Mode0 => "PC-8001 ROM",
        Pc8011ResetMode::Mode1 => "PROMs at 0000-1FFF",
        Pc8011ResetMode::Mode3 => "PROMs at 6000-7FFF",
    },
    needs_pc8011_proms: "Needs the PC-8011 PROMs",
    serial_channel: |channel| format!("Serial channel {channel}"),
    ieee488_address: "IEEE-488 address",
    ieee488_mode: "IEEE-488 mode",
    master: "Master",
    slave: "Slave",
    ram_cards: "PC-8012-02 RAM cards",
    ram_size: |size| format!("{size} KB of RAM"),

    printer: "Printer",
    country: "Country",
    options: "Options",
    page_length: "Page length",
    page_lines: |lines| format!("{lines} lines"),
    zero: "Zero",
    slashed_zero: "Slashed",
    plain_zero: "Plain",
    initial_pitch: "Initial pitch",
    pica: "Pica",
    proportional: "Proportional",
    data_bits: "Data bits",
    device_number: "Selected by number",
    no_device_number: "No",
    return_feed: "Line feed after a carriage return",
    full_line_feed: "Line feed after a full line",
    feed_print_command: "Print the line before a paper feed",
    selection_codes: "Programs can select and deselect the printer",
    initial_selection: "Selected at power-on",
    plotter: "Plotter",
    printer_port: "Printer port",
    pc8011_parallel_port: "PC-8011 parallel port",
    printer_mode: "Printer mode",
    multimeter: "Multimeter",
    needs_pc8011: "Needs a PC-8011",
    voices: |voices| match voices {
        Voices::One => "1 voice",
        Voices::Three => "3 voices",
    },
    cassette_recorder: "Cassette recorder",
    disk_unit: "Disk unit",
    needs_expansion_unit: "Needs an expansion unit",
    needs_disk_unit_rom: "Needs the disk unit ROM",
    disk_unit_drives: |model| match model {
        Model::Pc8031 | Model::Pc8031_1W => "2 drives, 1 side, 35 tracks",
        Model::Pc8031_1V => "1 drive, 1 side, 35 tracks",
        Model::Pc8031_2W => "2 drives, 2 sides, 40 tracks",
    },
    added_drives: |count| match count {
        1 => "Adds a drive".to_string(),
        _ => format!("Adds {count} drives"),
    },
    on_disk_unit_port: "On the disk unit's port",

    choose_key: "Click a key to view and edit its bindings.",
    press_key: "Press a key to bind it.",
    inverted_shift: " (SHIFT inverted)",
    invert_shift: "Invert SHIFT state",
    rebind_key: |key, current, new| format!("{key} is bound to {current}. Rebind it to {new}?"),
    yes: "Yes",
    no: "No",
    reset_bindings: "Reset to defaults",
    space_key: "Space",
    up_down_key: "Up / Down",
    right_left_key: "Right / Left",

    tear_off: "Tear off",
    save_print_title: "Save what was printed",
    pdf_files: "PDF document",
    left: "Left",
    up: "Up",
    down: "Down",
    right: "Right",
    new_sheet: "New sheet",
    save_drawing_title: "Save what was drawn",
    svg_files: "SVG image",

    function: "Function",
    range: "Range",
    input: "Input",

    blank_tape: "Blank tape",
    new_tape: "New tape",
    open_tape_title: "Open a tape",
    tape_files: "Tape images and recordings",
    save_tape_title: "Save the tape",
    t88_files: "T88 image",
    cmt_files: "CMT image",
    wav_files: "WAV recording",
    rewind: "Rewind",
    play: "Play",
    record: "Record",
    stop: "Stop",
    load_level: "Load level",

    drive: |drive| format!("Drive {drive}"),
    drive_lamp: |drive| format!("Lamp of drive {drive}"),
    no_disk: "No disk",
    unnamed_disk: "Disk",
    eject: "Eject",
    write_protected: "Write-protected",
    open_disk_title: "Open a disk image",
    disk_files: "Disk images",
    save_disk_title: "Save the disk as an image",
    d88_files: "D88 image",

    serial_port_name: |port| match port {
        SerialPort::Machine => "PC-8001".to_string(),
        // The manual of the PC-8011 numbers its channels from 1.
        SerialPort::Pc8011(channel) => format!("PC-8011 channel {}", channel + 1),
    },
    connect_to: "Connect to",
    listen_on: "Listen on",
    host_and_port: "host:port",
    port: "port",
    connect: "Connect",
    listen: "Listen",
    disconnect: "Disconnect",
    not_connected: "Not connected",
    connecting: |address| format!("Connecting to {address}…"),
    listening: |address| format!("Listening on {address}"),
    connected: |address| format!("Connected to {address}"),
};

/// Words the reason why a file cannot be used, to which the library has its own words in English.
fn file_error(error: &FileError) -> String {
    match error {
        FileError::Io(error) => error.to_string(),
        FileError::Tape(error) => error.to_string(),
        FileError::D88(error) => error.to_string(),
        FileError::Imd(error) => error.to_string(),
        FileError::State(error) => error.to_string(),
        FileError::Snapshot(error) => error.to_string(),
        FileError::Sound(error) => error.to_string(),
        FileError::ShortSound => "it is too short".to_string(),
        FileError::EmptySound => "it has no sound".to_string(),
    }
}

fn rom(kind: Kind) -> &'static str {
    match kind {
        Kind::Program => "N-BASIC ROM",
        Kind::Characters => "Character generator ROM",
        Kind::ExpansionRom => "Expansion ROM",
        Kind::DiskUnit => "Disk unit ROM",
        Kind::Pc8011Proms => "PC-8011 PROMs",
        Kind::Pc8012Prom => "PC-8012/PC-8013 PROM",
    }
}
