//! Clickable keyboards of the PC-8001 family and the PC-8801mkII.
//!
//! The position of the keys and their legends follow the key layout chart of パソコンPCシリーズ 8001・6001 ハンドブック
//! (朝日ソノラマ, 1982, pp. 6-7), and a photograph of a PC-8001 (Wikimedia Commons, "PC-8001 keyboard.jpg"), which also
//! gives the colors. Rows are shifted from each other by half a key, a quarter and half a key, like those of a
//! typewriter.
//!
//! The keyboard of the PC-8001mkII has the same legends (PC-8001mkII User's Manual, p. 4-2). The figure of the manual
//! has no = on the - key, which is taken to be an omission. The position of the keys was measured on a photograph
//! (Wikimedia Commons, "NEC PC-8001mkII.png"), after correcting its perspective with the rows and the columns of the
//! keys. It also gives the colors of the case and of the dark keys.
//!
//! The PC-8001mkIISR has the same keys at the same places, as a photograph confirms
//! (<https://akiba-pc.watch.impress.co.jp/docs/column/retrohard/1099025.html>). The legends that differ follow NEC's
//! reference card, and the colors a photograph on the same page
//! (<https://hachibitto.com/jvcc/makers/view_model.php?id=78>), compared with the color of the light keys.
//!
//! The position of the keys, the legends and the colors of the PC-8801mkII keyboard follow two photographs
//! (<https://akiba-pc.watch.impress.co.jp/docs/column/retrohard/1068992.html>). The colors are the average of those of
//! the flat parts on both. An advertisement on the same page shows them on a new one. Another keyboard with the name
//! PC-8801 has the same keys in other colors
//! (<https://akiba-pc.watch.impress.co.jp/docs/column/retrohard/1086591.html>).
//!
//! The graphic character that each key gives with GRPH is what N-BASIC 1.1 puts on the screen for it. On the keyboard
//! of the photograph, these characters are on stickers on the front of the keys. Here, they take the place of the
//! legends while GRPH is down.

use crate::controllers::{Controllers, Joystick};
use crate::keyboard::{Binding, Input, InputHandler, Keyboard, Model, Position, CAPS};
use crate::settings;
use egui::emath::Rot2;
use egui::epaint::TextShape;
use egui::text::{LayoutJob, TextFormat};
use egui::{
    pos2, vec2, Align2, Color32, CornerRadius, FontFamily, FontId, Pos2, Rect, Role, Sense, Shape,
    Stroke, StrokeKind, Ui, Vec2, WidgetInfo,
};
use hacchi::pc8001::Keyboard as Matrix;

/// The width of the keyboard and its height, in keys, with a margin around the keys.
const SIZE: Vec2 = vec2(20.0, 6.5);
/// The strip above the keys on the PC-8801mkII, in key heights.
const PC8801MK2_HEADER: f32 = 1.0;
/// The size of legends as a share of that of a key: the character of the key alone, its other characters, and words,
/// which are all written at the same size.
const CHARACTER_SIZE: f32 = 0.3;
const OTHER_CHARACTER_SIZE: f32 = 0.2;
const WORD_SIZE: f32 = 0.2;
/// Where the characters of a key are written from its center, as shares of its size: the key alone on the left, the
/// one with SHIFT raised next to it, the one with KANA below, and the one with KANA and SHIFT on the right, as on the
/// keys of a PC-8001. Together, they are in the middle of the key.
const CHARACTER_OFFSETS: [Vec2; 4] =
    [vec2(-0.2, -0.12), vec2(0.03, -0.2), vec2(0.04, 0.17), vec2(0.25, -0.1)];

const CASE: Color32 = Color32::from_rgb(72, 66, 62);
const MK2_CASE: Color32 = Color32::from_rgb(94, 81, 57);
const MK2SR_CASE: Color32 = Color32::from_rgb(219, 221, 202);
const PC8801MK2_CASE: Color32 = Color32::from_rgb(225, 226, 222);
const MK2SR_NAMEPLATE: Color32 = Color32::from_rgb(112, 94, 79);
const LIGHT_KEY: Color32 = Color32::from_rgb(204, 200, 182);
const DARK_KEY: Color32 = Color32::from_rgb(138, 136, 114);
const MK2_DARK_KEY: Color32 = Color32::from_rgb(180, 165, 127);
const MK2SR_DARK_KEY: Color32 = Color32::from_rgb(131, 121, 105);
const PC8801MK2_LIGHT_KEY: Color32 = Color32::from_rgb(191, 181, 158);
const PC8801MK2_DARK_KEY: Color32 = Color32::from_rgb(122, 123, 117);
const KEY_OPENING: Color32 = Color32::from_rgb(20, 13, 5);
const PRESSED_KEY: Color32 = Color32::from_rgb(232, 150, 60);
const SELECTED_KEY: Color32 = Color32::from_rgb(110, 170, 230);
/// The opacity of the keys that a joystick cannot press, while its bindings are edited.
const UNAVAILABLE_OPACITY: f32 = 0.35;
const LIT_LAMP: Color32 = Color32::from_rgb(60, 190, 80);
const UNLIT_LAMP: Color32 = Color32::from_rgb(30, 62, 36);
const LIT_N80SR_LAMP: Color32 = Color32::from_rgb(230, 50, 80);
const UNLIT_N80SR_LAMP: Color32 = Color32::from_rgb(62, 22, 26);
const LIGHT_LEGEND: Color32 = Color32::from_rgb(240, 240, 232);
const DARK_LEGEND: Color32 = Color32::from_rgb(40, 38, 36);

/// The keys that are held along with another one, which a click keeps down until the next key is released.
pub const MODIFIERS: [Position; 3] = [Matrix::SHIFT, Matrix::GRAPH, Matrix::CTRL];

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

/// Returns the character that the fonts of the interface have for a character of the PC-8001, if it is a letter, a
/// digit or a sign.
fn character(code: u8) -> Option<char> {
    match code {
        b'\\' => Some('¥'),
        0x21..=0x7E => Some(char::from(code)),
        _ => None,
    }
}

/// What is written on a key, as codes of the character set of the PC-8001.
enum Legend {
    /// The character of the key alone, with SHIFT, with KANA, and with both. Unused ones are spaces.
    Characters([u8; 4]),
    /// One or two words.
    Words(&'static [&'static [u8]]),
    /// The directions of two arrows, one above the other: 0 for up, then clockwise. The upper one is that of the key
    /// with SHIFT.
    Arrows(&'static [u8]),
    /// The outline of a bent arrow, which the RETURN keys of the PC-8001mkIISR and of the PC-8801mkII have, with its
    /// size in keys. The sizes were measured on the photographs.
    Return(Vec2),
}

