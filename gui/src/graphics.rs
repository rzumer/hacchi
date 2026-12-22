//! The graphics API that draws the windows, which the user calls the renderer.
//!
//! The interface needs it before it reads the settings, so the choice of the user is saved in a file of its own, and
//! takes effect when the program is launched again.

use crate::files;
use eframe::egui::Ui;
use eframe::egui_wgpu::{NativeAdapterSelectorMethod, RenderState};
use eframe::wgpu::{Adapter, Backend, DeviceType, Surface};
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

/// The name that a graphics API has in the menu.
fn name(api: Backend) -> &'static str {
    match api {
        Backend::Vulkan => "Vulkan",
        Backend::Metal => "Metal",
        Backend::Dx12 => "Direct3D 12",
        Backend::Gl => "OpenGL",
        Backend::Noop | Backend::BrowserWebGpu => api.to_str(),
    }
}

/// The graphics API that the user has chosen.
#[derive(Default)]
pub struct Choice {
    /// The file that holds the choice, if the host has a directory for it.
    path: Option<PathBuf>,
    /// The API, or none if the program chooses it.
    api: Option<Backend>,
    /// The choice that the program was launched with.
    launch_api: Option<Backend>,
    /// The APIs that can draw on this host.
    available: Vec<Backend>,
    /// The API and the graphics card that draw the windows.
    current: String,
}

impl Choice {
    /// Reads the choice from a file, if it was made.
    pub fn load(path: Option<PathBuf>) -> Self {
        let saved = path.as_ref().and_then(|path| fs::read_to_string(path).ok());
        let api = Backend::ALL.into_iter().find(|api| saved.as_deref() == Some(api.to_str()));
        Self { path, api, launch_api: api, ..Self::default() }
    }

    /// Changes the choice, and saves it.
    pub fn set(&mut self, api: Option<Backend>) -> Result<(), String> {
        self.api = api;
        let Some(path) = &self.path else { return Ok(()) };
        files::write(path, api.map_or("", Backend::to_str).as_bytes())
    }

    /// Returns what selects the graphics card for the interface, unless it is left to the interface.
    pub fn adapter_selector(&self) -> Option<NativeAdapterSelectorMethod> {
        let api = self.api?;
        Some(Arc::new(move |adapters, surface| select_adapter(api, adapters, surface)))
    }

    /// Takes note of what draws the windows, and of what could.
    pub fn set_state(&mut self, state: &RenderState) {
        let apis: Vec<_> =
            state.available_adapters.iter().map(|adapter| adapter.get_info().backend).collect();
        self.available = Backend::ALL.into_iter().filter(|api| apis.contains(api)).collect();
        let info = state.adapter.get_info();
        self.current = format!("{} on {}", name(info.backend), info.name);
    }

    /// Shows the choices, and saves the one that the user makes.
    pub fn show(&mut self, ui: &mut Ui) -> Result<(), String> {
        let mut api = self.api;
        ui.radio_value(&mut api, None, "Automatic");
        for available in &self.available {
            ui.radio_value(&mut api, Some(*available), name(*available));
        }
        ui.separator();
        ui.weak(format!("In use: {}", self.current));
        if api != self.launch_api {
            ui.weak("The change takes effect at the next launch.");
        }
        if api == self.api {
            return Ok(());
        }
        self.set(api)
    }
}

/// Returns the fastest graphics card that can draw through the given API, or through another one if none can.
fn select_adapter(
    api: Backend,
    adapters: &[Adapter],
    surface: Option<&Surface>,
) -> Result<Adapter, String> {
    let is_usable =
        |adapter: &&Adapter| surface.is_none_or(|surface| adapter.is_surface_supported(surface));
    let rank = |adapter: &&Adapter| {
        let info = adapter.get_info();
        let speed = match info.device_type {
            DeviceType::DiscreteGpu => 0,
            DeviceType::IntegratedGpu => 1,
            DeviceType::VirtualGpu | DeviceType::Other => 2,
            DeviceType::Cpu => 3,
        };
        (info.backend != api, speed)
    };
    let adapter = adapters.iter().filter(is_usable).min_by_key(rank);
    adapter.cloned().ok_or_else(|| "No graphics card can draw the window.".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The choice is still there when the program is launched again, until it is left to the program.
    #[test]
    fn saved_choice() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("renderer");
        let load = || Choice::load(Some(path.clone()));
        assert_eq!(None, load().api);
        load().set(Some(Backend::Dx12)).unwrap();
        assert_eq!(Some(Backend::Dx12), load().api);
        load().set(None).unwrap();
        assert_eq!(None, load().api);
    }

    /// An API that no graphics card supports does not keep the program from starting.
    #[test]
    fn unavailable_api() {
        let mut descriptor = eframe::wgpu::InstanceDescriptor::new_without_display_handle();
        descriptor.backends = eframe::wgpu::Backends::NOOP;
        descriptor.backend_options.noop.enable = true;
        let instance = eframe::wgpu::Instance::new(descriptor);
        let adapters =
            pollster::block_on(instance.enumerate_adapters(eframe::wgpu::Backends::all()));
        let adapter = select_adapter(Backend::Vulkan, &adapters, None).unwrap();
        assert_eq!(Backend::Noop, adapter.get_info().backend);
        assert!(select_adapter(Backend::Vulkan, &[], None).is_err());
    }
}
