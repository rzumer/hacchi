//! The settings, which are saved in a file, and those that the user changes in the Settings window.

use crate::app::SecondaryWindow;
use crate::expansion::{ExpansionChoice, ExpansionUnit, Mk2Choice};
use crate::roms::Kind;
use crate::{crt, files, keyboard, serial};
use egui::Vec2;
use egui_winit::WindowSettings;
use gilrs::Button;
use hacchi::pc8001::{Ieee488Switches, Mk2SrConfiguration, PlotterPort, Ram, SerialRate};
use hacchi::pcg::Voices;
use hacchi::{disk_unit, plotter, printer};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use wgpu::Backend;
use winit::keyboard::KeyCode;

/// The models of the machine.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub enum Model {
    #[default]
    Pc8001,
    Pc8001Mk2,
    Pc8001Mk2Sr,
}

impl Model {
    pub const ALL: [Self; 3] = [Self::Pc8001, Self::Pc8001Mk2, Self::Pc8001Mk2Sr];
}

impl fmt::Display for Model {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(match self {
            Self::Pc8001 => "PC-8001",
            Self::Pc8001Mk2 => "PC-8001mkII",
            Self::Pc8001Mk2Sr => "PC-8001mkIISR",
        })
    }
}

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
    pub rom_images: BTreeMap<Kind, PathBuf>,
    /// Whether the pixel aspect ratio of the picture is corrected to that of a monitor, rather than 1:2.
    pub is_aspect_corrected: bool,
    /// The monitor that is emulated, if any, rather than the output of the machine displayed as it is.
    pub monitor: Option<crt::Model>,
    /// Whether all sounds are left out, including those of the peripherals.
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
    pub peripherals: Peripherals,
    /// The number of voices of the PCG-8100, if one is connected, and whether the switch on its front is on.
    pub pcg: Option<Voices>,
    pub is_pcg_switch_on: bool,
    /// The model of the machine. The other ones keep their options until they are chosen again.
    pub model: Model,
    /// The options of the PC-8001mkII and those of the PC-8001mkIISR.
    pub pc8001mk2: Mk2Choice,
    pub pc8001mk2sr: Mk2SrConfiguration,
    /// The RAM of the PC-8001.
    pub ram: Ram,
    /// The unit on the expansion bus of the PC-8001.
    pub expansion: ExpansionChoice,
    /// The disk in each drive of the disk unit, if it came from an image.
    pub disks: Vec<Option<SavedDisk>>,
    /// The connection of each serial port, in the order of [`serial::SerialPort::ALL`].
    pub serial_connections: [serial::Settings; 3],
    /// Whether the keyboard of the machine is shown under the picture.
    pub has_keycaps: bool,
    /// The keys of the host that the user has bound to another key of the machine than the default one, or to none.
    pub key_bindings: Vec<(KeyCode, Option<keyboard::Binding>)>,
    /// The buttons of the controllers that the user has bound to another key than the default one, or to none.
    pub button_bindings: Vec<(Button, Option<keyboard::Position>)>,
    /// Whether a diagonal of the controllers presses 1, 3, 7 or 9 of the numeric keypad, rather than two keys.
    pub is_eight_way: bool,
}

impl Settings {
    /// Reads the settings from a file. They are the default ones if there is none, or if it cannot be read.
    pub fn load(path: &Path) -> Self {
        let contents = std::fs::read_to_string(path).unwrap_or_default();
        ron::from_str(&contents).unwrap_or_default()
    }

    /// Writes the settings in a file, unless it already holds them. Returns a message for the user if it fails.
    pub fn save(&self, path: &Path) -> Result<(), String> {
        let contents = ron::ser::to_string_pretty(self, Default::default());
        let contents = contents.map_err(|error| files::unusable(path, error))?;
        if std::fs::read_to_string(path).is_ok_and(|saved| saved == contents) {
            return Ok(());
        }
        files::write(path, contents.as_bytes())
    }
}

/// A disk that was in a drive when the program exited.
#[derive(Clone, Deserialize, Serialize)]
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
            rom_images: BTreeMap::new(),
            is_aspect_corrected: true,
            monitor: None,
            is_muted: false,
            printer_volume: 0,
            drive_volume: 100,
            tape_volume: 0,
            // The three voices together do not reach the highest level of the output device at this volume.
            pcg_volume: 50,
            peripherals: Peripherals::default(),
            pcg: None,
            is_pcg_switch_on: false,
            model: Model::default(),
            pc8001mk2: Mk2Choice::default(),
            pc8001mk2sr: Mk2SrConfiguration::default(),
            ram: Ram::default(),
            expansion: Default::default(),
            disks: Vec::new(),
            serial_connections: Default::default(),
            has_keycaps: false,
            key_bindings: Vec::new(),
            button_bindings: Vec::new(),
            is_eight_way: false,
        }
    }
}