struct Key {
    /// Bounds in units of one key, relative to the case.
    rect: Rect,
    /// Extra width on the top row of a stepped key.
    overhang: f32,
    is_dark: bool,
    legend: Legend,
    /// The position of the key in the matrix that the machine reads, or [`Matrix::TAB`].
    position: Position,
}

impl Key {
    /// Returns what the key is called, which is its legend where the fonts of the interface can write it.
    fn name(&self) -> String {
        let text =
            |codes: &[u8]| codes.iter().filter_map(|code| character(*code)).collect::<String>();
        match &self.legend {
            _ if self.position == Matrix::KANA => "KANA".to_string(),
            Legend::Characters(codes) => text(&codes[..2]),
            Legend::Words([]) => "Space".to_string(),
            Legend::Words(words) => {
                words.iter().map(|word| text(word)).collect::<Vec<_>>().join(" ")
            }
            Legend::Arrows([direction]) => {
                ["Up", "Right", "Down", "Left"][*direction as usize].into()
            }
            Legend::Arrows([2, _]) => "Up / Down".to_string(),
            Legend::Arrows(_) => "Right / Left".to_string(),
            Legend::Return(_) => "RETURN".to_string(),
        }
    }
}

/// The legend of a key with characters, and its position in the matrix.
type CharacterKey = (&'static [u8; 4], Position);

struct Layout {
    model: Model,
    size: Vec2,
    keys: Vec<Key>,
}

impl Layout {
    fn new(model: Model) -> Self {
        let mut layout = Self { model, size: SIZE, keys: Vec::new() };
        match model {
            Model::Pc8001 | Model::Pc8001Mk2 | Model::Pc8001Mk2Sr => layout.built_in(model),
            Model::Pc8801Mk2 => layout.external(),
        }
        layout
    }

    fn add(&mut self, x: f32, y: f32, width: f32, legend: Legend, position: Position) -> &mut Key {
        let rect = Rect::from_min_size(pos2(x + 0.25, y + 0.25), vec2(width, 1.0));
        let is_dark = !matches!(legend, Legend::Characters(_) | Legend::Words([]));
        self.keys.push(Key { rect, overhang: 0.0, is_dark, legend, position });
        self.keys.last_mut().unwrap()
    }

    fn function_keys(&mut self, start: f32) {
        let function_keys: [&'static [&'static [u8]]; 5] =
            [&[b"f \xA5 1"], &[b"f \xA5 2"], &[b"f \xA5 3"], &[b"f \xA5 4"], &[b"f \xA5 5"]];
        for (index, label) in function_keys.into_iter().enumerate() {
            self.add(start + 2.0 * index as f32, 0.0, 2.0, Legend::Words(label), (9, 1 + index));
        }
    }

    fn characters(&mut self, starts: [f32; 4], top: f32) {
        let has_bar = matches!(self.model, Model::Pc8001Mk2Sr | Model::Pc8801Mk2);
        // The rows of characters, with the legend of each key and its
        // position in the matrix.
        let rows: [&[CharacterKey]; 4] = [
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
                (if has_bar { b"\\|\xB0 " } else { b"\\ \xB0 " }, (5, 4)),
            ],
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
        ];
        for (row, (start, characters)) in starts.into_iter().zip(rows).enumerate() {
            for (index, (legend, position)) in characters.iter().enumerate() {
                self.add(
                    start + index as f32,
                    top + row as f32,
                    1.0,
                    Legend::Characters(**legend),
                    *position,
                );
            }
        }
    }

    // The positions in the matrix come from PC-Techknow 8801mkII, p. 316, fig. 11.
    fn external(&mut self) {
        use Legend::{Arrows, Characters, Return, Words};
        // The four openings in the top row are equally spaced.
        let gap = 0.75;
        let functions = 2.0 + gap;
        let roll = functions + 10.0 + gap;
        let right = roll + 2.0;
        let pad = right + gap;
        self.size = vec2(pad + 4.5, PC8801MK2_HEADER + 7.0);
        self.function_keys(functions);
        self.characters([1.25, 1.75, 2.0, 2.5], 1.5);
        self.add(0.0, 0.0, 1.0, Words(&[b"STOP"]), Matrix::STOP);
        self.add(1.0, 0.0, 1.0, Words(&[b"COPY"]), (10, 4));
        self.add(roll, 0.0, 1.0, Words(&[b"ROLL", b"UP"]), (11, 0));
        self.add(roll + 1.0, 0.0, 1.0, Words(&[b"ROLL", b"DOWN"]), (11, 1));
        self.add(pad, 0.0, 1.0, Arrows(&[0]), (8, 1));
        self.add(pad + 1.0, 0.0, 1.0, Arrows(&[2]), (10, 1));
        self.add(pad + 2.0, 0.0, 1.0, Arrows(&[3]), (10, 2));
        self.add(pad + 3.0, 0.0, 1.0, Arrows(&[1]), (8, 2));
        self.add(0.0, 1.5, 1.25, Words(&[b"ESC"]), (9, 7));
        self.add(14.25, 1.5, right - 14.25, Words(&[b"INS", b"DEL"]), (8, 3));
        self.add(0.0, 2.5, 1.75, Words(&[b"TAB"]), Matrix::TAB);
        let enter = self.add(14.0, 2.5, right - 14.0, Return(vec2(0.51, 0.55)), Matrix::RETURN);
        enter.rect.max.y += 1.0;
        enter.overhang = 0.25;
        self.add(0.0, 3.5, 1.0, Words(&[b"CTRL"]), Matrix::CTRL);
        self.add(1.0, 3.5, 1.0, Words(&[b"CAPS"]), CAPS);
        self.add(0.0, 4.5, 2.5, Words(&[b"SHIFT"]), Matrix::SHIFT);
        self.add(13.5, 4.5, right - 13.5, Words(&[b"SHIFT"]), Matrix::SHIFT);
        self.add(2.5, 5.5, 1.0, Words(&[b"\xB6\xC5"]), Matrix::KANA);
        self.add(3.5, 5.5, 1.0, Words(&[b"GRPH"]), Matrix::GRAPH);
        self.add(4.5, 5.5, 8.0, Words(&[]), (9, 6));
        self.add(pad, 1.5, 1.0, Words(&[b"HOME", b"CLR"]), (8, 0));
        self.add(pad + 1.0, 1.5, 1.0, Words(&[b"HELP"]), (10, 3));
        self.add(pad + 2.0, 1.5, 1.0, Characters(*b"-   "), (10, 5)).is_dark = true;
        self.add(pad + 3.0, 1.5, 1.0, Characters(*b"/   "), (10, 6)).is_dark = true;
        self.keypad(pad, 2.5, true);

        // Leave room above the keys for the raised strip with the name of the machine.
        for key in &mut self.keys {
            key.rect = key.rect.translate(vec2(0.0, PC8801MK2_HEADER));
        }
    }

    fn built_in(&mut self, model: Model) {
        use Legend::{Arrows, Return, Words};
        let is_mk2 = model != Model::Pc8001;
        let is_mk2sr = model == Model::Pc8001Mk2Sr;
        let left = if is_mk2 { 0.375 } else { 0.0 };
        self.function_keys(left + 2.5);
        self.characters([0.5, 1.0, 1.25, 1.75].map(|x| left + x), 1.0);
        let mut add = |x: f32, row: u8, width, legend, position| {
            self.add(left + x, f32::from(row), width, legend, position);
        };
        add(13.5, 1, 1.0, Words(&[b"STOP"]), Matrix::STOP);
        if is_mk2 {
            add(-0.5, 1, 1.0, Words(&[b"ESC"]), (9, 7));
            add(0.0, 2, 1.0, Words(&[b"TAB"]), Matrix::TAB);
            let legend = if is_mk2sr { Return(vec2(0.72, 0.32)) } else { Words(&[b"RETURN"]) };
            add(13.0, 2, 1.75, legend, Matrix::RETURN);
        } else {
            add(0.0, 2, 1.0, Words(&[b"ESC"]), (9, 7));
            add(13.0, 2, 1.5, Words(&[b"RETURN"]), Matrix::RETURN);
        }
        add(0.25, 3, 1.0, Words(&[b"CTRL"]), Matrix::CTRL);
        let kana: &[&[u8]] = if is_mk2sr { &[b"\xB6\xC5"] } else { &[b"\xB6", b"\xC5"] };
        add(13.25, 3, 1.0, Words(kana), Matrix::KANA);
        add(0.0, 4, 1.75, Words(&[b"SHIFT"]), Matrix::SHIFT);
        add(12.75, 4, 1.75, Words(&[b"SHIFT"]), Matrix::SHIFT);
        let (graph, pad) = if is_mk2 { (2.75, 15.25) } else { (2.5, 15.5) };
        add(graph, 5, 1.0, Words(&[b"GRPH"]), Matrix::GRAPH);
        add(graph + 1.0, 5, 8.0, Words(&[]), (9, 6));

        // The numeric keypad.
        add(pad, 1, 1.0, Words(&[b"HOME", b"CLR"]), (8, 0));
        add(pad + 1.0, 1, 1.0, Arrows(&[2, 0]), (8, 1));
        add(pad + 2.0, 1, 1.0, Arrows(&[3, 1]), (8, 2));
        add(pad + 3.0, 1, 1.0, Words(&[b"INS", b"DEL"]), (8, 3));
        self.keypad(left + pad, 2.0, is_mk2sr);
    }

    fn keypad(&mut self, pad: f32, top: f32, dark_operators: bool) {
        use Legend::{Characters, Return, Words};
        let pad_rows: [[(&[u8], Position); 4]; 4] = [
            [(b"7", (0, 7)), (b"8", (1, 0)), (b"9", (1, 1)), (b"*", (1, 2))],
            [(b"4", (0, 4)), (b"5", (0, 5)), (b"6", (0, 6)), (b"+", (1, 3))],
            [(b"1", (0, 1)), (b"2", (0, 2)), (b"3", (0, 3)), (b"=", (1, 4))],
            [(b"0", (0, 0)), (b",", (1, 5)), (b".", (1, 6)), (b"RET", Matrix::RETURN)],
        ];
        for (row, keys) in pad_rows.into_iter().enumerate() {
            for (column, (label, position)) in keys.into_iter().enumerate() {
                let legend = match label {
                    b"RET" if dark_operators => Return(vec2(0.27, 0.25)),
                    b"RET" => Words(&[b"RET"]),
                    _ => Characters([label[0], b' ', b' ', b' ']),
                };
                let key = self.add(pad + column as f32, top + row as f32, 1.0, legend, position);
                if dark_operators && column == 3 {
                    key.is_dark = true;
                }
            }
        }
    }
}

