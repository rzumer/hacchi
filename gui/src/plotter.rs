//! The window of the plotter, with the sheet of paper that it draws on, and its setting.

use crate::expansion::ExpansionUnit;
use crate::settings::SettingsDraft;
use eframe::egui::{self, pos2, vec2, Color32, Pos2, Rect, Ui, Vec2};
use hacchi::pc8001::PlotterPort;
use hacchi::plotter::{Point, Stroke, Wx4671};
use std::time::{Duration, Instant};

/// The size of a sheet of A3 in millimeters, which is the largest that the plotter takes.
const SHEET_SIZE: Vec2 = vec2(420.0, 297.0);
/// The width of a line in millimeters. The plotter takes any pen with a hard fiber tip (Interface Age, May 1981,
/// p. 59), and this is the width of a fine one.
const LINE_WIDTH: f32 = 0.4;

/// Returns the position of a point in millimeters from the top left corner of the sheet, where the plotting area is in
/// the middle.
fn position(point: Point) -> Pos2 {
    let millimeters = |units: i32| units as f32 / Wx4671::UNITS_PER_MILLIMETER as f32;
    let area = vec2(millimeters(Wx4671::WIDTH), millimeters(Wx4671::HEIGHT));
    let margin = (SHEET_SIZE - area) / 2.0;
    pos2(margin.x + millimeters(point.x), SHEET_SIZE.y - margin.y - millimeters(point.y))
}

/// Shows the choice of the port of the plotter.
pub fn show_setting(ui: &mut Ui, draft: &mut SettingsDraft) {
    let has_pc8011 = draft.expansion.unit == ExpansionUnit::Pc8011;
    let peripherals = &mut draft.peripherals;
    // The printer port only takes one of them, which is the last one that the user has chosen.
    if peripherals.has_printer && peripherals.plotter == Some(PlotterPort::Printer) {
        peripherals.plotter = None;
    }
    ui.horizontal_wrapped(|ui| {
        ui.label("Plotter");
        for (port, label, is_available) in [
            (None, "None", true),
            (Some(PlotterPort::Printer), "Printer port", true),
            (Some(PlotterPort::Pc8011), "PC-8011 parallel port", has_pc8011),
        ] {
            let button = egui::RadioButton::new(peripherals.plotter == port, label);
            if ui.add_enabled(is_available, button).clicked() {
                peripherals.plotter = port;
                peripherals.has_printer &= port != Some(PlotterPort::Printer);
            }
        }
    });
}

/// The window of the plotter.
#[derive(Default)]
pub struct PlotterWindow {
    pub is_open: bool,
    /// What the plotter has drawn since its sheet was last changed.
    strokes: Vec<Stroke>,
    /// When the plotter was last seen drawing.
    last_drawing: Option<Instant>,
}

impl PlotterWindow {
    /// Adds what the plotter has drawn since the last call to the sheet. The window opens when the plotter begins to
    /// draw, or draws again after a pause, but stays closed if the user closes it in the meantime.
    pub fn update(&mut self, plotter: &mut Wx4671) {
        let strokes = plotter.take_output();
        if !strokes.is_empty() || plotter.current_stroke().is_some() {
            let now = Instant::now();
            self.is_open |=
                self.last_drawing.is_none_or(|time| now - time > Duration::from_secs(1));
            self.last_drawing = Some(now);
        }
        self.strokes.extend(strokes);
    }

    /// Shows the contents of the window. Returns the drawing as an SVG document if the user asks to save it.
    pub fn show(&mut self, ui: &mut Ui, plotter: &Wx4671) -> Option<String> {
        let mut document = None;
        ui.horizontal(|ui| {
            let (lamp, _) = ui.allocate_exact_size(vec2(10.0, 10.0), egui::Sense::hover());
            let color = if plotter.is_alarm_lit() {
                Color32::from_rgb(250, 60, 50)
            } else {
                Color32::from_rgb(70, 20, 20)
            };
            ui.painter().circle_filled(lamp.center(), 4.0, color);
            ui.label("ALARM");
            ui.separator();
            ui.add_enabled_ui(!self.strokes.is_empty(), |ui| {
                if ui.button("Save…").clicked() {
                    document = Some(self.svg());
                }
                if ui.button("New sheet").clicked() {
                    self.strokes.clear();
                }
            });
        });
        ui.separator();
        self.draw_sheet(ui, plotter.current_stroke());
        document
    }

