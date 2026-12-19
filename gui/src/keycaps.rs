//! A picture of the keyboard of the PC-8001, whose keys can be clicked.
//!
//! The position of the keys and their legends follow the key layout chart of パソコンPCシリーズ 8001・6001 ハンドブック
//! (朝日ソノラマ, 1982, pp. 6-7), and a photograph of a PC-8001 (Wikimedia Commons, "PC-8001 keyboard.jpg"), which also
//! gives the colors. Rows are shifted from each other by half a key, a quarter and half a key, like those of a
//! typewriter.
//!
//! The graphic character that each key gives with GRPH is what N-BASIC 1.1 puts on the screen for it. On the keyboard
//! of the photograph, these characters are on stickers on the front of the keys. Here, they take the place of the
//! legends while GRPH is down.

use crate::keyboard::{HostKeyboard, Position, KANA, SHIFT};
use eframe::egui::{
    self, pos2, vec2, Align2, Color32, ColorImage, Context, CornerRadius, FontFamily, FontId, Rect,
    Sense, Stroke, TextureHandle, TextureOptions, Ui, Vec2,
};
use std::sync::Arc;

/// The width of the keyboard and its height, in keys, with a margin around the keys.
const SIZE: Vec2 = vec2(20.0, 6.5);
/// The size of the picture that holds the characters of the machine, which are 16 per row.
const CHARACTERS_SIZE: usize = 16 * 8;
/// The size of legends as a share of that of a key: the character of the key alone, its other characters, and words,
/// which are all written at the same size.
const CHARACTER_SIZE: f32 = 0.3;
const OTHER_CHARACTER_SIZE: f32 = 0.24;
const WORD_SIZE: f32 = 0.22;
/// Where the characters of a key are written from its center, as shares of its size: the key alone at the upper left,
/// the one with SHIFT raised next to it, the one with KANA and SHIFT on the right, and the one with KANA below, as on
/// the keys of the photograph.
const CHARACTER_OFFSETS: [Vec2; 4] =
    [vec2(-0.2, -0.1), vec2(0.03, -0.19), vec2(0.04, 0.19), vec2(0.24, -0.08)];

const CASE: Color32 = Color32::from_rgb(72, 66, 62);
const LIGHT_KEY: Color32 = Color32::from_rgb(204, 200, 182);
const DARK_KEY: Color32 = Color32::from_rgb(138, 136, 114);
const PRESSED_KEY: Color32 = Color32::from_rgb(232, 150, 60);
const SELECTED_KEY: Color32 = Color32::from_rgb(110, 170, 230);
const LIGHT_LEGEND: Color32 = Color32::from_rgb(240, 240, 232);
const DARK_LEGEND: Color32 = Color32::from_rgb(40, 38, 36);

const GRAPH: Position = (8, 4);
/// The keys that are held along with another one, which a click keeps down until the next key is released.
const MODIFIERS: [Position; 3] = [SHIFT, GRAPH, (8, 7)];

/// The character that each key gives with GRPH, by its position in the matrix, or 0 if it gives none.
#[rustfmt::skip]
const GRAPH_CHARACTERS: [[u8; 8]; 8] = [
    [0x9A, 0x93, 0x8F, 0x92, 0xE1, 0xE2, 0xE3, 0x98],
    [0x91, 0x99, 0x95, 0xE0, 0x96, 0x90, 0x9B, 0x00],
    [0x8A, 0x9E, 0x84, 0x82, 0xE6, 0xE4, 0xE7, 0xEC],
    [0xED, 0xE8, 0xEA, 0xEB, 0x8E, 0x86, 0x85, 0xE9],
    [0x8D, 0x9C, 0xE5, 0x9F, 0xEE, 0xF0, 0x83, 0x9D],
    [0x81, 0xEF, 0x80, 0x00, 0xF1, 0x00, 0x8B, 0x8C],
    [0xF7, 0x00, 0x00, 0x00, 0x00, 0xF2, 0xF3, 0xF4],
    [0xF5, 0xF6, 0x94, 0x89, 0x87, 0x88, 0x97, 0x00],
];