/// A key or a button of the host that the user wants to bind to the selected key, although it stands for another one.
struct PendingBinding {
    input: Input,
    /// The name of the key that it stands for.
    current: String,
}

/// What the keys of a keyboard are bound to: the keys of the host, or the buttons of its controllers, which act as a
/// joystick.
pub enum Bindings<'a> {
    Keyboard(&'a mut Keyboard),
    Controllers(&'a mut Controllers, Joystick),
}

impl Bindings<'_> {
    /// Returns the key of the machine that a key or a button of the host is bound to, if any.
    fn position(&self, input: Input) -> Option<Position> {
        match (self, input) {
            (Self::Keyboard(keyboard), Input::Key(key)) => Some(keyboard.position(key)?.0),
            (Self::Controllers(controllers, _), Input::Button(button)) => {
                controllers.position(button)
            }
            _ => None,
        }
    }

    /// Returns the keys or the buttons that are bound to a key of the machine, and whether each one inverts SHIFT.
    fn inputs(&self, position: Position) -> Vec<(Input, bool)> {
        match self {
            Self::Keyboard(keyboard) => {
                let keys = keyboard.host_keys(position).into_iter();
                keys.map(|(key, is_shifted)| (Input::Key(key), is_shifted)).collect()
            }
            Self::Controllers(controllers, _) => {
                let buttons = controllers.buttons(position).into_iter();
                buttons.map(|button| (Input::Button(button), false)).collect()
            }
        }
    }

    /// Binds a key or a button of the host to a key of the machine, or to none. Keyboards ignore buttons, and
    /// controllers ignore keys.
    fn bind(&mut self, input: Input, binding: Option<Binding>) {
        match (self, input) {
            (Self::Keyboard(keyboard), Input::Key(key)) => keyboard.bind(key, binding),
            (Self::Controllers(controllers, _), Input::Button(button)) => {
                controllers.bindings.insert(button, binding.map(|(position, _)| position));
            }
            _ => {}
        }
    }
}

