//! The window of the plotter, with the sheet of paper that it draws on, and the setting of its mode.

use egui::{pos2, vec2, Color32, Pos2, Rect, Ui, Vec2};
use hacchi::plotter::{Mode, Point, PositionKey, Stroke, Wx4671};
use std::time::{Duration, Instant};

/// The size of a sheet of A3 in millimeters, which is the largest that the plotter takes.
const SHEET_SIZE: Vec2 = vec2(420.0, 297.0);
/// The width of a line in millimeters. The plotter takes any pen with a hard fiber tip (Interface Age, May 1981,
/// p. 59), and this is an estimate for a fine one.
const LINE_WIDTH: f32 = 0.4;

/// The size of the keys that move the pen, together.
const KEYS_SIZE: Vec2 = vec2(88.0, 44.0);

/// Returns the position of a point in millimeters from the top left corner of the sheet. The plotting area is taken to
/// be in the middle. On the plotter, its origin is where the user puts the pen by hand before turning the plotter on
/// (m&p COMPUTER 6, September 1980, p. 43).
fn position(point: Point) -> Pos2 {
    let millimeters = |units: i32| units as f32 / Wx4671::UNITS_PER_MILLIMETER as f32;
    let area = vec2(millimeters(Wx4671::WIDTH), millimeters(Wx4671::HEIGHT));
    let margin = (SHEET_SIZE - area) / 2.0;
    pos2(margin.x + millimeters(point.x), SHEET_SIZE.y - margin.y - millimeters(point.y))
}

/// Shows the choice of the mode of the plotter.
pub fn show_mode(ui: &mut Ui, mode: &mut Mode) {
    let mut is_printer = *mode == Mode::Printer;
    if ui.checkbox(&mut is_printer, "Printer mode").clicked() {
        *mode = if is_printer { Mode::Printer } else { Mode::Plotter };
    }
}

/// The window of the plotter.
#[derive(Default)]
pub struct PlotterWindow {
    /// What the plotter has drawn since its sheet was last changed.
    strokes: Vec<Stroke>,
    /// When the plotter was last seen drawing.
    last_drawing: Option<Instant>,
    /// The key of the panel that the user holds, if any.
    key: Option<PositionKey>,
}

impl PlotterWindow {
    /// Passes the key of the panel that is held on to the plotter, and adds what the plotter has drawn since the last
    /// call to the sheet. Returns whether the plotter begins to draw, or draws again after a pause, which opens the
    /// window. It stays closed if the user closes it in the meantime.
    pub fn update(&mut self, plotter: &mut Wx4671) -> bool {
        // The window sets it again while it is held.
        plotter.set_key(self.key.take());
        let strokes = plotter.take_output();
        let mut is_beginning = false;
        if !strokes.is_empty() || plotter.current_stroke().is_some() {
            let now = Instant::now();
            is_beginning = self.last_drawing.is_none_or(|time| now - time > Duration::from_secs(1));
            self.last_drawing = Some(now);
        }
        self.strokes.extend(strokes);
        is_beginning
    }

    /// Shows the contents of the window. Returns the drawing as an SVG document if the user asks to save it.
    pub fn show(&mut self, ui: &mut Ui, plotter: &Wx4671) -> Option<String> {
        let mut document = None;
        let row_size = vec2(ui.available_width(), KEYS_SIZE.y);
        let layout = egui::Layout::left_to_right(egui::Align::Center);
        ui.allocate_ui_with_layout(row_size, layout, |ui| {
            let (lamp, _) = ui.allocate_exact_size(vec2(10.0, 10.0), egui::Sense::hover());
            // The lamp has the same color, and the keys the same places and symbols, as in a photograph of the plotter
            // (m&p COMPUTER 6, September 1980, p. 43).
            let color = if plotter.is_alarm_lit() {
                Color32::from_rgb(255, 180, 50)
            } else {
                Color32::from_rgb(75, 52, 16)
            };
            ui.painter().circle_filled(lamp.center(), 4.0, color);
            ui.label("ALARM");
            ui.separator();
            let (keys, _) = ui.allocate_exact_size(KEYS_SIZE, egui::Sense::hover());
            for (key, label, direction, start, end) in [
                (PositionKey::Left, "Left", Vec2::LEFT, vec2(0.0, 0.0), vec2(0.25, 1.0)),
                (PositionKey::Up, "Up", Vec2::UP, vec2(0.25, 0.0), vec2(0.75, 0.5)),
                (PositionKey::Down, "Down", Vec2::DOWN, vec2(0.25, 0.5), vec2(0.75, 1.0)),
                (PositionKey::Right, "Right", Vec2::RIGHT, vec2(0.75, 0.0), vec2(1.0, 1.0)),
            ] {
                let area = Rect::from_min_max(keys.lerp_inside(start), keys.lerp_inside(end));
                // A button that only senses clicks would be released after 0.8 seconds.
                let button = egui::Button::new("").sense(egui::Sense::drag());
                let response = ui.put(area.shrink(1.0), button);
                response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
                if response.is_pointer_button_down_on() {
                    self.key = Some(key);
                }

                let chevron =
                    [(4.0, 0.0), (-0.5, 5.0), (-4.0, 5.0), (0.5, 0.0), (-4.0, -5.0), (-0.5, -5.0)];
                let outline = chevron.map(|(forward, sideways)| {
                    area.center() + forward * direction + sideways * direction.rot90()
                });
                let stroke = ui.style().interact(&response).fg_stroke;
                ui.painter().add(egui::Shape::closed_line(outline.to_vec(), stroke));
            }
            ui.separator();
            ui.add_enabled_ui(!self.strokes.is_empty(), |ui| {
                if ui.button("Save…").clicked() {
                    document = Some(self.svg());
                }
                if ui.button("New sheet").clicked() {
                    self.strokes.clear();
                    // In printer mode, the user presses this key once the sheet is changed.
                    if plotter.is_waiting_for_sheet() {
                        self.key = Some(PositionKey::Up);
                    }
                }
            });
        });
        ui.separator();
        self.draw_sheet(ui, plotter);
        document
    }

