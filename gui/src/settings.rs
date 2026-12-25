//! The settings, which are saved in a file, and those that the user changes in the Settings window.

use crate::app::SecondaryWindow;
use crate::expansion::{ExpansionChoice, ExpansionUnit, Mk2CardChoice};
use crate::roms::Kind;
use crate::{crt, files, keyboard, serial};
use egui::Vec2;
use egui_winit::WindowSettings;
use hacchi::disk_unit::Model;
use hacchi::pc8001::{Basic, Ieee488Switches, PlotterPort, Ram, SerialRate};
use hacchi::pcg::Voices;
use hacchi::{plotter, printer};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use wgpu::Backend;
use winit::keyboard::KeyCode;

/// The state of the program that is restored at the next launch.
#[derive(Deserialize, Serialize)]
#[serde(default)]
pub struct Settings {
    /// The position and the size of the main window.
    pub placement: Option<WindowSettings>,
    /// The size that each secondary window had when it was last open.
    pub window_sizes: BTreeMap<SecondaryWindow, Vec2>,
    /// The scale of the interface, on top of that of the host.
    pub zoom: f32,
    /// The graphics API that draws the windows, or none if the program chooses it.
    pub renderer: Option<Backend>,
    /// The location of the ROM images.
    pub roms: Vec<PathBuf>,
    /// Whether the pixel aspect ratio of the picture is corrected to that of a monitor, rather than 1:2.
    pub is_aspect_corrected: bool,
    /// The monitor that is emulated, if any, rather than the output of the machine displayed as it is.
    pub monitor: Option<crt::Model>,
    /// Whether the sound of the machine is left out.
    pub is_muted: bool,
    /// The volume of the sounds of the printers in percent, which is 0 if they are left out.
    pub printer_volume: u8,
    /// The volume of the sounds of the disk drives in percent, which is 0 if they are left out.
    pub drive_volume: u8,
    /// The volume of the sound of the tapes in percent, which is 0 if it is left out.
    pub tape_volume: u8,
    /// The volume of the PCG-8100 or of the PCG-8200 in percent, which have their own amplifier and volume control.
    /// A voice is as loud as the speaker of the machine at 100%.
    pub pcg_volume: u8,
    /// Whether a printer is connected to the machine, and its configuration.
    pub has_printer: bool,
    pub printer: printer::Configuration,
    /// The port that the plotter is connected to, if any.
    pub plotter: Option<PlotterPort>,
    pub plotter_mode: plotter::Mode,
    /// The address and the mode of the IEEE-488 interface of a PC-8011.
    pub ieee488_switches: Ieee488Switches,
    /// The number of voices of the PCG-8100, if one is connected, and whether the switch on its front is on.
    pub pcg: Option<Voices>,
    pub is_pcg_switch_on: bool,
    /// Whether a cassette recorder is connected to the machine.
    pub has_cassette: bool,
    /// The BASIC that the PC-8001mkII starts with, if this is the machine rather than the PC-8001.
    pub mk2: Option<Basic>,
    /// Whether the memory wait of the PC-8001mkII is on.
    pub has_memory_wait: bool,
    /// The cards in the slots of the PC-8001mkII.
    pub mk2_cards: Mk2CardChoice,
    /// Whether the PC-8001 has 32 KB of RAM, rather than 16 KB.
    pub has_32_kb: bool,
    /// The unit on the expansion bus of the PC-8001.
    pub expansion: ExpansionChoice,
    /// Whether a disk unit is connected to the PC-8001mkII or to the expansion unit, and the location of its firmware.
    pub has_disk_unit: bool,
    pub disk_unit_rom: Option<PathBuf>,
    /// The location of the ROM in the free socket of the machine.
    pub expansion_rom: Option<PathBuf>,
    /// The location of the kanji ROM of the PC-8001mkII.
    pub kanji_rom: Option<PathBuf>,
    /// The location of the contents of the PROMs of a PC-8011.
    pub pc8011_proms: Option<PathBuf>,
    /// The location of the contents of the PROM of a PC-8012 or a PC-8013.
    pub pc8012_prom: Option<PathBuf>,
    /// The model of the disk unit, and whether it has the drives of its expansion.
    pub disk_unit_model: Model,
    pub has_disk_unit_expansion: bool,
    /// Whether a printer is connected to the printer port of the disk unit, and its configuration.
    pub has_disk_unit_printer: bool,
    pub disk_unit_printer: printer::Configuration,
    /// The disk in each drive of the disk unit, if it came from an image.
    pub disks: Vec<Option<SavedDisk>>,
    /// The rate and the connection of each serial port, in the order of [`serial::SerialPort::ALL`].
    pub serial_rates: [SerialRate; 3],
    pub serial_connections: [serial::Settings; 3],
    /// Whether the keyboard of the machine is shown under the picture.
    pub has_keycaps: bool,
    /// The keys of the host that the user has bound to another key of the machine than the default one, or to none.
    pub key_bindings: Vec<(KeyCode, Option<keyboard::Binding>)>,
}

impl Settings {
    /// Reads the settings from a file. They are the default ones if there is none, or if it cannot be read.
    pub fn load(path: &Path) -> Self {
        let contents = std::fs::read_to_string(path).unwrap_or_default();
        ron::from_str(&contents).unwrap_or_default()
    }