/// The name of the font that legends are written with, which is one of the host that has kana.
const FONT: &str = "keycaps";
/// Where such fonts are on Windows, macOS and Linux.
const FONT_PATHS: [&str; 8] = [
    "C:/Windows/Fonts/YuGothM.ttc",
    "C:/Windows/Fonts/meiryo.ttc",
    "C:/Windows/Fonts/msgothic.ttc",
    "/System/Library/Fonts/ヒラギノ角ゴシック W4.ttc",
    "/System/Library/Fonts/Hiragino Sans GB.ttc",
    "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/truetype/fonts-japanese-gothic.ttf",
];

/// The characters of the PC-8001 from A1h to DFh, which are those of JIS X 0201.
const KANA_CHARACTERS: &str =
    "。「」、・ヲァィゥェォャュョッーアイウエオカキクケコサシスセソタチツテトナニヌネノハヒフヘホマミムメモヤユヨラリルレロワン゛゜";

/// Returns the character that a font has for a character of the PC-8001, if it is a letter, a digit, a sign or a kana.
fn character(code: u8) -> Option<char> {
    match code {
        b'\\' => Some('¥'),
        0x21..=0x7E => Some(char::from(code)),
        0xA1..=0xDF => KANA_CHARACTERS.chars().nth(usize::from(code - 0xA1)),
        _ => None,
    }
}

/// What is written on a key, as codes of the character set of the PC-8001.
enum Legend {
    /// The character of the key alone, with SHIFT, with KANA, and with both. Unused ones are spaces.
    Characters([u8; 4]),
    /// One or two words.
    Words(&'static [&'static [u8]]),
    /// Arrows that point from the center of the key, the first one with SHIFT: 0 for up, then clockwise.
    Arrows([u8; 2]),
}

struct Key {
    /// The position of the left edge of the key and its row from the top, then its width, in keys.
    x: f32,
    row: u8,
    width: f32,
    legend: Legend,
    /// The position of the key in the matrix that the machine reads.
    position: Position,
}

impl Key {
    /// Returns what the key is called, which is its legend.
    fn name(&self) -> String {
        let text =
            |codes: &[u8]| codes.iter().filter_map(|code| character(*code)).collect::<String>();
        match &self.legend {
            Legend::Characters(codes) => text(&codes[..2]),
            Legend::Words([]) => "Space".to_string(),
            Legend::Words(words) => {
                words.iter().map(|word| text(word)).collect::<Vec<_>>().join(" ")
            }
            Legend::Arrows([2, _]) => "↑↓".to_string(),
            Legend::Arrows(_) => "→←".to_string(),
        }
    }
}