/// The keyboard that is drawn under the picture, or in the window where its keys are bound to those of the host.
pub struct Keycaps {
    layout: Layout,

    /// The contents of the character generator of the machine, with which the legends are written.
    characters: Vec<u8>,
    /// Pictures of all the characters, in rows of 16, for each number of pixels that a dot was drawn with.
    pictures: std::cell::RefCell<std::collections::HashMap<usize, egui::TextureHandle>>,
    /// The key that the pointer holds down, and the modifiers that a click has left down.
    held: Option<Position>,
    latched: Vec<Position>,
    /// The key whose bindings are being changed.
    selected: Option<Position>,
    /// Whether the machine is powered on, which its lamp shows.
    pub is_powered: bool,
    /// Whether the lamp N80SR-BASIC of the PC-8001mkIISR is lit.
    pub is_n80sr_lamp_lit: bool,
    /// Whether the next key of the host that is bound presses SHIFT along with the selected key.
    is_binding_with_shift: bool,
    pending: Option<PendingBinding>,
}

impl Keycaps {
    /// The height of the keyboard for a width of 1.
    pub const PROPORTIONS: f32 = SIZE.y / SIZE.x;
    pub fn new() -> Self {
        Self {
            layout: Layout::new(Model::default()),
            characters: Vec::new(),
            pictures: Default::default(),
            held: None,
            latched: Vec::new(),
            selected: None,
            is_powered: true,
            is_n80sr_lamp_lit: false,
            is_binding_with_shift: false,
            pending: None,
        }
    }

    pub fn model(&self) -> Model {
        self.layout.model
    }

    /// Shows the keyboard of another model.
    pub fn set_model(&mut self, model: Model) {
        self.layout = Layout::new(model);
        self.deselect();
    }

    /// Ends the change of the bindings of the selected key.
    pub fn deselect(&mut self) {
        (self.selected, self.pending) = (None, None);
    }

    /// Takes the shape of the characters from the character generator of the machine, which has 8 lines of 8 dots
    /// for each of them.
    pub fn set_characters(&mut self, rom: &[u8]) {
        self.characters = rom.to_vec();
        self.pictures.borrow_mut().clear();
    }

    /// Releases all keys, which the user cannot do once the keyboard is hidden.
    pub fn release(&mut self) {
        self.held = None;
        self.latched.clear();
    }