    /// Draws the sheet as large as it can be in the available space, with what has been drawn of the current stroke.
    fn draw_sheet(&self, ui: &mut Ui, current_stroke: Option<Stroke>) {
        let (area, _) = ui.allocate_exact_size(ui.available_size(), egui::Sense::hover());
        let scale = (area.size() / SHEET_SIZE).min_elem();
        let sheet = Rect::from_center_size(area.center(), SHEET_SIZE * scale);
        ui.painter().rect_filled(sheet, 0.0, Color32::WHITE);

        // A line that is thinner than a pixel would be faint.
        let pen = egui::Stroke::new((LINE_WIDTH * scale).max(1.0), Color32::from_gray(25));
        for stroke in self.strokes.iter().copied().chain(current_stroke) {
            let ends = [stroke.start, stroke.end]
                .map(|point| sheet.min + position(point).to_vec2() * scale);
            if ends[0] == ends[1] {
                ui.painter().circle_filled(ends[0], pen.width / 2.0, pen.color);
            } else {
                ui.painter().line_segment(ends, pen);
            }
        }
    }

    /// Returns the sheet as an SVG document, in millimeters.
    fn svg(&self) -> String {
        let Vec2 { x: width, y: height } = SHEET_SIZE;
        let lines = self.strokes.iter().map(|stroke| {
            let [start, end] = [stroke.start, stroke.end].map(position);
            format!("M{:.1} {:.1}L{:.1} {:.1}", start.x, start.y, end.x, end.y)
        });
        // Lines have round ends, which make those without a length into dots.
        format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width}mm\" height=\"{height}mm\" \
             viewBox=\"0 0 {width} {height}\">\n\
             <rect width=\"{width}\" height=\"{height}\" fill=\"white\"/>\n\
             <path fill=\"none\" stroke=\"#191919\" stroke-width=\"{LINE_WIDTH}\" \
             stroke-linecap=\"round\" d=\"{}\"/>\n</svg>\n",
            lines.collect::<Vec<_>>().join("\n")
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::emulator::Emulator;
    use crate::settings::Settings;
    use egui_kittest::kittest::Queryable;
    use egui_kittest::Harness;
    use hacchi::clock::{MILLISECOND, SECOND};

    /// Returns a plotter that has carried out the given commands.
    fn plotter(commands: &[u8]) -> Wx4671 {
        let mut plotter = Wx4671::default();
        for code in commands {
            plotter.advance(MILLISECOND, *code, false);
            plotter.advance(MILLISECOND, *code, true);
            plotter.advance(100 * SECOND, *code, true);
        }
        plotter
    }

    /// The printer and the plotter take the printer port from each other. The parallel port needs a PC-8011.
    #[test]
    fn setting() {
        let mut draft = Emulator::new(&Settings::default(), None).settings_draft();
        draft.peripherals.has_printer = true;
        let mut window = Harness::new_ui_state(show_setting, draft);
        let mut choose = |unit, label: &str| {
            window.state_mut().expansion.unit = unit;
            window.run();
            window.get_by_label(label).click();
            window.run();
            let peripherals = &mut window.state_mut().peripherals;
            let choice = (peripherals.has_printer, peripherals.plotter);
            peripherals.has_printer = true;
            choice
        };
        let (none, pc8011) = (ExpansionUnit::None, ExpansionUnit::Pc8011);
        assert_eq!((true, None), choose(none, "PC-8011 parallel port"));
        assert_eq!((true, Some(PlotterPort::Pc8011)), choose(pc8011, "PC-8011 parallel port"));
        assert_eq!((false, Some(PlotterPort::Printer)), choose(pc8011, "Printer port"));
        window.run();
        assert_eq!(None, window.state().peripherals.plotter);
    }

    /// The sheet keeps what was drawn until the user changes it. The origin of the plotting area is 30 mm from the left
    /// edge of the sheet and 18.5 mm from its bottom one.
    #[test]
    fn sheet() {
        let mut plotter = plotter(b"D3600,2600\nD\nD\n?\n");
        let mut sheet = PlotterWindow::default();
        sheet.update(&mut Wx4671::default());
        assert!(!sheet.is_open);
        sheet.update(&mut plotter);
        assert!(sheet.is_open);

        let state = (sheet, None);
        let mut window = Harness::new_ui_state(
            |ui, (sheet, document): &mut (PlotterWindow, Option<String>)| {
                *document = sheet.show(ui, &plotter).or(document.take());
            },
            state,
        );
        window.get_by_label("Save…").click();
        window.run();
        let document = window.state().1.as_ref().unwrap();
        assert!(document.contains("width=\"420mm\" height=\"297mm\" viewBox=\"0 0 420 297\""));
        let lines = "d=\"M30.0 278.5L390.0 18.5\nM390.0 18.5L30.0 278.5\nM30.0 278.5L30.0 278.5\"";
        assert!(document.contains(lines), "{document}");
        window.get_by_label("New sheet").click();
        window.run();
        assert!(window.state().0.strokes.is_empty());
    }
}