/// The legend of a key with characters, and its position in the matrix.
type CharacterKey = (&'static [u8; 4], Position);

/// Returns the keys of the keyboard.
fn keys() -> Vec<Key> {
    use Legend::{Arrows, Characters, Words};
    let mut keys = Vec::new();
    let mut add = |x: f32, row: u8, width: f32, legend, position| {
        keys.push(Key { x, row, width, legend, position });
    };

    let function_keys: [&'static [&'static [u8]]; 5] =
        [&[b"f\xA51"], &[b"f\xA52"], &[b"f\xA53"], &[b"f\xA54"], &[b"f\xA55"]];
    for (index, label) in function_keys.into_iter().enumerate() {
        add(2.5 + 2.0 * index as f32, 0, 2.0, Words(label), (9, 1 + index));
    }

    // The rows of characters, each with the position of its first key, then the legend of each key and its
    // position in the matrix.
    let rows: [(f32, u8, &[CharacterKey]); 4] = [
        (
            0.5,
            1,
            &[
                (b"1!\xC7 ", (6, 1)),
                (b"2\"\xCC ", (6, 2)),
                (b"3#\xB1\xA7", (6, 3)),
                (b"4$\xB3\xA9", (6, 4)),
                (b"5%\xB4\xAA", (6, 5)),
                (b"6&\xB5\xAB", (6, 6)),
                (b"7'\xD4\xAC", (6, 7)),
                (b"8(\xD5\xAD", (7, 0)),
                (b"9)\xD6\xAE", (7, 1)),
                (b"0 \xDC\xA6", (6, 0)),
                (b"-=\xCE ", (5, 7)),
                (b"^ \xCD ", (5, 6)),
                (b"\\ \xB0 ", (5, 4)),
            ],
        ),
        (
            1.0,
            2,
            &[
                (b"Q \xC0 ", (4, 1)),
                (b"W \xC3 ", (4, 7)),
                (b"E \xB2\xA8", (2, 5)),
                (b"R \xBD ", (4, 2)),
                (b"T \xB6 ", (4, 4)),
                (b"Y \xDD ", (5, 1)),
                (b"U \xC5 ", (4, 5)),
                (b"I \xC6 ", (3, 1)),
                (b"O \xD7 ", (3, 7)),
                (b"P \xBE ", (4, 0)),
                (b"@ \xDE ", (2, 0)),
                (b"[ \xDF\xA2", (5, 3)),
            ],
        ),
        (
            1.25,
            3,
            &[
                (b"A \xC1 ", (2, 1)),
                (b"S \xC4 ", (4, 3)),
                (b"D \xBC ", (2, 4)),
                (b"F \xCA ", (2, 6)),
                (b"G \xB7 ", (2, 7)),
                (b"H \xB8 ", (3, 0)),
                (b"J \xCF ", (3, 2)),
                (b"K \xC9 ", (3, 3)),
                (b"L \xD8 ", (3, 4)),
                (b";+\xDA ", (7, 3)),
                (b":*\xB9 ", (7, 2)),
                (b"] \xD1\xA3", (5, 5)),
            ],
        ),
        (
            1.75,
            4,
            &[
                (b"Z \xC2\xAF", (5, 2)),
                (b"X \xBB ", (5, 0)),
                (b"C \xBF ", (2, 3)),
                (b"V \xCB ", (4, 6)),
                (b"B \xBA ", (2, 2)),
                (b"N \xD0 ", (3, 6)),
                (b"M \xD3 ", (3, 5)),
                (b",<\xC8\xA4", (7, 4)),
                (b".>\xD9\xA1", (7, 5)),
                (b"/?\xD2\xA5", (7, 6)),
                (b" _\xDB ", (7, 7)),
            ],
        ),
    ];
    for (start, row, characters) in rows {
        for (index, (legend, position)) in characters.iter().enumerate() {
            add(start + index as f32, row, 1.0, Characters(**legend), *position);
        }
    }

    add(13.5, 1, 1.0, Words(&[b"STOP"]), (9, 0));
    add(0.0, 2, 1.0, Words(&[b"ESC"]), (9, 7));
    add(13.0, 2, 1.5, Words(&[b"RETURN"]), (1, 7));
    add(0.25, 3, 1.0, Words(&[b"CTRL"]), (8, 7));
    add(13.25, 3, 1.0, Words(&[b"\xB6", b"\xC5"]), KANA);
    add(0.0, 4, 1.75, Words(&[b"SHIFT"]), SHIFT);
    add(12.75, 4, 1.75, Words(&[b"SHIFT"]), SHIFT);
    add(2.5, 5, 1.0, Words(&[b"GRPH"]), (8, 4));
    add(3.5, 5, 8.0, Words(&[]), (9, 6));

    // The numeric keypad.
    let pad = 15.5;
    add(pad, 1, 1.0, Words(&[b"HOME", b"CLR"]), (8, 0));
    add(pad + 1.0, 1, 1.0, Arrows([2, 0]), (8, 1));
    add(pad + 2.0, 1, 1.0, Arrows([3, 1]), (8, 2));
    add(pad + 3.0, 1, 1.0, Words(&[b"INS", b"DEL"]), (8, 3));
    let pad_rows: [[(&[u8], Position); 4]; 4] = [
        [(b"7", (0, 7)), (b"8", (1, 0)), (b"9", (1, 1)), (b"*", (1, 2))],
        [(b"4", (0, 4)), (b"5", (0, 5)), (b"6", (0, 6)), (b"+", (1, 3))],
        [(b"1", (0, 1)), (b"2", (0, 2)), (b"3", (0, 3)), (b"=", (1, 4))],
        [(b"0", (0, 0)), (b",", (1, 5)), (b".", (1, 6)), (b"RET", (1, 7))],
    ];
    for (row, keys) in pad_rows.into_iter().enumerate() {
        for (column, (label, position)) in keys.into_iter().enumerate() {
            let legend = match label {
                b"RET" => Words(&[b"RET"]),
                _ => Characters([label[0], b' ', b' ', b' ']),
            };
            add(pad + column as f32, row as u8 + 2, 1.0, legend, position);
        }
    }

    keys
}

