//! The settings, which are saved in a file, and those that the user changes in the Settings window.

use crate::app::SecondaryWindow;
use crate::expansion::{ExpansionChoice, ExpansionUnit, Mk2Choice, Mk2Slot};
use crate::roms::{self, Image, Kind, Owner, Roms};
use crate::{crt, files, keyboard, midi, serial};
use egui::Vec2;
use egui_winit::WindowSettings;
use gilrs::Button;
use hacchi::pc8001::{Ieee488Switches, Mk2Card, Mk2SrConfiguration, PlotterPort, Ram, SerialRate};
use hacchi::pcg::Voices;
use hacchi::sound_board::Model as SoundBoard;
use hacchi::{disk_unit, pc8001, plotter, printer};
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;
use wgpu::Backend;
use winit::keyboard::KeyCode;

/// The models of the machine.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
pub enum Model {
    #[default]
    Pc8001,
    Pc8001Mk2,
    Pc8001Mk2Sr,
}

impl Model {
    pub const ALL: [Self; 3] = [Self::Pc8001, Self::Pc8001Mk2, Self::Pc8001Mk2Sr];
}

impl From<pc8001::Model> for Model {
    fn from(configuration: pc8001::Model) -> Self {
        match configuration {
            pc8001::Model::Pc8001(_) => Self::Pc8001,
            pc8001::Model::Pc8001Mk2(_) => Self::Pc8001Mk2,
            pc8001::Model::Pc8001Mk2Sr(_) => Self::Pc8001Mk2Sr,
        }
    }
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

/// The output of a PC-8801-10 to play. The LINE OUT order is inferred from board 5100045GB.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub enum BoardOutput {
    #[default]
    Speaker,
    Stereo,
}

/// The device connected to PORT. The mkII and mkIISR have different connectors.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub enum PortDevice {
    #[default]
    None,
    Joystick,
    ExternalKeyboard,
    MicomJoystick,
    LaserDisc,
}

