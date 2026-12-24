//! The window of the multimeter, with its front panel and the value at its input, and its setting.

use crate::expansion::ExpansionUnit;
use crate::settings::SettingsDraft;
use crate::texts::Texts;
use egui::{vec2, Color32, RichText, Ui};
use hacchi::multimeter::{Function, Hp3438a, RangeSwitch};

/// Shows whether the multimeter is connected, and its address.
pub fn show_setting(ui: &mut Ui, texts: &Texts, draft: &mut SettingsDraft) {
    let has_pc8011 = draft.expansion.unit == ExpansionUnit::Pc8011;
    let peripherals = &mut draft.peripherals;
    ui.horizontal(|ui| {
        if has_pc8011 {
            ui.checkbox(&mut peripherals.has_multimeter, texts.multimeter);
            ui.add_enabled_ui(peripherals.has_multimeter, |ui| {
                let label = ui.label(texts.ieee488_address);
                let address = &mut peripherals.multimeter_address;
                ui.add(egui::DragValue::new(address).range(0..=30)).labelled_by(label.id);
            });
        } else {
            // It is shown unchecked, but keeps its setting for when it can be connected.
            ui.add_enabled(false, egui::Checkbox::new(&mut false, texts.multimeter));
            ui.weak(texts.needs_pc8011);
        }
    });
}

/// Shows the display, the lamps and the switches of the front panel, and the value at the input.
pub fn show_panel(ui: &mut Ui, texts: &Texts, multimeter: &mut Hp3438a) {
    const LIT: Color32 = Color32::from_rgb(255, 70, 50);
    ui.horizontal(|ui| {
        egui::Frame::new().fill(Color32::from_rgb(30, 8, 8)).inner_margin(8.0).show(ui, |ui| {
            let (digits, unit) = match multimeter.display() {
                Some(reading) => (reading.to_string(), reading.unit()),
                None => Default::default(),
            };
            // The digits stay in place when the sign or the unit changes.
            let digits = RichText::new(format!("{digits:>6}")).monospace().size(40.0).color(LIT);
            ui.label(digits);
            ui.label(RichText::new(format!("{unit:<2}")).monospace().size(20.0).color(LIT));
        });
        ui.vertical(|ui| {
            for (label, is_lit) in [
                ("LISTEN", multimeter.is_listener()),
                ("TALK", multimeter.is_talker()),
                ("REMOTE", multimeter.is_remote()),
            ] {
                ui.horizontal(|ui| {
                    let (lamp, _) = ui.allocate_exact_size(vec2(10.0, 10.0), egui::Sense::hover());
                    let color = if is_lit { LIT } else { Color32::from_rgb(70, 20, 20) };
                    ui.painter().circle_filled(lamp.center(), 4.0, color);
                    ui.label(label);
                });
            }
        });
    });
    ui.add_space(4.0);

    egui::Grid::new("multimeter").num_columns(2).show(ui, |ui| {
        ui.label(texts.function);
        ui.horizontal(|ui| {
            for (function, label) in [
                (Function::DcVoltage, "DC V"),
                (Function::AcVoltage, "AC V"),
                (Function::DcCurrent, "DC mA"),
                (Function::AcCurrent, "AC mA"),
                (Function::Resistance, "kΩ"),
            ] {
                ui.selectable_value(&mut multimeter.function, function, label);
            }
        });
        ui.end_row();

        // As on the panel, a label only has units where they are not that of the function.
        ui.label(texts.range);
        ui.horizontal(|ui| {
            for (range, label) in [
                (RangeSwitch::Ohms20, "20 Ω"),
                (RangeSwitch::Milli200, "200 mV µA Ω"),
                (RangeSwitch::Unit2, "2"),
                (RangeSwitch::Unit20, "20"),
                (RangeSwitch::Unit200, "200"),
                (RangeSwitch::Unit2000, "2000 / 1200 V"),
                (RangeSwitch::Megohms20, "20 MΩ"),
                (RangeSwitch::Auto, "Auto V Ω"),
            ] {
                ui.selectable_value(&mut multimeter.range, range, label);
            }
        });
        ui.end_row();

        // The unit of the function, its value in V, A or Ω, the limits of the input, and the change for each pixel that
        // the user drags the value by. The limits are the highest voltage and current of the specifications.
        let (unit, scale, limits, speed) = match multimeter.function {
            Function::DcVoltage => (" V", 1.0, -1200.0..=1200.0, 0.01),
            Function::AcVoltage => (" V", 1.0, 0.0..=1200.0, 0.01),
            Function::DcCurrent => (" mA", 1e-3, -2000.0..=2000.0, 0.1),
            Function::AcCurrent => (" mA", 1e-3, 0.0..=2000.0, 0.1),
            Function::Resistance => (" kΩ", 1e3, 0.0..=1e6, 0.1),
        };
        let label = ui.label(texts.input);
        let mut input = multimeter.input / scale;
        let value = egui::DragValue::new(&mut input).range(limits).speed(speed).max_decimals(6);
        if ui.add(value.suffix(unit)).labelled_by(label.id).changed() {
            multimeter.input = input * scale;
        }
        ui.end_row();
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::emulator::Emulator;
    use crate::settings::Settings;
    use crate::texts::ENGLISH;
    use egui_kittest::kittest::Queryable;
    use egui_kittest::Harness;
    use hacchi::clock::{MILLISECOND, SECOND};
    use hacchi::ieee488::Lines;

    /// The multimeter needs a PC-8011.
    #[test]
    fn setting() {
        let draft = Emulator::new(&Settings::default(), None).settings_draft();
        let mut window =
            Harness::new_ui_state(|ui, draft| show_setting(ui, &ENGLISH, draft), draft);
        window.get_by_label("Multimeter").click();
        window.run();
        assert!(!window.state().peripherals.has_multimeter);
        window.state_mut().expansion.unit = ExpansionUnit::Pc8011;
        window.run();
        window.get_by_label("Multimeter").click();
        window.run();
        assert!(window.state().peripherals.has_multimeter);
    }

    /// The panel shows the reading of the input with the function and the range that the user selects.
    #[test]
    fn panel() {
        let mut multimeter = Hp3438a::default();
        multimeter.input = 1.5;
        let mut window = Harness::new_ui_state(
            |ui, multimeter| show_panel(ui, &ENGLISH, multimeter),
            multimeter,
        );
        let mut read = |label: &str| {
            window.get_by_label(label).click();
            window.run();
            for _ in 0..2 * SECOND / MILLISECOND {
                window.state_mut().advance(MILLISECOND, Lines::default());
            }
            window.run();
            let reading = window.state().display().unwrap();
            window.get_by_label(&format!("{:>6}", reading.to_string()));
            window.get_by_label(&format!("{:<2}", reading.unit()));
            format!("{reading} {}", reading.unit())
        };
        assert_eq!("1.500 V", read("DC V"));
        assert_eq!("1.50 V", read("20"));
        assert_eq!("OL V", read("20 MΩ"));
        assert_eq!("1500 mA", {
            read("DC mA");
            read("2000 / 1200 V")
        });
    }
}