    /// Returns the keys that are pressed on this keyboard.
    pub fn pressed(&self) -> impl Iterator<Item = Position> + '_ {
        self.held.iter().chain(&self.latched).copied()
    }

    /// Draws the keyboard in the available space, and handles clicks on its keys. Keys that the host holds down are
    /// highlighted, or all those that controllers can press. While bindings are edited, a click selects a key instead.
    pub fn show(&mut self, ui: &mut Ui, mut bindings: Bindings, is_editing: bool) {
        let area = ui.available_rect_before_wrap();
        let (case, light_key, dark_key) = match self.layout.model {
            Model::Pc8001 => (CASE, LIGHT_KEY, DARK_KEY),
            Model::Pc8001Mk2 => (MK2_CASE, LIGHT_KEY, MK2_DARK_KEY),
            Model::Pc8001Mk2Sr => (MK2SR_CASE, LIGHT_KEY, MK2SR_DARK_KEY),
            Model::Pc8801Mk2 => (PC8801MK2_CASE, PC8801MK2_LIGHT_KEY, PC8801MK2_DARK_KEY),
        };
        let size = self.layout.size;
        let unit = (area.size() / size).min_elem();
        let area = if self.layout.model == Model::Pc8801Mk2 {
            Rect::from_center_size(area.center(), size * unit)
        } else {
            area
        };
        ui.painter().rect_filled(area, CornerRadius::ZERO, case);

        let origin = pos2(area.center().x - unit * size.x / 2.0, area.top());
        let joystick = match &bindings {
            Bindings::Controllers(_, joystick) => Some(*joystick),
            Bindings::Keyboard(_) => None,
        };
        let is_available =
            |position: Position| joystick.is_none_or(|joystick| joystick.has_key(position));
        let (highlighted, is_graph) = match &bindings {
            Bindings::Keyboard(keyboard) => {
                let pressed = keyboard.positions();
                let graph = &Matrix::GRAPH;
                let is_graph = self.latched.contains(graph) || pressed.contains(graph);
                (pressed, is_graph)
            }
            Bindings::Controllers(controllers, joystick) => {
                let keys = self.layout.keys.iter().map(|key| key.position);
                let is_bound = |position: &Position| {
                    controllers.diagonal(*joystick, *position).is_some()
                        || !controllers.buttons(*position).is_empty()
                };
                (keys.filter(|position| is_available(*position)).filter(is_bound).collect(), false)
            }
        };
        match self.layout.model {
            Model::Pc8001 => draw_badge(ui, origin, unit, self.is_powered),
            Model::Pc8001Mk2 => draw_mk2_badge(ui, origin, unit, self.is_powered),
            Model::Pc8001Mk2Sr => {
                draw_mk2sr_badge(ui, origin, unit, self.is_powered, self.is_n80sr_lamp_lit);
            }
            Model::Pc8801Mk2 => {
                let seam = Stroke::new(unit * 0.035, Color32::from_black_alpha(35));
                ui.painter().hline(area.x_range(), origin.y + unit * PC8801MK2_HEADER, seam);
                draw_name(
                    ui,
                    origin + unit * vec2(17.2, 0.36),
                    unit * 0.86,
                    "PC-8801mkII",
                    0.41,
                    MODEL_FONT,
                    DARK_LEGEND,
                );
            }
        }
        let key_areas = |key: &Key| {
            let rect =
                Rect::from_min_size(origin + unit * key.rect.min.to_vec2(), unit * key.rect.size());
            let top = (key.overhang > 0.0).then(|| {
                let mut top = rect;
                top.min.x -= unit * key.overhang;
                top.max.y = top.min.y + unit;
                top
            });
            (rect, top)
        };
        if matches!(self.layout.model, Model::Pc8001Mk2Sr | Model::Pc8801Mk2) {
            for key in &self.layout.keys {
                let (rect, top) = key_areas(key);
                for area in std::iter::once(rect).chain(top) {
                    ui.painter().rect_filled(area.expand(unit * 0.06), 0.0, KEY_OPENING);
                }
            }
        }

        let mut held = None;
        for (index, key) in self.layout.keys.iter().enumerate() {
            let (rect, top) = key_areas(key);
            let rect = rect.shrink(unit * 0.04);
            let top = top.map(|area| area.shrink(unit * 0.04));
            // A key that only sensed clicks would be released after 0.8 seconds or as soon as the pointer moves.
            let is_available = is_available(key.position);
            let sense = if is_available { Sense::click_and_drag() } else { Sense::hover() };
            let id = ui.scope_id().with(("key", index));
            let mut response = ui.interact(rect, id, sense);
            if let Some(top) = top {
                let side = Rect::from_min_max(top.min, pos2(rect.left(), top.bottom()));
                response = response.union(ui.interact(side, id.with("overhang"), sense));
            }

            if is_editing {
                if response.clicked() {
                    self.selected = (self.selected != Some(key.position)).then_some(key.position);
                    self.pending = None;
                }
            } else if [Matrix::KANA, CAPS].contains(&key.position) {
                if let Bindings::Keyboard(keyboard) = &mut bindings {
                    let is_kana = key.position == Matrix::KANA;
                    keyboard.is_kana_locked ^= is_kana && response.clicked();
                    keyboard.is_caps_locked ^= !is_kana && response.clicked();
                }
            } else if MODIFIERS.contains(&key.position) {
                if response.clicked() {
                    match self.latched.iter().position(|latched| *latched == key.position) {
                        Some(latched) => drop(self.latched.remove(latched)),
                        None => self.latched.push(key.position),
                    }
                }
            } else if response.is_pointer_button_down_on()
                // A tap can begin and end within a frame, in which the key is then pressed.
                || response.clicked() && self.held != Some(key.position)
            {
                held = Some(key.position);
            }

            let is_pressed = held == Some(key.position)
                || self.latched.contains(&key.position)
                || highlighted.contains(&key.position);
            response.widget_info(|| {
                WidgetInfo::selected(Role::Button, is_available, is_pressed, key.name())
            });
            let is_dark = key.is_dark;
            let color = match (self.selected == Some(key.position), is_pressed, is_dark) {
                (true, ..) => SELECTED_KEY,
                (_, true, _) => PRESSED_KEY,
                (_, _, true) => dark_key,
                _ => light_key,
            };
            let opacity = if is_available { 1.0 } else { UNAVAILABLE_OPACITY };
            let color = color.gamma_multiply(opacity);
            ui.painter().rect_filled(rect, unit * 0.12, color);
            if let Some(top) = top {
                ui.painter().rect_filled(top, unit * 0.12, color);
            }
            let legend = if is_dark { LIGHT_LEGEND } else { DARK_LEGEND };
            let legend = legend.gamma_multiply(opacity);
            let graph = GRAPH_CHARACTERS.get(key.position.0).map_or(0, |row| row[key.position.1]);
            if is_graph && graph != 0 {
                self.draw_dots(ui, graph, rect.center(), unit * 0.5, legend);
            } else {
                self.draw_legend(ui, rect, unit, &key.legend, legend);
            }
        }

        // A modifier that was clicked stays down for one key.
        if self.held.is_some() && held != self.held {
            self.latched.clear();
        }
        self.held = held;
    }

    /// Shows the keys or the buttons of the host that stand for the selected key, each with a button to remove it, and
    /// binds the next one that is pressed to it. One that stands for another key is only bound once the user agrees.
    pub fn show_bindings(&mut self, ui: &mut Ui, host: &mut InputHandler, bindings: &mut Bindings) {
        let name =
            |position| self.layout.keys.iter().find(|key| key.position == position).map(Key::name);
        // The keys that are typed in the other windows are for them.
        let has_focus = ui.input(|input| input.focused);
        host.set_capturing(has_focus && self.selected.is_some() && self.pending.is_none());
        let Some(position) = self.selected else {
            ui.label("Click a key to view and edit its bindings.");
            return;
        };
        let binding = Some((position, self.is_binding_with_shift));

        if let Some(pending) = &self.pending {
            let new = name(position).unwrap_or_default();
            let PendingBinding { input, current } = pending;
            ui.label(format!("{input} is bound to {current}. Rebind it to {new}?"));
            let (mut is_accepted, mut is_refused) = (false, false);
            ui.horizontal(|ui| {
                is_accepted = ui.button("Yes").clicked();
                is_refused = ui.button("No").clicked();
            });
            if is_accepted {
                bindings.bind(*input, binding);
            }
            if is_accepted || is_refused {
                self.pending = None;
            }
            return;
        }

        let has_controllers = matches!(bindings, Bindings::Controllers(..));
        if let Some(input) = host.take_captured() {
            match bindings.position(input).filter(|other| *other != position) {
                Some(other) => {
                    let current = name(other).unwrap_or_default();
                    self.pending = Some(PendingBinding { input, current });
                }
                None => bindings.bind(input, binding),
            }
        }

        ui.horizontal_wrapped(|ui| {
            ui.strong(name(position).unwrap_or_default());
            for (input, is_shifted) in bindings.inputs(position) {
                let shift = if is_shifted { " (SHIFT inverted)" } else { "" };
                if ui.button(format!("{input}{shift}  \u{d7}")).clicked() {
                    bindings.bind(input, None);
                }
            }
            if let Bindings::Controllers(controllers, joystick) = bindings {
                if let Some(diagonal) = controllers.diagonal(*joystick, position) {
                    ui.label(diagonal);
                }
            }
        });
        if has_controllers {
            ui.label("Press a controller button to bind it.");
        } else {
            ui.horizontal(|ui| {
                // The checkbox would move if it came after the text.
                ui.checkbox(&mut self.is_binding_with_shift, "Invert SHIFT state");
                ui.label("Press a key to bind it.");
            });
        }
    }

    /// Returns a picture of all the characters, in which each dot has the given number of pixels. Every character
    /// has an empty pixel on each side, so that its neighbors do not show through.
    fn picture(&self, ctx: &egui::Context, scale: usize) -> egui::TextureHandle {
        let mut pictures = self.pictures.borrow_mut();
        let picture = pictures.entry(scale).or_insert_with(|| {
            let cell = 8 * scale + 2;
            let mut image = egui::ColorImage::filled([16 * cell; 2], Color32::TRANSPARENT);
            for (index, line) in self.characters.iter().enumerate().take(256 * 8) {
                let (code, y) = (index / 8, index % 8);
                let corner = (code % 16 * cell + 1, code / 16 * cell + 1 + y * scale);
                for x in (0..8).filter(|x| line << x & 0x80 != 0) {
                    for pixel in 0..scale * scale {
                        let position =
                            (corner.0 + x * scale + pixel % scale, corner.1 + pixel / scale);
                        image[position] = Color32::WHITE;
                    }
                }
            }
            ctx.load_texture(format!("characters {scale}"), image, egui::TextureOptions::LINEAR)
        });
        picture.clone()
    }

    /// Draws a character with the dots that it has on the machine, at any size.
    ///
    /// The character comes from a picture whose dots have a whole number of pixels, the smallest one that is not
    /// smaller than the character is drawn. It is exact when the size is a multiple of 8 pixels, and its dots are
    /// blended evenly in between.
    fn draw_dots(&self, ui: &Ui, code: u8, center: egui::Pos2, size: f32, color: Color32) {
        /// The largest number of pixels per dot of a picture.
        const MAX_SCALE: usize = 8;

        let pixels_per_point = ui.ctx().pixels_per_point();
        let scale = ((size * pixels_per_point / 8.0 - 0.01).ceil() as usize).clamp(1, MAX_SCALE);
        let picture = self.picture(ui.ctx(), scale);
        let cell = (8 * scale + 2) as f32;
        let corner = pos2(f32::from(code % 16), f32::from(code / 16)) * cell + Vec2::splat(1.0);
        let uv = Rect::from_min_size(corner, Vec2::splat(cell - 2.0)) / (16.0 * cell);

        // The character begins on a pixel of the host.
        let corner = center - Vec2::splat(size / 2.0);
        let corner = (corner.to_vec2() * pixels_per_point).round() / pixels_per_point;
        let dots = Rect::from_min_size(corner.to_pos2(), Vec2::splat(size));
        ui.painter().image(picture.id(), dots, uv, color);
    }

    /// Returns the columns of a character that have dots, as the first one and their number. A blank is 3 columns
    /// wide.
    fn columns(&self, code: u8) -> (usize, usize) {
        let lines = self.characters.get(usize::from(code) * 8..usize::from(code) * 8 + 8);
        let dots = lines.map_or(0, |lines| lines.iter().fold(0, |dots, line| dots | line));
        if dots == 0 {
            return (0, 3);
        }
        let first = dots.leading_zeros() as usize;
        (first, 8 - dots.trailing_zeros() as usize - first)
    }

    /// Returns the width of a word in dots, with one empty column between its characters.
    fn word_width(&self, word: &[u8]) -> usize {
        word.iter().map(|code| self.columns(*code).1 + 1).sum::<usize>().saturating_sub(1)
    }

    /// Writes characters around a point, at about the given size, with one empty column of dots between them.
    fn draw_text(&self, ui: &Ui, codes: &[u8], center: egui::Pos2, size: f32, color: Color32) {
        let dot = size / 8.0;
        let mut x = center.x - self.word_width(codes) as f32 * dot / 2.0;
        for code in codes {
            let (first, width) = self.columns(*code);
            // The character is drawn so that its first column with dots is at the current position.
            let character_center = pos2(x + (4.0 - first as f32) * dot, center.y);
            self.draw_dots(ui, *code, character_center, size, color);
            x += (width + 1) as f32 * dot;
        }
    }

    /// Returns the size at which words are written on keys of the given size. It is the same for all of them, and
    /// small enough for the longest word to stay clear of the edges of its key.
    fn word_size(&self, unit: f32) -> f32 {
        /// The share of the width of a key that its legend can take up.
        const WIDTH: f32 = 0.84;

        let longest =
            |words: &[&[u8]]| words.iter().map(|word| self.word_width(word)).max().unwrap_or(0);
        let sizes = self.layout.keys.iter().filter_map(|key| match &key.legend {
            Legend::Words(words) if longest(words) > 0 => {
                Some(key.rect.width() * unit * WIDTH * 8.0 / longest(words) as f32)
            }
            _ => None,
        });
        (unit * WORD_SIZE).min(sizes.fold(f32::INFINITY, f32::min))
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
                let size = self.word_size(unit);
                for (line, word) in words.iter().enumerate() {
                    let offset = (line as f32 - (words.len() as f32 - 1.0) / 2.0) * size * 1.15;
                    self.draw_text(ui, word, center + vec2(0.0, offset), size, color);
                }
            }
            Legend::Arrows(directions) => {
                let size = unit * CHARACTER_SIZE;
                for (line, direction) in directions.iter().enumerate() {
                    let center = center
                        + vec2(
                            0.0,
                            (line as f32 - (directions.len() - 1) as f32 / 2.0) * size * 1.1,
                        );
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
            Legend::Return(size) => {
                // The head is twice as wide as the shaft. The outer corner is cut, as it is round on the keys.
                let (shaft, cut) = (0.3 * size.y, 0.15 * size.y);
                let outline = [
                    vec2(size.x, 0.0),
                    vec2(size.x, size.y - shaft / 2.0 - cut),
                    vec2(size.x - cut, size.y - shaft / 2.0),
                    vec2(shaft, size.y - shaft / 2.0),
                    vec2(shaft, size.y),
                    vec2(0.0, size.y - shaft),
                    vec2(shaft, size.y - 2.0 * shaft),
                    vec2(shaft, size.y - 1.5 * shaft),
                    vec2(size.x - shaft, size.y - 1.5 * shaft),
                    vec2(size.x - shaft, 0.0),
                ];
                let points = outline.map(|point| center + unit * (point - *size / 2.0)).to_vec();
                let stroke = Stroke::new(unit * 0.03, color);
                ui.painter().add(Shape::closed_line(points, stroke));
            }
        }
    }
}