/// The keyboard that is drawn under the picture.
pub struct Keycaps {
    keys: Vec<Key>,
    /// The characters of the machine, in rows of 16, for the legends that fonts do not have.
    characters: TextureHandle,
    /// Whether a font of the host with kana was found. The characters of the machine stand for it otherwise.
    has_font: bool,
    /// The key that the pointer holds down, and the modifiers that a click has left down.
    held: Option<Position>,
    latched: Vec<Position>,
    /// The key whose bindings are being changed.
    selected: Option<Position>,
}

impl Keycaps {
    /// The height of the keyboard for a width of 1.
    pub const PROPORTIONS: f32 = SIZE.y / SIZE.x;
    /// The height of the bar that is shown above the keyboard while its layout is edited, in points.
    pub const BAR_HEIGHT: f32 = 36.0;

    pub fn new(ctx: &Context) -> Self {
        let blank = ColorImage::filled([CHARACTERS_SIZE; 2], Color32::TRANSPARENT);
        Self {
            keys: keys(),
            // The characters are made of dots, which stay sharp when they are not blended.
            characters: ctx.load_texture("characters", blank, TextureOptions::NEAREST),
            has_font: load_font(ctx),
            held: None,
            latched: Vec::new(),
            selected: None,
        }
    }

    /// Takes the shape of the characters from the character generator of the machine, which has 8 lines of 8 dots
    /// for each of them.
    pub fn set_characters(&mut self, rom: &[u8]) {
        let mut image = ColorImage::filled([CHARACTERS_SIZE; 2], Color32::TRANSPARENT);
        for (index, line) in rom.iter().enumerate().take(256 * 8) {
            let (code, y) = (index / 8, index % 8);
            for x in (0..8).filter(|x| line << x & 0x80 != 0) {
                image[(code % 16 * 8 + x, code / 16 * 8 + y)] = Color32::WHITE;
            }
        }
        self.characters.set(image, TextureOptions::NEAREST);
    }

