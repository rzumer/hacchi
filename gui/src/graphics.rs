//! The choice of the renderer, which is the graphics API that draws the windows.

use egui::Ui;
use egui_wgpu::{NativeAdapterSelectorMethod, RenderState};
use std::sync::Arc;
use wgpu::{Adapter, Backend, DeviceType, Surface};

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

/// The graphics API that the user has chosen, which draws the windows from the next launch.
#[derive(Default)]
pub struct Choice {
    /// The API, or none if the program chooses it.
    pub api: Option<Backend>,
    /// The choice that the graphics device was created with.
    device_api: Option<Backend>,
    /// The APIs that can draw on this host.
    available: Vec<Backend>,
    /// The API and the graphics card that draw the windows.
    current: String,
}

impl Choice {
    /// Takes note of the API that the graphics device was created with, of what draws the windows, and of what could.
    pub fn new(api: Option<Backend>, state: &RenderState) -> Self {
        let apis: Vec<_> =
            state.available_adapters.iter().map(|adapter| adapter.get_info().backend).collect();
        let available = Backend::ALL.into_iter().filter(|api| apis.contains(api)).collect();
        let info = state.adapter.get_info();
        let current = format!("{} on {}", name(info.backend), info.name);
        Self { api, device_api: api, available, current }
    }

    /// Shows the choices.
    pub fn show(&mut self, ui: &mut Ui) {
        ui.radio_value(&mut self.api, None, "Automatic");
        for available in &self.available {
            ui.radio_value(&mut self.api, Some(*available), name(*available));
        }
        ui.separator();
        ui.weak(format!("In use: {}", self.current));
        if self.api != self.device_api {
            ui.weak("The change takes effect at the next launch.");
        }
    }
}

/// Returns what selects the graphics card that draws through the given API.
pub fn adapter_selector(api: Backend) -> NativeAdapterSelectorMethod {
    Arc::new(move |adapters, surface| select_adapter(api, adapters, surface))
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
    adapter.cloned().ok_or_else(|| "no graphics card can draw the window".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An API that no graphics card supports does not keep the program from starting.
    #[test]
    fn unavailable_api() {
        let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
        descriptor.backends = wgpu::Backends::NOOP;
        descriptor.backend_options.noop.enable = true;
        let instance = wgpu::Instance::new(descriptor);
        let adapters = pollster::block_on(instance.enumerate_adapters(wgpu::Backends::all()));
        let adapter = select_adapter(Backend::Vulkan, &adapters, None).unwrap();
        assert_eq!(Backend::Noop, adapter.get_info().backend);
        assert!(select_adapter(Backend::Vulkan, &[], None).is_err());
    }
}