/// The names of the fonts of the badge: one for the name of the maker, one for the kind of machine, and one for its
/// model.
const LOGO_FONT: &str = "badge logo";
const KIND_FONT: &str = "badge kind";
const MODEL_FONT: &str = "badge model";
/// Where fonts that look like those of the badge are on Windows, macOS and Linux: a heavy slanted serif for the name
/// of the maker, a sans serif for the kind of machine, and a bold one for its model.
const LOGO_FONT_PATHS: [&str; 5] = [
    "C:/Windows/Fonts/BOOKOSBI.TTF",
    "C:/Windows/Fonts/timesbi.ttf",
    "C:/Windows/Fonts/georgiaz.ttf",
    "/System/Library/Fonts/Supplemental/Times New Roman Bold Italic.ttf",
    "/usr/share/fonts/truetype/liberation/LiberationSerif-BoldItalic.ttf",
];
const KIND_FONT_PATHS: [&str; 3] = [
    "C:/Windows/Fonts/arial.ttf",
    "/System/Library/Fonts/Supplemental/Arial.ttf",
    "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
];
const MODEL_FONT_PATHS: [&str; 3] = [
    "C:/Windows/Fonts/arialbd.ttf",
    "/System/Library/Fonts/Supplemental/Arial Bold.ttf",
    "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf",
];