    /// Writes the settings in a file. Returns a message for the user if it fails.
    pub fn save(&self, path: &Path) -> Result<(), String> {
        let contents = ron::ser::to_string_pretty(self, Default::default());
        files::write(path, contents.map_err(|error| files::unusable(path, error))?.as_bytes())
    }
}

/// A disk that was in a drive when the program exited.
#[derive(Deserialize, Serialize)]
pub struct SavedDisk {
    /// The image that the disk was read from or last saved to.
    pub path: PathBuf,
    /// Whether the disk was protected from writes, which the user may have changed since it was read.
    pub is_write_protected: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            placement: None,
            window_sizes: BTreeMap::new(),
            zoom: 1.0,
            renderer: None,
            roms: Vec::new(),
            is_aspect_corrected: true,
            monitor: None,
            is_muted: false,
            printer_volume: 0,
            drive_volume: 100,
            tape_volume: 0,
            // The three voices together do not reach the highest level of the output device at this volume.
            pcg_volume: 50,
            has_printer: false,
            printer: Default::default(),
            plotter: None,
            plotter_mode: Default::default(),
            ieee488_switches: Default::default(),
            pcg: None,
            is_pcg_switch_on: false,
            has_cassette: false,
            mk2: None,
            has_memory_wait: false,
            mk2_cards: Mk2CardChoice::default(),
            has_32_kb: false,
            expansion: Default::default(),
            has_disk_unit: false,
            disk_unit_rom: None,
            expansion_rom: None,
            kanji_rom: None,
            pc8011_proms: None,
            pc8012_prom: None,
            disk_unit_model: Default::default(),
            has_disk_unit_expansion: false,
            has_disk_unit_printer: false,
            disk_unit_printer: Default::default(),
            disks: Vec::new(),
            serial_rates: Default::default(),
            serial_connections: Default::default(),
            has_keycaps: false,
            key_bindings: Vec::new(),
        }
    }
}

/// The peripherals that are connected and their configuration, and that of the ports, as in the fields of [`Settings`]
/// with the same names. They can change while the machine runs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Peripherals {
    pub has_printer: bool,
    pub printer: printer::Configuration,
    pub plotter: Option<PlotterPort>,
    pub plotter_mode: plotter::Mode,
    pub ieee488_switches: Ieee488Switches,
    pub has_cassette: bool,
    pub has_disk_unit: bool,
    pub disk_unit_model: Model,
    pub has_disk_unit_expansion: bool,
    pub has_disk_unit_printer: bool,
    pub disk_unit_printer: printer::Configuration,
    pub serial_rates: [SerialRate; 3],
}

/// The settings that the user is changing in the Settings window, which only apply once they are accepted.
#[derive(Clone, Debug, PartialEq)]
pub struct SettingsDraft {
    /// The location of each ROM image, in the order of [`Kind::ALL`].
    pub rom_paths: [String; Kind::ALL.len()],
    /// The BASIC that the PC-8001mkII starts with, if this is the machine. The RAM, the expansion unit and the PCG-8100
    /// are those of the PC-8001.
    pub mk2: Option<Basic>,
    pub has_memory_wait: bool,
    pub mk2_cards: Mk2CardChoice,
    pub ram: Ram,
    pub expansion: ExpansionChoice,
    pub pcg: Option<Voices>,
    pub peripherals: Peripherals,
}

impl SettingsDraft {
    /// Returns why a disk unit cannot be connected, if it cannot. It needs its firmware, and the PC-8001 also needs an
    /// expansion unit.
    pub fn missing_for_disk_unit(&self) -> Option<&'static str> {
        if self.mk2.is_none() && self.expansion.unit == ExpansionUnit::None {
            Some("Needs an expansion unit")
        } else if self.rom_paths[Kind::DiskUnit as usize].trim().is_empty() {
            Some("Needs the disk unit ROM")
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::machine::PrinterPort;

    /// The settings are the same once saved and read again, and the default ones without a file or with an invalid one.
    #[test]
    fn saved_settings() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.ron");
        assert_eq!(None, Settings::load(&path).renderer);
        let settings = Settings {
            window_sizes: [
                (SecondaryWindow::Settings, Vec2::new(560.0, 420.5)),
                (SecondaryWindow::Printer(PrinterPort::DiskUnit), Vec2::new(300.0, 400.0)),
            ]
            .into(),
            zoom: 1.25,
            renderer: Some(Backend::Dx12),
            roms: vec!["C:\\ROM\\漢字.rom".into()],
            key_bindings: vec![(KeyCode::KeyA, Some(((1, 2), true))), (KeyCode::KeyB, None)],
            ..Settings::default()
        };
        settings.save(&path).unwrap();
        let loaded = Settings::load(&path);
        assert_eq!(settings.window_sizes, loaded.window_sizes);
        assert_eq!((1.25, Some(Backend::Dx12)), (loaded.zoom, loaded.renderer));
        assert_eq!((settings.roms, settings.key_bindings), (loaded.roms, loaded.key_bindings));

        std::fs::write(&path, "(zoom: 2.0").unwrap();
        assert_eq!(1.0, Settings::load(&path).zoom);
    }
}
