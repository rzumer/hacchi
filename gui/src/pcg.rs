//! The setting of the PCG-8100.

use crate::settings::SettingsDraft;
use crate::texts::Texts;
use egui::Ui;
use hacchi::pcg::Voices;

/// Shows whether a PCG-8100 is connected, and the number of its voices.
pub fn show_setting(ui: &mut Ui, texts: &Texts, draft: &mut SettingsDraft) {
    ui.horizontal(|ui| {
        let mut is_connected = draft.pcg.is_some();
        if ui.checkbox(&mut is_connected, "PCG-8100").changed() {
            draft.pcg = is_connected.then(Voices::default);
        }
        ui.add_enabled_ui(is_connected, |ui| {
            for voices in [Voices::One, Voices::Three] {
                ui.radio_value(&mut draft.pcg, Some(voices), (texts.voices)(voices));
            }
        });
    });
}