    /// Returns the keys that are pressed on this keyboard.
    pub fn pressed(&self) -> impl Iterator<Item = Position> + '_ {
        self.held.iter().chain(&self.latched).copied()
    }

    /// Draws the keyboard in the available space, and handles clicks on its keys. Keys that the host holds down are
    /// highlighted. While the layout is edited, a click selects a key instead, and the next key of the host that is
    /// pressed is bound to it.
    pub fn show(&mut self, ui: &mut Ui, keyboard: &mut HostKeyboard, is_editing: bool) {
        let mut area = ui.available_rect_before_wrap();
        ui.painter().rect_filled(area, CornerRadius::ZERO, CASE);
        if is_editing {
            let bar = area.split_top_bottom_at_y(area.top() + Self::BAR_HEIGHT).0;
            area.min.y = bar.bottom();
            self.show_bindings(
                &mut ui.new_child(egui::UiBuilder::new().max_rect(bar.shrink(6.0))),
                keyboard,
            );
        } else {
            self.selected = None;
        }
        keyboard.set_capturing(self.selected.is_some());

        let unit = (area.size() / SIZE).min_elem();
        let origin = pos2(area.center().x - unit * SIZE.x / 2.0, area.top());
        let host_keys = keyboard.positions();
        let is_graph = self.latched.contains(&GRAPH) || host_keys.contains(&GRAPH);

        let mut held = None;
        let mut is_released = false;
        for (index, key) in self.keys.iter().enumerate() {
            let corner = origin + unit * vec2(key.x + 0.25, f32::from(key.row) + 0.25);
            let rect = Rect::from_min_size(corner, unit * vec2(key.width, 1.0)).shrink(unit * 0.04);
            let response = ui.interact(rect, ui.scope_id().with(("key", index)), Sense::click());

            if is_editing {
                if response.clicked() {
                    self.selected = (self.selected != Some(key.position)).then_some(key.position);
                }
            } else if key.position == KANA {
                keyboard.is_kana_locked ^= response.clicked();
            } else if MODIFIERS.contains(&key.position) {
                if response.clicked() {
                    match self.latched.iter().position(|latched| *latched == key.position) {
                        Some(latched) => drop(self.latched.remove(latched)),
                        None => self.latched.push(key.position),
                    }
                }
            } else if response.is_pointer_button_down_on() {
                held = Some(key.position);
            } else if response.drag_stopped() || response.clicked() {
                is_released = true;
            }

            let is_pressed = held == Some(key.position)
                || self.latched.contains(&key.position)
                || host_keys.contains(&key.position);
            // Keys with a word or an arrow are darker than those with characters, as is the space bar.
            let is_dark = match &key.legend {
                Legend::Words(words) => !words.is_empty(),
                Legend::Arrows(_) => true,
                Legend::Characters(_) => false,
            };
            let color =
                match (is_editing && self.selected == Some(key.position), is_pressed, is_dark) {
                    (true, ..) => SELECTED_KEY,
                    (_, true, _) => PRESSED_KEY,
                    (_, _, true) => DARK_KEY,
                    _ => LIGHT_KEY,
                };
            ui.painter().rect_filled(rect, unit * 0.12, color);
            let legend = if is_dark { LIGHT_LEGEND } else { DARK_LEGEND };
            let graph = GRAPH_CHARACTERS.get(key.position.0).map_or(0, |row| row[key.position.1]);
            if is_graph && graph != 0 {
                self.draw_dots(ui, graph, rect.center(), unit * 0.5, legend);
            } else {
                self.draw_legend(ui, rect, unit, &key.legend, legend);
            }
        }

        // A modifier that was clicked stays down for one key.
        if is_released && self.held.is_some() {
            self.latched.clear();
        }
        self.held = held.filter(|_| !is_editing);
    }

    /// Shows the keys of the host that stand for the selected key, each with a button to remove it, and binds the
    /// next key that is pressed to it.
    fn show_bindings(&mut self, ui: &mut Ui, keyboard: &mut HostKeyboard) {
        ui.horizontal_centered(|ui| {
            let Some(position) = self.selected else {
                ui.label(
                    "Click a key to see or change the keys of your keyboard that stand for it.",
                );
                return;
            };
            if let Some(key) = keyboard.take_captured() {
                keyboard.bind(key, Some(position));
            }

            let name = self.keys.iter().find(|key| key.position == position).map(Key::name);
            ui.strong(name.unwrap_or_default());
            for (key, is_shifted) in keyboard.host_keys(position) {
                let name = format!("{key:?}").replace("Key", "").replace("Digit", "");
                let shift = if is_shifted { " (with SHIFT)" } else { "" };
                if ui.button(format!("{name}{shift}  ✖")).clicked() {
                    keyboard.bind(key, None);
                }
            }
            ui.weak("Press a key to add it.");
            if ui.button("Reset all keys").clicked() {
                keyboard.set_bindings([]);
            }
        });
    }

    /// Draws a character with the dots that it has on the machine.
    fn draw_dots(&self, ui: &Ui, code: u8, center: egui::Pos2, size: f32, color: Color32) {
        let corner = pos2(f32::from(code % 16), f32::from(code / 16)) * 8.0;
        let uv = Rect::from_min_size(corner, Vec2::splat(8.0)) / CHARACTERS_SIZE as f32;
        let dots = Rect::from_center_size(center, Vec2::splat(size));
        ui.painter().image(self.characters.id(), dots, uv, color);
    }

    /// Writes characters around a point, with the font of the host if it has one.
    fn draw_text(&self, ui: &Ui, codes: &[u8], center: egui::Pos2, size: f32, color: Color32) {
        let text: Option<String> = codes.iter().map(|code| character(*code)).collect();
        match text.filter(|_| self.has_font) {
            Some(text) => {
                let font = FontId::new(size, FontFamily::Name(FONT.into()));
                ui.painter().text(center, Align2::CENTER_CENTER, text, font, color);
            }
            None => {
                for (index, code) in codes.iter().enumerate() {
                    let offset = (index as f32 - (codes.len() as f32 - 1.0) / 2.0) * size * 0.8;
                    self.draw_dots(ui, *code, center + vec2(offset, 0.0), size * 0.8, color);
                }
            }
        }
    }

    fn draw_legend(&self, ui: &Ui, rect: Rect, unit: f32, legend: &Legend, color: Color32) {
        let center = rect.center();
        match legend {
            Legend::Characters([main, shift, kana, kana_shift]) => {
                let is_alone = [shift, kana, kana_shift].iter().all(|code| **code == b' ');
                if is_alone {
                    self.draw_text(ui, &[*main], center, unit * CHARACTER_SIZE * 1.3, color);
                    return;
                }
                let sizes = [
                    CHARACTER_SIZE,
                    OTHER_CHARACTER_SIZE,
                    OTHER_CHARACTER_SIZE,
                    OTHER_CHARACTER_SIZE,
                ];
                let codes = [main, shift, kana, kana_shift];
                for ((code, offset), size) in codes.into_iter().zip(CHARACTER_OFFSETS).zip(sizes) {
                    if *code != b' ' {
                        self.draw_text(ui, &[*code], center + offset * unit, size * unit, color);
                    }
                }
            }
            Legend::Words(words) => {
                let size = unit * WORD_SIZE;
                for (line, word) in words.iter().enumerate() {
                    let offset = (line as f32 - (words.len() as f32 - 1.0) / 2.0) * size * 1.15;
                    self.draw_text(ui, word, center + vec2(0.0, offset), size, color);
                }
            }
            Legend::Arrows(directions) => {
                let size = unit * CHARACTER_SIZE;
                for (line, direction) in directions.iter().enumerate() {
                    let center = center + vec2(0.0, (line as f32 - 0.5) * size * 1.1);
                    let vector = [vec2(0.0, -1.0), vec2(1.0, 0.0), vec2(0.0, 1.0), vec2(-1.0, 0.0)]
                        [usize::from(*direction)]
                        * size
                        * 0.8;
                    ui.painter().arrow(
                        center - vector / 2.0,
                        vector,
                        Stroke::new(size * 0.12, color),
                    );
                }
            }
        }
    }
}

