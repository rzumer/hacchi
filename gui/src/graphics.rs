//! The graphics API that draws the windows, which the user calls the renderer.

use crate::texts::Texts;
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
    /// The choice that the program was launched with.
    launch_api: Option<Backend>,
    /// The APIs that can draw on this host.
    available: Vec<Backend>,
    /// The API and the graphics card that draw the windows, if there are any.
    current: Option<(Backend, String)>,
}

impl Choice {
    /// Takes note of the API that the program was launched with, of what draws the windows, and of what could.
    pub fn new(api: Option<Backend>, state: &RenderState) -> Self {
        let apis: Vec<_> =
            state.available_adapters.iter().map(|adapter| adapter.get_info().backend).collect();
        let available = Backend::ALL.into_iter().filter(|api| apis.contains(api)).collect();
        let info = state.adapter.get_info();
        Self { api, launch_api: api, available, current: Some((info.backend, info.name)) }
    }

    /// Shows the choices.
    pub fn show(&mut self, ui: &mut Ui, texts: &Texts) {
        ui.radio_value(&mut self.api, None, texts.automatic_renderer);
        for available in &self.available {
            ui.radio_value(&mut self.api, Some(*available), name(*available));
        }
        ui.separator();
        if let Some((api, card)) = &self.current {
            ui.weak((texts.current_renderer)(name(*api), card));
        }
        if self.api != self.launch_api {
            ui.weak(texts.renderer_change);
        }
    }
}

/// Returns what selects the graphics card that draws through the given API.
pub fn adapter_selector(api: Backend, texts: &'static Texts) -> NativeAdapterSelectorMethod {
    Arc::new(move |adapters, surface| {
        let adapter = select_adapter(api, adapters, surface);
        adapter.ok_or_else(|| texts.missing_graphics_card.to_string())
    })
}

/// Returns the fastest graphics card that can draw through the given API, or through another one if none can.
fn select_adapter(
    api: Backend,
    adapters: &[Adapter],
    surface: Option<&Surface>,
) -> Option<Adapter> {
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
    adapters.iter().filter(is_usable).min_by_key(rank).cloned()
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
        assert!(select_adapter(Backend::Vulkan, &[], None).is_none());
    }
}