impl PortDevice {
    pub fn choices(model: Model) -> &'static [(Self, &'static str)] {
        match model {
            Model::Pc8001 => &[],
            Model::Pc8001Mk2 => &[
                (Self::None, "None"),
                (Self::MicomJoystick, "Micom joystick"),
                #[cfg(feature = "laserdisc")]
                (Self::LaserDisc, "Pioneer LD-7000"),
            ],
            Model::Pc8001Mk2Sr => &[
                (Self::None, "None"),
                (Self::Joystick, "Joystick interface"),
                (Self::ExternalKeyboard, "PC-8801 keyboard"),
            ],
        }
    }

    pub fn for_model(self, model: Model) -> Self {
        if Self::choices(model).iter().any(|&(device, _)| device == self) {
            self
        } else {
            Self::None
        }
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
    /// The volume of the sound boards in percent, which have their own amplifier and volume control. The loudest voice
    /// is about as loud as the speaker of a PC-8001mkII at 100%.
    pub sound_board_volume: u8,
    pub pc8801_10_output: BoardOutput,
    pub peripherals: Peripherals,
    /// The MIDI devices that a PC-8801-10 is connected to.
    pub midi: midi::Settings,
    /// The number of voices of the PCG-8100, if one is connected, and whether the switch on its front is on.
    pub pcg: Option<Voices>,
    pub is_pcg_switch_on: bool,
    /// The model of the machine. The other ones keep their options until they are chosen again.
    pub model: Model,
    /// The ROM image that each model and each disk unit has.
    pub roms: roms::Choices,
    /// The options of the PC-8001mkII and those of the PC-8001mkIISR.
    pub pc8001mk2: Mk2Choice,
    pub pc8001mk2sr: Mk2SrConfiguration,
    /// The RAM of the PC-8001.
    pub ram: Ram,
    /// The unit on the expansion bus of the PC-8001.
    pub expansion: ExpansionChoice,
    /// The label of the disk in each drive of the disk unit, and that of the tape, if they are in the library.
    pub disks: Vec<Option<String>>,
    pub tape: Option<String>,
    /// The connection of each serial port, in the order of [`serial::SerialPort::ALL`].
    pub serial_connections: [serial::Settings; 3],
    /// Whether the keyboard of the machine is shown under the picture.
    pub has_keycaps: bool,
    /// The keys of the host that the user has bound to another key of the machine than the default one, or to none.
    pub key_bindings: Vec<(KeyCode, Option<keyboard::Binding>)>,
    pub external_key_bindings: Vec<(KeyCode, Option<keyboard::Binding>)>,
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

impl Default for Settings {
    fn default() -> Self {
        Self {
            placement: None,
            window_sizes: BTreeMap::new(),
            zoom: 1.0,
            renderer: None,
            is_aspect_corrected: true,
            monitor: None,
            is_muted: false,
            printer_volume: 0,
            drive_volume: 100,
            tape_volume: 0,
            // The three voices together do not reach the highest level of the output device at this volume.
            pcg_volume: 50,
            sound_board_volume: 50,
            pc8801_10_output: BoardOutput::Speaker,
            peripherals: Peripherals::default(),
            midi: Default::default(),
            pcg: None,
            is_pcg_switch_on: false,
            model: Model::default(),
            roms: Default::default(),
            pc8001mk2: Mk2Choice::default(),
            pc8001mk2sr: Mk2SrConfiguration::default(),
            ram: Ram::default(),
            expansion: Default::default(),
            disks: Vec::new(),
            tape: None,
            serial_connections: Default::default(),
            has_keycaps: false,
            key_bindings: Vec::new(),
            external_key_bindings: Vec::new(),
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
    pub port: PortDevice,
    /// The JOY-801MK connects inline with the built-in keyboard, leaving PORT free.
    pub has_joy801mk: bool,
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

/// Returns whether a model has a port for a disk unit, which each expansion unit of the PC-8001 has.
pub fn has_disk_port(model: Model, expansion: ExpansionUnit) -> bool {
    model != Model::Pc8001 || expansion != ExpansionUnit::None
}

impl Peripherals {
    /// Returns the disk unit, if it is connected to the given model with the given expansion unit.
    pub fn disk_unit(&self, model: Model, expansion: ExpansionUnit) -> Option<disk_unit::Model> {
        let is_connected = self.has_disk_unit && has_disk_port(model, expansion);
        is_connected.then_some(self.disk_unit_model)
    }
}

/// The settings that the user is changing in the Settings window, which only apply once they are accepted.
#[derive(Clone, Debug, PartialEq)]
pub struct SettingsDraft {
    pub roms: Roms,
    /// The model of the machine. The RAM, the expansion unit and the PCG-8100 are those of the PC-8001.
    pub model: Model,
    pub pc8001mk2: Mk2Choice,
    pub pc8001mk2sr: Mk2SrConfiguration,
    pub ram: Ram,
    pub expansion: ExpansionChoice,
    pub pcg: Option<Voices>,
    pub peripherals: Peripherals,
    pub pc8801_10_output: BoardOutput,
    pub midi: midi::Settings,
}

impl SettingsDraft {
    /// Returns the disk unit, if it is connected.
    pub fn disk_unit(&self) -> Option<disk_unit::Model> {
        self.peripherals.disk_unit(self.model, self.expansion.unit)
    }

    /// Returns whether a slot has a PC-8801-10, whose MIDI interface can be connected to devices.
    pub fn has_pc8801_10(&self) -> bool {
        match self.model {
            Model::Pc8001 => false,
            Model::Pc8001Mk2 => self.pc8001mk2.slots.contains(&Mk2Slot::Pc8801_10),
            Model::Pc8001Mk2Sr => {
                self.pc8001mk2sr.card == Some(Mk2Card::SoundBoard(SoundBoard::Pc8801_10))
            }
        }
    }

    /// Returns the ROMs that the machine can have, along with those of its expansion unit and of its disk unit.
    pub fn rom_sockets(&self) -> Vec<(Owner, Kind)> {
        let unit = self.expansion.unit;
        let owners = [Some(self.model.into()), self.disk_unit().map(Owner::from)];
        let owners = owners.into_iter().flatten();
        let mut sockets: Vec<_> =
            owners.flat_map(|owner: Owner| Kind::ALL.map(|kind| (owner, kind))).collect();
        sockets.retain(|(owner, kind)| {
            let is_connected = match kind {
                Kind::Pc8011Proms => unit == ExpansionUnit::Pc8011,
                Kind::Pc8012Prom => matches!(unit, ExpansionUnit::Pc8012 | ExpansionUnit::Pc8013),
                _ => true,
            };
            is_connected && kind.is_for(*owner)
        });
        sockets
    }

    /// Adds ROM images whose contents have told their kinds. Each is chosen for the models whose BASICs are among them,
    /// or for the chosen model if there are none, and for all others that have no such image yet. The firmware of a
    /// disk unit is chosen for the chosen unit, if it is made for it, and for those that have none.
    ///
    /// The last BASIC whose model then has all the images that it needs selects this model. If there is none, the
    /// chosen model stays if it is complete, and the user is told what the other one needs. The firmware of a disk unit
    /// selects a unit that it is made for if the chosen one has none and is not connected.
    pub fn import_roms(&mut self, images: &[(Kind, Image)]) -> Option<String> {
        let basics: Vec<_> = images.iter().filter_map(|(kind, _)| kind.basic_model()).collect();
        let targets = if basics.is_empty() { vec![self.model] } else { basics.clone() };
        let mut images = images.to_vec();
        // N-BASIC comes after the characters, which can change along with it.
        images.sort_by_key(|(kind, _)| Reverse(*kind));
        for (kind, image) in &images {
            let is_user = |owner: &Owner| match owner {
                Owner::Machine(model) => {
                    targets.contains(model)
                        || kind.is_optional() && self.roms.image(*model, *kind).is_none()
                }
                Owner::DiskUnit(unit) => {
                    *unit == self.peripherals.disk_unit_model && owner.suits(&image.contents)
                }
            };
            let owners = Owner::all().filter(|owner| kind.is_for(*owner) && is_user(owner));
            let owners: Vec<_> = owners.collect();
            self.roms.import(*kind, image.clone(), &owners).expect("it is of this kind");
        }
        let unit = self.peripherals.disk_unit_model;
        if self.disk_unit().is_none() && self.roms.image(unit, Kind::firmware(unit)).is_none() {
            let is_suitable = |unit: &disk_unit::Model| {
                images.iter().any(|(kind, image)| {
                    *kind == Kind::firmware(*unit) && Owner::from(*unit).suits(&image.contents)
                })
            };
            let suitable = disk_unit::Model::ALL.into_iter().find(is_suitable);
            self.peripherals.disk_unit_model = suitable.unwrap_or(unit);
        }

        let last = *basics.last()?;
        let is_complete = |model: &Model| self.roms.missing(*model, None).is_empty();
        if let Some(model) = basics.into_iter().rev().find(is_complete) {
            self.model = model;
        } else if !is_complete(&self.model) {
            self.model = last;
        }
        let missing = self.roms.missing(last, None).into_iter();
        let missing: Vec<_> = missing.map(|(_, kind)| format!("the {kind}")).collect();
        (last != self.model).then(|| format!("The {last} also needs {}.", missing.join(" and ")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::machine::PrinterPort;
    use hacchi::pc8001::{Mk2Card, Mk2SrBasic, RamCard, RamCardJumpers};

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
            disks: vec![None, Some("漢字 \"1\"".into())],
            model: Model::Pc8001Mk2Sr,
            roms: [
                ((Model::Pc8001.into(), Kind::NBasic), 0xED01_CA3F),
                ((disk_unit::Model::Pc8031_1W.into(), Kind::Pc8031), 0x203F_D0C8),
            ]
            .into(),
            pc8001mk2sr: Mk2SrConfiguration {
                basic: Mk2SrBasic::N,
                card: Some(Mk2Card::Ram(RamCard::Pc8012_02(RamCardJumpers::bank(1)))),
                ..Default::default()
            },
            key_bindings: vec![(KeyCode::KeyA, Some(((1, 2), true))), (KeyCode::KeyB, None)],
            button_bindings: vec![(Button::DPadUp, Some((8, 1))), (Button::South, None)],
            is_eight_way: true,
            peripherals: Peripherals { port: PortDevice::ExternalKeyboard, ..Default::default() },
            pc8801_10_output: BoardOutput::Stereo,
            ..Settings::default()
        };
        settings.save(&path).unwrap();
        let loaded = Settings::load(&path);
        assert_eq!(settings.window_sizes, loaded.window_sizes);
        assert_eq!((1.25, Some(Backend::Dx12)), (loaded.zoom, loaded.renderer));
        assert_eq!(settings.disks, loaded.disks);
        assert_eq!((settings.model, settings.pc8001mk2sr), (loaded.model, loaded.pc8001mk2sr));
        assert_eq!(settings.key_bindings, loaded.key_bindings);
        assert_eq!(settings.roms, loaded.roms);
        assert_eq!(settings.button_bindings, loaded.button_bindings);
        assert!(loaded.is_eight_way);
        assert_eq!(loaded.peripherals.port, PortDevice::ExternalKeyboard);
        assert_eq!(BoardOutput::Stereo, loaded.pc8801_10_output);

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