/// Adds the fonts of the badge to those of the interface. The default font stands for those that the host lacks.
pub fn load_badge_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let defaults = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    let badge_fonts = [
        (LOGO_FONT, &LOGO_FONT_PATHS[..]),
        (KIND_FONT, &KIND_FONT_PATHS[..]),
        (MODEL_FONT, &MODEL_FONT_PATHS[..]),
    ];
    for (name, paths) in badge_fonts {
        let mut names = defaults.clone();
        if let Some(font) = paths.iter().find_map(|path| std::fs::read(path).ok()) {
            let font = std::sync::Arc::new(egui::FontData::from_owned(font));
            fonts.font_data.insert(name.to_string(), font);
            names.insert(0, name.to_string());
        }
        fonts.families.insert(FontFamily::Name(name.into()), names);
    }
    ctx.set_fonts(fonts);
}

/// Draws the badge of the machine and its power lamp at the top right of the keyboard. Their place and their
/// proportions are those of the photograph: the badge begins above the STOP key, and ends a little past the middle of
/// the key with the left and right arrows.
fn draw_badge(ui: &Ui, origin: egui::Pos2, unit: f32, is_powered: bool) {
    let badge = Rect::from_min_size(origin + unit * vec2(13.85, 0.2), unit * vec2(4.5, 0.78));
    let (white, height) = (Color32::WHITE, badge.height());
    let painter = ui.painter();
    painter.rect_filled(badge, 0.0, Color32::BLACK);
    // A thin line runs inside the edge of the plate, and separates the two names.
    let line = Stroke::new(height * 0.035, white);
    let frame = badge.shrink(height * 0.07);
    painter.rect_stroke(frame, 0.0, line, StrokeKind::Middle);
    let divider = badge.left() + badge.width() * 0.43;
    painter.vline(divider, frame.y_range(), line);

    let logo = pos2((frame.left() + divider) / 2.0, badge.center().y);
    let font = FontId::new(height * 0.74, FontFamily::Name(LOGO_FONT.into()));
    painter.text(logo, Align2::CENTER_CENTER, "NEC", font, white);

    // The upper line is written small, with its letters spread over the width between the divider and the frame.
    let margin = height * 0.1;
    let (left, right) = (divider + margin, frame.right() - margin);
    let kind = "Personal Computer";
    let layout = |spacing: f32| {
        let format = egui::TextFormat {
            font_id: FontId::new(height * 0.31, FontFamily::Name(KIND_FONT.into())),
            extra_letter_spacing: spacing,
            color: white,
            ..Default::default()
        };
        painter.layout_job(egui::text::LayoutJob::single_section(kind.to_string(), format))
    };
    let spacing = (right - left - layout(0.0).size().x) / (kind.len() - 1) as f32;
    let upper = layout(spacing.max(0.0));
    painter.galley(pos2(left, badge.center().y + height * 0.03 - upper.size().y), upper, white);

    // The lower line is larger and bold. Its dash is a short bar, which is drawn between the two parts.
    let font = FontId::new(height * 0.37, FontFamily::Name(MODEL_FONT.into()));
    let top = badge.center().y + height * 0.01;
    let letters = painter.text(pos2(left, top), Align2::LEFT_TOP, "PC", font.clone(), white);
    let dash = Rect::from_min_size(
        pos2(letters.right() + height * 0.035, letters.center().y - height * 0.005),
        height * vec2(0.075, 0.05),
    );
    painter.rect_filled(dash, 0.0, white);
    painter.text(pos2(dash.right() + height * 0.035, top), Align2::LEFT_TOP, "8001", font, white);

    // The power lamp is above the last column of the numeric keypad, in a rim that is about half as wide as a key.
    // It is lit while the machine is powered on.
    let lamp = origin + unit * vec2(19.25, 0.59);
    painter.circle_filled(lamp, unit * 0.26, Color32::from_rgb(20, 40, 20));
    painter.circle_filled(lamp, unit * 0.17, if is_powered { LIT_LAMP } else { UNLIT_LAMP });
}

/// The divider between NEC and the model name starts at `line`. All dimensions are in units of `scale`.
fn draw_name(
    ui: &Ui,
    line: Pos2,
    scale: f32,
    model: &str,
    size: f32,
    subtitle_font: &str,
    color: Color32,
) {
    let painter = ui.painter();
    let write = |anchor: Align2, offset: Vec2, size: f32, font: &str, text: &str| {
        let font = FontId::new(scale * size, FontFamily::Name(font.into()));
        painter.text(line + scale * offset, anchor, text, font, color);
    };
    // The letters NEC are placed by their right edge, as their width depends on the font.
    write(Align2::RIGHT_CENTER, vec2(-0.13, 0.13), 0.34, LOGO_FONT, "NEC");
    let stroke = Stroke::new(scale * 0.03, color);
    painter.vline(line.x, line.y..=line.y + scale * 0.57, stroke);
    write(Align2::LEFT_CENTER, vec2(0.06, 0.19), size, MODEL_FONT, model);
    write(Align2::LEFT_CENTER, vec2(0.06, 0.48), 0.16, subtitle_font, "PERSONAL COMPUTER");
}

/// Draws the name of the PC-8001mkII and its power lamp above the numeric keypad. On the machine, the name is higher,
/// on a part of the case that is not drawn here. The lamp is a thin one next to the word POWER. The photograph shows
/// it turned off, but others show that it has the color of that of the PC-8001.
fn draw_mk2_badge(ui: &Ui, origin: Pos2, unit: f32, is_powered: bool) {
    draw_name(
        ui,
        origin + unit * vec2(16.9, 0.12),
        unit,
        &settings::Model::Pc8001Mk2.to_string(),
        0.44,
        KIND_FONT,
        Color32::WHITE,
    );
    let painter = ui.painter();
    let lamp = origin + unit * vec2(18.72, 0.88);
    let color = if is_powered { LIT_LAMP } else { UNLIT_LAMP };
    painter.rect_filled(Rect::from_center_size(lamp, unit * vec2(0.3, 0.08)), 0.0, color);
    let font = FontId::new(unit * 0.17, FontFamily::Name(KIND_FONT.into()));
    let label = lamp + unit * vec2(0.31, 0.0);
    painter.text(label, Align2::LEFT_CENTER, "POWER", font, Color32::WHITE);
}