/// Adds a font of the host that has kana to those of the interface, under the name [`FONT`]. Returns whether there is
/// one.
fn load_font(ctx: &Context) -> bool {
    let Some(font) = FONT_PATHS.iter().find_map(|path| std::fs::read(path).ok()) else {
        return false;
    };
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert(FONT.to_string(), Arc::new(egui::FontData::from_owned(font)));
    // The default fonts follow, for the few signs that the font may lack.
    let mut names = vec![FONT.to_string()];
    names.extend(fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default());
    fonts.families.insert(FontFamily::Name(FONT.into()), names);
    ctx.set_fonts(fonts);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every key of the matrix has a place on the keyboard, and keys do not overlap.
    #[test]
    fn layout() {
        let keys = keys();
        for row in 0..10 {
            for column in 0..8 {
                assert!(keys.iter().any(|key| key.position == (row, column)), "{row}, {column}");
            }
        }
        // Both SHIFT keys and both RETURN keys share a position.
        assert_eq!(80 + 2, keys.len());

        for (index, key) in keys.iter().enumerate() {
            for other in &keys[index + 1..] {
                let is_apart = key.row != other.row
                    || key.x + key.width <= other.x
                    || other.x + other.width <= key.x;
                assert!(is_apart, "{:?} and {:?}", key.position, other.position);
            }
            assert!(key.x >= 0.0 && key.x + key.width <= SIZE.x - 0.5);
        }
    }

    /// Keys are named after their legends.
    #[test]
    fn names() {
        let keys = keys();
        let name = |position| keys.iter().find(|key| key.position == position).unwrap().name();
        assert_eq!("STOP", name((9, 0)));
        assert_eq!("1!", name((6, 1)));
        assert_eq!("¥", name((5, 4)));
        assert_eq!("HOME CLR", name((8, 0)));
        assert_eq!("カ ナ", name(KANA));
        assert_eq!("Space", name((9, 6)));
        assert_eq!(Some('゜'), character(0xDF));
    }
}