    /// Draws the sheet as large as it can be in the available space, with what has been drawn of the current stroke
    /// and a circle around the pen.
    fn draw_sheet(&self, ui: &mut Ui, plotter: &Wx4671) {
        let (area, _) = ui.allocate_exact_size(ui.available_size(), egui::Sense::hover());
        let scale = (area.size() / SHEET_SIZE).min_elem();
        let sheet = Rect::from_center_size(area.center(), SHEET_SIZE * scale);
        ui.painter().rect_filled(sheet, 0.0, Color32::WHITE);

        // A line that is thinner than a pixel would be faint.
        let pen = egui::Stroke::new((LINE_WIDTH * scale).max(1.0), Color32::from_gray(25));
        let locate = |point| sheet.min + position(point).to_vec2() * scale;
        for stroke in self.strokes.iter().copied().chain(plotter.current_stroke()) {
            let ends = [stroke.start, stroke.end].map(locate);
            if ends[0] == ends[1] {
                ui.painter().circle_filled(ends[0], pen.width / 2.0, pen.color);
            } else {
                ui.painter().line_segment(ends, pen);
            }
        }
        let color = Color32::from_rgb(200, 40, 40);
        ui.painter().circle_stroke(locate(plotter.pen_position()), 4.0, (1.5, color));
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
    use egui_kittest::kittest::Queryable;
    use egui_kittest::Harness;
    use hacchi::clock::{MILLISECOND, SECOND};

    /// Returns a plotter that has carried out the given commands.
    fn plotter(commands: &[u8]) -> Wx4671 {
        let mut plotter = Wx4671::default();
        for code in commands {
            plotter.advance(MILLISECOND, *code, true);
            plotter.advance(MILLISECOND, *code, false);
            plotter.advance(100 * SECOND, *code, false);
        }
        plotter
    }

    /// The keys of the panel move the pen while they are held.
    #[test]
    fn position_keys() {
        let state = (PlotterWindow::default(), Wx4671::default());
        let mut window = Harness::new_ui_state(
            |ui, (window, plotter): &mut (PlotterWindow, Wx4671)| {
                window.update(plotter);
                plotter.advance(SECOND, 0, false);
                window.show(ui, plotter);
            },
            state,
        );
        window.run_steps(3);
        assert_eq!(Point::default(), window.state().1.pen_position());

        let up = window.get_by_label("Up").rect().center();
        window.hover_at(up);
        window.drag_at(up);
        window.run_steps(3);
        let position = window.state().1.pen_position();
        assert!(position.x == 0 && position.y > 0);
        // The pen still moves after a second. Each step lasts a quarter of a second.
        window.run_steps(4);
        let position = window.state().1.pen_position();
        window.run_steps(1);
        assert!(window.state().1.pen_position().y > position.y);
        window.drop_at(up);
        window.run_steps(3);
        let position = window.state().1.pen_position();
        window.run_steps(3);
        assert_eq!(position, window.state().1.pen_position());
    }

    /// A new sheet lets the plotter go on after the last line in printer mode.
    #[test]
    fn full_sheet() {
        let mut plotter = Wx4671::new(Mode::Printer);
        for code in b"-\n".repeat(26) {
            plotter.advance(MILLISECOND, code, true);
            plotter.advance(MILLISECOND, code, false);
            plotter.advance(10 * SECOND, code, false);
        }
        assert!(plotter.is_waiting_for_sheet());

        let mut window = Harness::new_ui_state(
            |ui, (window, plotter): &mut (PlotterWindow, Wx4671)| {
                window.update(plotter);
                plotter.advance(SECOND, 0, false);
                window.show(ui, plotter);
            },
            (PlotterWindow::default(), plotter),
        );
        window.run_steps(3);
        assert!(window.state().1.is_waiting_for_sheet());
        window.get_by_label("New sheet").click();
        window.run_steps(3);
        assert!(!window.state().1.is_waiting_for_sheet());
        assert!(window.state().0.strokes.is_empty());
    }

    /// The sheet keeps what was drawn until the user changes it. The origin of the plotting area is 30 mm from the left
    /// edge of the sheet and 18.5 mm from its bottom one.
    #[test]
    fn sheet() {
        let mut plotter = plotter(b"D3600,2600\nD\nD\n?\n");
        let mut sheet = PlotterWindow::default();
        assert!(!sheet.update(&mut Wx4671::default()));
        assert!(sheet.update(&mut plotter));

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
