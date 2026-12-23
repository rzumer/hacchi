//! The setting of the PCG-8100.

use crate::settings::SettingsDraft;
use eframe::egui::Ui;
use hacchi::pcg::Voices;

/// Shows whether a PCG-8100 is connected, and the number of its voices.
pub fn show_setting(ui: &mut Ui, draft: &mut SettingsDraft) {
    ui.horizontal(|ui| {
        let mut is_connected = draft.pcg.is_some();
        if ui.checkbox(&mut is_connected, "PCG-8100").changed() {
            draft.pcg = is_connected.then(Voices::default);
        }
        ui.add_enabled_ui(is_connected, |ui| {
            ui.radio_value(&mut draft.pcg, Some(Voices::One), "1 voice");
            ui.radio_value(&mut draft.pcg, Some(Voices::Three), "3 voices");
        });
    });
}