/// Draws the name of the PC-8001mkIISR on the left, and its two lamps above the numeric keypad, with labels that go up
/// at 50 degrees. The places, the sizes and this angle come from two photographs on the page of NEC's reference card,
/// whose perspective was corrected with the openings of the case. On the machine, the name is larger and above the
/// function keys, on a dark part of the case that is not drawn here, and the lamps are 0.35 key widths higher.
fn draw_mk2sr_badge(ui: &Ui, origin: Pos2, unit: f32, is_powered: bool, is_n80sr_lamp_lit: bool) {
    let painter = ui.painter();
    let corner = origin + unit * vec2(0.065, 0.19);
    let nameplate = Rect::from_min_size(corner, unit * vec2(2.9, 0.51));
    painter.rect_filled(nameplate, 0.0, MK2SR_NAMEPLATE);
    draw_name(
        ui,
        corner + unit * vec2(0.725, 0.05),
        unit * 0.73,
        &settings::Model::Pc8001Mk2Sr.to_string(),
        0.38,
        KIND_FONT,
        Color32::WHITE,
    );

    let power_color = if is_powered { LIT_LAMP } else { UNLIT_LAMP };
    let n80sr_color = if is_n80sr_lamp_lit { LIT_N80SR_LAMP } else { UNLIT_N80SR_LAMP };
    // The horizontal position of each lamp, its color, and the parts of its label with their sizes.
    let lamps = [
        (18.15, power_color, &[("POWER", 0.17)][..]),
        (19.02, n80sr_color, &[("N", 0.17), ("80SR", 0.1), ("-BASIC", 0.17)]),
    ];
    let rotation = Rot2::from_angle(-50f32.to_radians());
    for (x, color, parts) in lamps {
        let lamp = origin + unit * vec2(x, 0.99);
        painter.circle_filled(lamp, unit * 0.1, color);
        let mut label = LayoutJob::default();
        for &(text, size) in parts {
            let font = FontId::new(unit * size, FontFamily::Name(KIND_FONT.into()));
            label.append(text, 0.0, TextFormat::simple(font, DARK_LEGEND));
        }
        let label = painter.layout_job(label);
        let corner = lamp + rotation * vec2(unit * 0.26, unit * 0.03 - label.size().y / 2.0);
        painter.add(TextShape::new(corner, label, DARK_LEGEND).with_angle(rotation.angle()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::kittest::Queryable;
    use egui_kittest::Harness;

    /// Both SHIFT keys and both RETURN keys share a position. Every other contact occurs once.
    #[test]
    fn layout() {
        for (model, count) in [
            (Model::Pc8001, 80),
            (Model::Pc8001Mk2, 81),
            (Model::Pc8001Mk2Sr, 81),
            (Model::Pc8801Mk2, 90),
        ] {
            let layout = Layout::new(model);
            assert_eq!(layout.keys.len(), count + 2);
            for n in 0..count {
                let position = (n / 8, n % 8);
                let copies = if matches!(position, Matrix::SHIFT | Matrix::RETURN) { 2 } else { 1 };
                assert_eq!(
                    layout.keys.iter().filter(|key| key.position == position).count(),
                    copies,
                    "{model:?} {position:?}"
                );
            }
            let case = Rect::from_min_size(Pos2::ZERO, layout.size);
            for (i, key) in layout.keys.iter().enumerate() {
                assert!(case.contains_rect(key.rect));
                for other in &layout.keys[i + 1..] {
                    assert!(
                        !key.rect.intersect(other.rect).is_positive(),
                        "{model:?} {:?} and {:?}",
                        key.position,
                        other.position
                    );
                }
            }
        }
    }

    /// Keys are named after their legends.
    #[test]
    fn names() {
        for (model, yen, up) in [
            (Model::Pc8001, "¥", "Up / Down"),
            (Model::Pc8001Mk2Sr, "¥|", "Up / Down"),
            (Model::Pc8801Mk2, "¥|", "Up"),
        ] {
            let keys = Layout::new(model).keys;
            let name = |position| keys.iter().find(|key| key.position == position).unwrap().name();
            assert_eq!("STOP", name(Matrix::STOP));
            assert_eq!("RETURN", name(Matrix::RETURN));
            assert_eq!("1!", name((6, 1)));
            assert_eq!(yen, name((5, 4)));
            assert_eq!("HOME CLR", name((8, 0)));
            assert_eq!("KANA", name(Matrix::KANA));
            assert_eq!(up, name((8, 1)));
            assert_eq!("Space", name((9, 6)));
        }
    }

    /// A key stays pressed for as long as the button is held on it, and then releases the modifiers. A tap within one
    /// frame presses it as well.
    #[test]
    fn held_keys() {
        const A: Position = (2, 1);
        let builder = Harness::builder().with_context_setup(load_badge_fonts);
        let mut window = builder.with_size(40.0 * SIZE).build_ui_state(
            |ui, (keycaps, keyboard): &mut (Keycaps, _)| {
                keycaps.show(ui, Bindings::Keyboard(keyboard), false);
            },
            (Keycaps::new(), Keyboard::default()),
        );
        let pressed =
            |window: &Harness<(Keycaps, _)>| -> Vec<_> { window.state().0.pressed().collect() };
        window.query_all_by_label("SHIFT").next().unwrap().click();
        window.run_steps(2);
        assert_eq!(vec![Matrix::SHIFT], pressed(&window));

        let key = window.get_by_label("A").rect().center();
        window.hover_at(key);
        window.drag_at(key);
        // Each step lasts a quarter of a second.
        window.run_steps(8);
        assert_eq!(vec![A, Matrix::SHIFT], pressed(&window));
        window.drop_at(key);
        window.run_steps(1);
        assert!(pressed(&window).is_empty());

        let button = |pressed| egui::Event::PointerButton {
            pos: key,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        window.input_mut().events.extend([button(true), button(false)]);
        window.run_steps(1);
        assert_eq!(vec![A], pressed(&window));
        window.run_steps(1);
        assert!(pressed(&window).is_empty());
    }
}