/// The peripherals that are connected and their configuration, and that of the ports. They can change while the machine
/// runs, except for the disk unit, for which it starts again.
#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct Peripherals {
    /// Whether a printer is connected to the machine, and its configuration.
    pub has_printer: bool,
    pub printer: printer::Configuration,
    /// The port that the plotter is connected to, if any.
    pub plotter: Option<PlotterPort>,
    pub plotter_mode: plotter::Mode,
    /// The address and the mode of the IEEE-488 interface of a PC-8011.
    pub ieee488_switches: Ieee488Switches,
    /// Whether a cassette recorder is connected to the machine.
    pub has_cassette: bool,
    /// Whether a disk unit is connected to the machine or to its expansion unit.
    pub has_disk_unit: bool,
    /// The model of the disk unit, and whether it has the drives of its expansion.
    pub disk_unit_model: disk_unit::Model,
    pub has_disk_unit_expansion: bool,
    /// Whether a printer is connected to the printer port of the disk unit, and its configuration.
    pub has_disk_unit_printer: bool,
    pub disk_unit_printer: printer::Configuration,
    /// The rate of each serial port, in the order of [`serial::SerialPort::ALL`].
    pub serial_rates: [SerialRate; 3],
}

/// The settings that the user is changing in the Settings window, which only apply once they are accepted.
#[derive(Clone, Debug, PartialEq)]
pub struct SettingsDraft {
    /// The location of each ROM image, in the order of [`Kind::ALL`].
    pub rom_paths: [String; Kind::ALL.len()],
    /// The model of the machine. The RAM, the expansion unit and the PCG-8100 are those of the PC-8001.
    pub model: Model,
    pub pc8001mk2: Mk2Choice,
    pub pc8001mk2sr: Mk2SrConfiguration,
    pub ram: Ram,
    pub expansion: ExpansionChoice,
    pub pcg: Option<Voices>,
    pub peripherals: Peripherals,
}

impl SettingsDraft {
    /// Returns why a disk unit cannot be connected, if it cannot. It needs its firmware, and the PC-8001 also needs an
    /// expansion unit.
    pub fn missing_for_disk_unit(&self) -> Option<&'static str> {
        if self.model == Model::Pc8001 && self.expansion.unit == ExpansionUnit::None {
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
    use hacchi::pc8001::{Mk2SrBasic, RamCard, RamCardJumpers};

    /// The settings are the same once saved and read again, and the default ones without a file or with an invalid one.
    /// They are only written if they have changed.
    #[test]
    fn saved_settings() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.ron");
        assert_eq!(None, Settings::load(&path).renderer);
        let mut settings = Settings {
            window_sizes: [
                (SecondaryWindow::Settings, Vec2::new(560.0, 420.5)),
                (SecondaryWindow::Printer(PrinterPort::DiskUnit), Vec2::new(300.0, 400.0)),
            ]
            .into(),
            zoom: 1.25,
            renderer: Some(Backend::Dx12),
            rom_images: [(Kind::KanjiRom, "C:\\ROM\\漢字.rom".into())].into(),
            model: Model::Pc8001Mk2Sr,
            pc8001mk2sr: Mk2SrConfiguration {
                basic: Mk2SrBasic::N,
                ram_card: Some(RamCard::Pc8012_02(RamCardJumpers::bank(1))),
                ..Default::default()
            },
            key_bindings: vec![(KeyCode::KeyA, Some(((1, 2), true))), (KeyCode::KeyB, None)],
            button_bindings: vec![(Button::DPadUp, Some((8, 1))), (Button::South, None)],
            is_eight_way: true,
            ..Settings::default()
        };
        settings.save(&path).unwrap();
        let loaded = Settings::load(&path);
        assert_eq!(settings.window_sizes, loaded.window_sizes);
        assert_eq!((1.25, Some(Backend::Dx12)), (loaded.zoom, loaded.renderer));
        assert_eq!(settings.rom_images, loaded.rom_images);
        assert_eq!((settings.model, settings.pc8001mk2sr), (loaded.model, loaded.pc8001mk2sr));
        assert_eq!(settings.key_bindings, loaded.key_bindings);
        assert_eq!(settings.button_bindings, loaded.button_bindings);
        assert!(loaded.is_eight_way);

        // Only an attempt to write a read-only file fails.
        let writable = std::fs::metadata(&path).unwrap().permissions();
        let mut read_only = writable.clone();
        read_only.set_readonly(true);
        std::fs::set_permissions(&path, read_only).unwrap();
        assert_eq!(Ok(()), settings.save(&path));
        settings.zoom = 1.5;
        assert!(settings.save(&path).is_err());
        std::fs::set_permissions(&path, writable).unwrap();

        std::fs::write(&path, "(zoom: 2.0").unwrap();
        assert_eq!(1.0, Settings::load(&path).zoom);
    }
}
