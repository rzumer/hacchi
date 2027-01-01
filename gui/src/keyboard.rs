//! The correspondence between the keyboard of the host and that of the machine.

use crate::controllers::BUTTONS;
use crate::keycaps::MODIFIERS;
use crate::settings;
use gilrs::Button;
use hacchi::pc8001::Keyboard as Matrix;
use std::collections::BTreeMap;
use std::fmt;
use winit::event::{ElementState, WindowEvent};
use winit::keyboard::{KeyCode, PhysicalKey};

/// The physical keyboard, including its legends and case.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Model {
    #[default]
    Pc8001,
    Pc8001Mk2,
    Pc8001Mk2Sr,
    Pc8801Mk2,
}

impl From<settings::Model> for Model {
    fn from(model: settings::Model) -> Self {
        match model {
            settings::Model::Pc8001 => Self::Pc8001,
            settings::Model::Pc8001Mk2 => Self::Pc8001Mk2,
            settings::Model::Pc8001Mk2Sr => Self::Pc8001Mk2Sr,
        }
    }
}

impl Model {
    fn has_key(self, position: Position) -> bool {
        match position {
            (0..=9, 0..=7) => true,
            Matrix::TAB => self != Self::Pc8001,
            (10, 1..=7) | (11, 0..=1) => self == Self::Pc8801Mk2,
            _ => false,
        }
    }
}

/// A position in the keyboard matrix, which is a row followed by a column (schematic, p. 1), or that of
/// [`Matrix::TAB`]. The external keyboard also has rows 0A and 0B.
pub type Position = (usize, usize);
/// A key of the PC-8001 that a key of the host stands for, and whether it presses SHIFT along with it.
pub type Binding = (Position, bool);

/// What can be bound to a key of the machine: a key of the host or a button of its controllers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Input {
    Key(KeyCode),
    Button(Button),
}

impl fmt::Display for Input {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::Key(key) => {
                f.write_str(&format!("{key:?}").replace("Key", "").replace("Digit", ""))
            }
            Self::Button(button) => {
                let button = BUTTONS.iter().find(|(other, ..)| other == button);
                f.write_str(button.map_or("", |(_, name, _)| name))
            }
        }
    }
}

/// The key of the PC-8001 that each key of the host stands for unless the user decides otherwise, and whether it has to
/// be combined with SHIFT.
///
/// Keys are matched by position rather than by character. The layout is almost the same as that of modern Japanese
/// keyboards, so the keys that others do not have are replaced with the ones that are closest to them.
#[rustfmt::skip]
const DEFAULT_BINDINGS: &[(KeyCode, Position, bool)] = {
    use KeyCode::*;
    &[
        (Numpad0, (0, 0), false),
        (Numpad1, (0, 1), false),
        (Numpad2, (0, 2), false),
        (Numpad3, (0, 3), false),
        (Numpad4, (0, 4), false),
        (Numpad5, (0, 5), false),
        (Numpad6, (0, 6), false),
        (Numpad7, (0, 7), false),
        (Numpad8, (1, 0), false),
        (Numpad9, (1, 1), false),
        (NumpadMultiply, (1, 2), false),
        (NumpadAdd, (1, 3), false),
        (NumpadEqual, (1, 4), false),
        (NumpadComma, (1, 5), false),
        (NumpadDecimal, (1, 6), false),
        (Enter, Matrix::RETURN, false),
        (NumpadEnter, Matrix::RETURN, false),

        (BracketLeft, (2, 0), false), // @
        (KeyA, (2, 1), false),
        (KeyB, (2, 2), false),
        (KeyC, (2, 3), false),
        (KeyD, (2, 4), false),
        (KeyE, (2, 5), false),
        (KeyF, (2, 6), false),
        (KeyG, (2, 7), false),
        (KeyH, (3, 0), false),
        (KeyI, (3, 1), false),
        (KeyJ, (3, 2), false),
        (KeyK, (3, 3), false),
        (KeyL, (3, 4), false),
        (KeyM, (3, 5), false),
        (KeyN, (3, 6), false),
        (KeyO, (3, 7), false),
        (KeyP, (4, 0), false),
        (KeyQ, (4, 1), false),
        (KeyR, (4, 2), false),
        (KeyS, (4, 3), false),
        (KeyT, (4, 4), false),
        (KeyU, (4, 5), false),
        (KeyV, (4, 6), false),
        (KeyW, (4, 7), false),
        (KeyX, (5, 0), false),
        (KeyY, (5, 1), false),
        (KeyZ, (5, 2), false),
        (BracketRight, (5, 3), false), // [
        (IntlYen, (5, 4), false), // ¥
        (Backquote, (5, 4), false), // ¥
        (Backslash, (5, 5), false), // ]
        (Equal, (5, 6), false), // ^
        (Minus, (5, 7), false), // -

        (Digit0, (6, 0), false),
        (Digit1, (6, 1), false),
        (Digit2, (6, 2), false),
        (Digit3, (6, 3), false),
        (Digit4, (6, 4), false),
        (Digit5, (6, 5), false),
        (Digit6, (6, 6), false),
        (Digit7, (6, 7), false),
        (Digit8, (7, 0), false),
        (Digit9, (7, 1), false),
        (Quote, (7, 2), false), // :
        (Semicolon, (7, 3), false),
        (Comma, (7, 4), false),
        (Period, (7, 5), false),
        (Slash, (7, 6), false),
        (IntlRo, (7, 7), false), // _
        (IntlBackslash, (7, 7), false), // _

        (Home, (8, 0), true), // HOME, which is CLR with SHIFT
        (ArrowUp, (8, 1), false),
        (ArrowRight, (8, 2), false),
        (Backspace, (8, 3), false), // INS DEL
        (Delete, (8, 3), false), // INS DEL
        (AltLeft, Matrix::GRAPH, false),
        (AltRight, Matrix::GRAPH, false),
        (ShiftLeft, Matrix::SHIFT, false),
        (ShiftRight, Matrix::SHIFT, false),
        (ControlLeft, Matrix::CTRL, false),
        (ControlRight, Matrix::CTRL, false),

        (End, Matrix::STOP, false),
        (Pause, Matrix::STOP, false),
        (F1, (9, 1), false),
        (F2, (9, 2), false),
        (F3, (9, 3), false),
        (F4, (9, 4), false),
        (F5, (9, 5), false),
        (Space, (9, 6), false),
        (Escape, (9, 7), false),
        (Tab, Matrix::TAB, false),

        // The KANA key stays down until it is pressed again, like Caps Lock. winit reports neither key on macOS, so
        // KANA is in the menu and on the drawn keyboard there, unless the user binds another key to it.
        (KanaMode, Matrix::KANA, false),

        // Some keys have two functions on the PC-8001, one of which requires SHIFT.
        (Insert, (8, 3), true),
        (F6, (9, 1), true),
        (F7, (9, 2), true),
        (F8, (9, 3), true),
        (F9, (9, 4), true),
        (F10, (9, 5), true),
    ]
};

const BUILT_IN_BINDINGS: &[(KeyCode, Position, bool)] = {
    use KeyCode::*;
    &[
        (NumpadSubtract, (5, 7), false),
        (NumpadDivide, (7, 6), false),
        (CapsLock, Matrix::KANA, false),
        (ArrowDown, (8, 1), true),
        (ArrowLeft, (8, 2), true),
    ]
};

/// Extra contacts of the PC-8801mkII keyboard. PC-Techknow 8801mkII, fig. 11, p. 316.
/// TAB already has position (10, 0) in the default bindings.
const EXTERNAL_BINDINGS: &[(KeyCode, Position, bool)] = {
    use KeyCode::*;
    &[
        (ArrowDown, (10, 1), false),
        (ArrowLeft, (10, 2), false),
        (Help, (10, 3), false),
        (F12, (10, 3), false),
        (Copy, (10, 4), false),
        (PrintScreen, (10, 4), false),
        (NumpadSubtract, (10, 5), false),
        (NumpadDivide, (10, 6), false),
        (CapsLock, CAPS, false),
        (PageUp, (11, 0), false),
        (PageDown, (11, 1), false),
    ]
};
pub const CAPS: Position = (10, 7);

/// Routes host events to the machine or captures a key or controller button for the layout editor.
#[derive(Default)]
pub struct InputHandler {
    /// Whether the machine gets the keys that are pressed, as opposed to the interface. A key that it already has stays
    /// pressed until it is released.
    pub is_connected: bool,
    /// Whether the next key or button that is pressed is kept for the interface, which is how the user chooses what to
    /// bind. [`Self::set_capturing`] changes it.
    pub is_capturing: bool,
    captured: Option<Input>,
}

impl InputHandler {
    /// Keeps the next key or button that is pressed for [`Self::take_captured`], or stops doing so.
    pub fn set_capturing(&mut self, is_capturing: bool) {
        self.is_capturing = is_capturing;
        if !is_capturing {
            self.captured = None;
        }
    }

    /// Removes and returns the key or the button that was pressed since [`Self::set_capturing`], if any.
    pub fn take_captured(&mut self) -> Option<Input> {
        self.captured.take()
    }

    /// Processes an event, and returns whether it was intended for the machine.
    pub fn process_event(&mut self, event: &WindowEvent, keyboard: &mut Keyboard) -> bool {
        match event {
            WindowEvent::KeyboardInput { event, .. } => {
                let PhysicalKey::Code(key) = event.physical_key else { return false };
                let is_pressed = event.state == ElementState::Pressed;
                if self.is_capturing {
                    if !is_pressed {
                        keyboard.set_key(key, false);
                    }
                    return self.capture(Input::Key(key), is_pressed && !event.repeat);
                }
                if is_pressed && !self.is_connected {
                    return false;
                }
                // The machine repeats keys. In particular a host repeat must not press a key on a new keyboard.
                if event.repeat {
                    return keyboard.position(key).is_some();
                }
                keyboard.set_key(key, is_pressed) && self.is_connected
            }
            // The release of keys is not notified without the focus.
            WindowEvent::Focused(false) => {
                self.is_connected = false;
                keyboard.release();
                false
            }
            _ => false,
        }
    }

    /// Keeps a key or a button if it is pressed, and returns whether it can be bound.
    pub fn capture(&mut self, input: Input, is_pressed: bool) -> bool {
        use KeyCode::{Meta, SuperLeft, SuperRight, F11};
        // The host keeps some keys for itself, such as the one that opens its menu. F11 is the only way out of full
        // screen, where the menu is hidden.
        if matches!(input, Input::Key(SuperLeft | SuperRight | Meta | F11)) {
            return false;
        }
        if is_pressed {
            self.captured = Some(input);
        }
        true
    }
}

/// Host bindings and key state for one emulated keyboard.
#[derive(Default)]
pub struct Keyboard {
    pub model: Model,
    pub is_kana_locked: bool,
    pub is_caps_locked: bool,
    pressed: Vec<(KeyCode, Binding)>,
    /// The keys that the machine had pressed during its last frame, and the keys of the host that pressed them.
    last_positions: Vec<Position>,
    last_keys: Vec<(KeyCode, Binding)>,
    bindings: BTreeMap<KeyCode, Option<Binding>>,
}

impl Keyboard {
    pub fn new(model: Model) -> Self {
        Self { model, ..Default::default() }
    }

    /// Release momentary contacts without changing the mechanical locks.
    pub fn release(&mut self) {
        self.pressed.clear();
    }

    fn defaults(&self) -> impl Iterator<Item = (KeyCode, Position, bool)> {
        let specific =
            if self.model == Model::Pc8801Mk2 { EXTERNAL_BINDINGS } else { BUILT_IN_BINDINGS };
        specific.iter().chain(DEFAULT_BINDINGS).copied()
    }

    fn default_binding(&self, key: KeyCode) -> Option<Binding> {
        self.defaults()
            .find(|&(host, ..)| host == key)
            .map(|(_, position, shift)| (position, shift))
    }

    /// A binding to None suppresses a default. Custom keys follow the remaining defaults in the editor.
    fn effective_bindings(&self) -> impl Iterator<Item = (KeyCode, Binding)> + '_ {
        let defaults = self
            .defaults()
            .filter(|(key, ..)| !self.bindings.contains_key(key))
            .map(|(key, position, shift)| (key, (position, shift)));
        let custom = self.bindings.iter().filter_map(|(&key, &binding)| Some((key, binding?)));
        defaults.chain(custom).filter(|(_, (position, _))| self.model.has_key(*position))
    }

    pub fn position(&self, key: KeyCode) -> Option<Binding> {
        self.effective_bindings().find(|&(host, _)| host == key).map(|(_, binding)| binding)
    }

    pub fn host_keys(&self, position: Position) -> Vec<(KeyCode, bool)> {
        self.effective_bindings()
            .filter_map(|(key, (other, shift))| (other == position).then_some((key, shift)))
            .collect()
    }

    /// Binds a key of the host to a key of the PC-8001, or to none.
    pub fn bind(&mut self, key: KeyCode, binding: Option<Binding>) {
        if binding == self.default_binding(key) {
            self.bindings.remove(&key);
        } else {
            self.bindings.insert(key, binding);
        }
        self.pressed.retain(|(pressed, _)| *pressed != key);
    }

    /// Returns the bindings that differ from the default ones.
    pub fn bindings(&self) -> Vec<(KeyCode, Option<Binding>)> {
        self.bindings.iter().map(|(key, binding)| (*key, *binding)).collect()
    }

    /// Replaces the bindings that differ from the default ones.
    pub fn set_bindings(&mut self, bindings: impl IntoIterator<Item = (KeyCode, Option<Binding>)>) {
        self.bindings = bindings.into_iter().collect();
        self.pressed.clear();
    }

    /// Presses or releases a key, and returns whether the machine has a corresponding one.
    pub fn set_key(&mut self, key: KeyCode, is_pressed: bool) -> bool {
        self.pressed.retain(|(pressed, _)| *pressed != key);
        let Some(binding @ (position, _)) = self.position(key) else { return false };
        match position {
            CAPS => self.is_caps_locked ^= is_pressed,
            Matrix::KANA => self.is_kana_locked ^= is_pressed,
            _ if is_pressed => self.pressed.push((key, binding)),
            _ => (),
        }
        true
    }

    /// Returns the keys of the host that press a key of the machine. If two of them stand for the same one, such as the
    /// left and right arrows, this is the last one that was pressed.
    fn effective_keys(&self) -> impl Iterator<Item = &(KeyCode, Binding)> + Clone {
        self.pressed.iter().enumerate().filter_map(|(index, key)| {
            let (_, (position, _)) = key;
            let is_last = self.pressed[index + 1..].iter().all(|(_, (other, _))| other != position);
            is_last.then_some(key)
        })
    }

    /// Returns the keys of the machine that are pressed, by their position in its matrix.
    ///
    /// A key of the host that presses SHIFT along with a key of the machine does the opposite while SHIFT itself is
    /// held: it then presses that key alone. Home thus gives HOME, and CLR with SHIFT.
    pub fn positions(&self) -> Vec<Position> {
        let bindings = self.effective_keys().map(|(_, binding)| *binding);
        let is_shift_held = bindings.clone().any(|binding| binding == (Matrix::SHIFT, false));
        let invert_shift = bindings.clone().any(|(_, shift)| shift);
        let mut positions: Vec<_> = bindings.map(|(position, _)| position).collect();
        if is_shift_held && invert_shift {
            positions.retain(|position| *position != Matrix::SHIFT);
        } else if invert_shift {
            positions.push(Matrix::SHIFT);
        }
        positions.extend(self.is_kana_locked.then_some(Matrix::KANA));
        positions.extend(self.is_caps_locked.then_some(CAPS));
        positions
    }

    /// Returns the keys to press during the next frame of the machine, including those of the drawn keyboard.
    ///
    /// A key of the host can press or release SHIFT along with another key, such as the down arrow, whereas a person
    /// presses SHIFT first. BASIC checks the modifiers before it scans the other keys (N-BASIC 1007 and 1089), so it
    /// takes the key without SHIFT if both are pressed in between, which is the case for 3% of the presses in a loop on
    /// `INKEY$`. A program that checks them last would do so when both are released. A modifier that the user does not
    /// press or release directly therefore changes a frame after keys are released, and a frame before others are pressed.
    ///
    /// The left and right arrows stand for the same key, with and without SHIFT. If one is pressed before the other is
    /// released, the key is released first as well, as BASIC only takes a key that was not pressed before.
    pub fn next_positions(&self, drawn: impl IntoIterator<Item = Position>) -> Vec<Position> {
        let mut positions = self.positions();
        positions.extend(drawn);
        let was_pressed = |key: &Position| self.last_positions.contains(key);
        // Whether the key of the host that presses it, if any, is the same as in the last frame.
        let has_same_key = |position: &Position| {
            let [key, last_key] = [&self.pressed, &self.last_keys]
                .map(|keys| keys.iter().rfind(|(_, (other, _))| other == position));
            key == last_key
        };
        let is_changed =
            |key: &Position| positions.contains(key) != was_pressed(key) && has_same_key(key);
        if !MODIFIERS.iter().any(is_changed) {
            return positions;
        }
        let is_held = |key: &Position| {
            MODIFIERS.contains(key) || positions.contains(key) && has_same_key(key)
        };
        if !self.last_positions.iter().all(is_held) {
            return self.last_positions.iter().copied().filter(is_held).collect();
        }
        positions.retain(|key| MODIFIERS.contains(key) || was_pressed(key));
        positions
    }

    /// Ends a frame of the machine that had the keys of [`Self::next_positions`].
    pub fn end_frame(&mut self, drawn: impl IntoIterator<Item = Position>) {
        self.last_positions = self.next_positions(drawn);
        self.last_keys.clone_from(&self.pressed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keycaps::{load_badge_fonts, Bindings, Keycaps};
    use egui::vec2;
    use egui_kittest::kittest::Queryable;
    use egui_kittest::Harness;

    /// Keys in opposite corners of the matrix, the numeric keypad, and the keys of other layouts.
    #[test]
    fn positions() {
        for (key, expected) in [
            (KeyCode::Numpad0, (0, 0)),
            (KeyCode::Numpad7, (0, 7)),
            (KeyCode::Digit7, (6, 7)),
            (KeyCode::KeyG, (2, 7)),
            (KeyCode::KeyH, (3, 0)),
            (KeyCode::Backquote, (5, 4)),
            (KeyCode::End, Matrix::STOP),
            (KeyCode::Escape, (9, 7)),
        ] {
            assert_eq!(Some((expected, false)), Keyboard::default().position(key), "{key:?}");
        }
        assert_eq!(None, Keyboard::default().position(KeyCode::F11));
    }

    /// Keys that require SHIFT press it while they are held. If the user holds SHIFT, they release it instead.
    #[test]
    fn shifted_keys() {
        let mut keyboard = Keyboard::default();
        for (key, is_pressed, expected) in [
            (KeyCode::KeyA, true, &[(2, 1)][..]),
            (KeyCode::ArrowDown, true, &[(2, 1), (8, 1), Matrix::SHIFT]),
            // The down arrow with SHIFT gives the up arrow, which is the same key without SHIFT.
            (KeyCode::ShiftLeft, true, &[(2, 1), (8, 1)]),
            (KeyCode::ArrowDown, false, &[(2, 1), Matrix::SHIFT]),
            (KeyCode::ShiftLeft, false, &[(2, 1)]),
        ] {
            assert!(keyboard.set_key(key, is_pressed));
            assert_eq!(expected, keyboard.positions(), "{key:?}, {is_pressed}");
        }

        InputHandler::default().process_event(&WindowEvent::Focused(false), &mut keyboard);
        assert!(keyboard.positions().is_empty());
    }

    /// The PC-8001 has no TAB key, so it is left to the interface there.
    #[test]
    fn tab() {
        let mut keyboard = Keyboard::default();
        assert!(!keyboard.set_key(KeyCode::Tab, true));
        assert!(keyboard.positions().is_empty());

        assert!(keyboard.host_keys(Matrix::TAB).is_empty());
        keyboard.model = Model::Pc8001Mk2;
        assert!(keyboard.set_key(KeyCode::Tab, true));
        assert_eq!(vec![Matrix::TAB], keyboard.positions());
        assert_eq!(vec![(KeyCode::Tab, false)], keyboard.host_keys(Matrix::TAB));
    }

    #[test]
    fn unique_defaults() {
        for model in [Model::Pc8001, Model::Pc8001Mk2, Model::Pc8001Mk2Sr, Model::Pc8801Mk2] {
            let keyboard = Keyboard { model, ..Default::default() };
            let mut keys = std::collections::BTreeSet::new();
            for (key, position, shift) in keyboard.defaults() {
                assert!(keys.insert(key), "{key:?}");
                assert_eq!(
                    keyboard.position(key).is_some(),
                    keyboard.host_keys(position).contains(&(key, shift))
                );
            }
        }
    }

    #[test]
    fn external_keys() {
        let mut keyboard = Keyboard { model: Model::Pc8801Mk2, ..Default::default() };
        for &(key, position, _) in EXTERNAL_BINDINGS {
            assert_eq!(Some((position, false)), keyboard.position(key));
        }
        keyboard.set_key(KeyCode::CapsLock, true);
        keyboard.set_key(KeyCode::CapsLock, false);
        keyboard.set_key(KeyCode::ArrowLeft, true);
        assert_eq!(vec![(10, 2), CAPS], keyboard.positions());
        keyboard.release();
        assert_eq!(vec![CAPS], keyboard.positions());
    }

    /// SHIFT changes after a key is released, and before another one is pressed. So do the other modifiers.
    #[test]
    fn modifier_order() {
        const A: Position = (2, 1);
        const UP: Position = (8, 1);
        let mut keyboard = Keyboard::default();
        for (key, is_pressed, expected) in [
            (KeyCode::ArrowDown, true, [&[Matrix::SHIFT][..], &[UP, Matrix::SHIFT]]),
            (KeyCode::ArrowDown, false, [&[Matrix::SHIFT], &[]]),
            (KeyCode::ShiftLeft, true, [&[Matrix::SHIFT], &[Matrix::SHIFT]]),
            (KeyCode::ArrowDown, true, [&[], &[UP]]),
            (KeyCode::KeyA, true, [&[UP, A], &[UP, A]]),
            (KeyCode::ArrowDown, false, [&[A], &[Matrix::SHIFT, A]]),
            (KeyCode::ShiftLeft, false, [&[A], &[A]]),
            (KeyCode::KeyA, false, [&[], &[]]),
        ] {
            keyboard.set_key(key, is_pressed);
            for expected in expected {
                for _ in 0..2 {
                    assert_eq!(expected, keyboard.next_positions([]), "{key:?}, {is_pressed}");
                }
                keyboard.end_frame([]);
            }
        }

        // The drawn keyboard releases its modifiers along with the key that was clicked.
        for (drawn, expected) in [
            (&[Matrix::CTRL][..], &[Matrix::CTRL][..]),
            (&[A, Matrix::CTRL], &[A, Matrix::CTRL]),
            (&[], &[Matrix::CTRL]),
            (&[], &[]),
        ] {
            let drawn = drawn.iter().copied();
            assert_eq!(expected, keyboard.next_positions(drawn.clone()));
            keyboard.end_frame(drawn);
        }

        // Nothing is delayed when the user presses or releases a modifier and another key at once.
        for (modifier, position) in
            [(KeyCode::ShiftLeft, Matrix::SHIFT), (KeyCode::ControlLeft, Matrix::CTRL)]
        {
            for (is_pressed, expected) in [(true, &[position, A][..]), (false, &[])] {
                keyboard.set_key(modifier, is_pressed);
                keyboard.set_key(KeyCode::KeyA, is_pressed);
                assert_eq!(expected, keyboard.next_positions([]));
                keyboard.end_frame([]);
            }
        }
    }

    /// The last arrow that was pressed has the key that it shares with the opposite one, which is released in between.
    #[test]
    fn opposite_arrows() {
        const RIGHT: Position = (8, 2);
        let mut keyboard = Keyboard::default();
        let left: [&[Position]; 3] = [&[], &[Matrix::SHIFT], &[RIGHT, Matrix::SHIFT]];
        for (key, is_pressed, expected) in [
            (KeyCode::ArrowRight, true, [&[RIGHT][..]; 3]),
            (KeyCode::ArrowLeft, true, left),
            (KeyCode::ArrowRight, false, [left[2]; 3]),
            (KeyCode::ArrowRight, true, [&[Matrix::SHIFT], &[], &[RIGHT]]),
            (KeyCode::ArrowRight, false, left),
        ] {
            keyboard.set_key(key, is_pressed);
            for expected in expected {
                assert_eq!(expected, keyboard.next_positions([]), "{key:?}, {is_pressed}");
                keyboard.end_frame([]);
            }
        }
    }

    /// The KANA key remains down until it is pressed again.
    #[test]
    fn kana_lock() {
        let mut keyboard = Keyboard::default();
        for (is_pressed, expected) in
            [(true, &[Matrix::KANA][..]), (false, &[Matrix::KANA]), (true, &[]), (false, &[])]
        {
            assert!(keyboard.set_key(KeyCode::CapsLock, is_pressed));
            assert_eq!(expected, keyboard.positions());
        }
    }

    /// Other keys are left to the interface.
    #[test]
    fn unmapped_keys() {
        let mut keyboard = Keyboard::default();
        assert!(!keyboard.set_key(KeyCode::F11, true));
        assert!(keyboard.positions().is_empty());
    }

    /// A key of the host can be bound to another key of the PC-8001, or to none, and the default binding comes back
    /// when it is chosen again.
    #[test]
    fn bindings() {
        let mut keyboard = Keyboard::default();
        assert_eq!(
            vec![(KeyCode::End, false), (KeyCode::Pause, false)],
            keyboard.host_keys(Matrix::STOP)
        );

        keyboard.bind(KeyCode::F12, Some((Matrix::STOP, false)));
        keyboard.bind(KeyCode::Pause, None);
        keyboard.bind(KeyCode::KeyA, Some(((2, 2), false)));
        assert_eq!(
            vec![(KeyCode::End, false), (KeyCode::F12, false)],
            keyboard.host_keys(Matrix::STOP)
        );
        assert!(keyboard.host_keys((2, 1)).is_empty());
        assert!(keyboard.set_key(KeyCode::KeyA, true) && keyboard.set_key(KeyCode::F12, true));
        assert!(!keyboard.set_key(KeyCode::Pause, true));
        assert_eq!(vec![(2, 2), Matrix::STOP], keyboard.positions());

        keyboard.bind(KeyCode::KeyA, Some(((2, 1), false)));
        assert_eq!(2, keyboard.bindings().len());
        // A key can press SHIFT along with the key that it is bound to.
        keyboard.bind(KeyCode::F12, Some(((8, 3), true)));
        assert_eq!(
            vec![
                (KeyCode::Backspace, false),
                (KeyCode::Delete, false),
                (KeyCode::Insert, true),
                (KeyCode::F12, true)
            ],
            keyboard.host_keys((8, 3))
        );
        let mut other = Keyboard::default();
        other.set_bindings(keyboard.bindings());
        assert_eq!(keyboard.host_keys(Matrix::STOP), other.host_keys(Matrix::STOP));

        // The order of the bindings is always the same, so that they are only saved when they change.
        for key in [KeyCode::F20, KeyCode::F13, KeyCode::F18, KeyCode::F15, KeyCode::F16] {
            keyboard.bind(key, Some((Matrix::STOP, false)));
        }
        assert!(keyboard.bindings().is_sorted());
    }

    /// While a key is awaited for a binding, it is kept instead of being sent to the machine. F11 cannot be bound.
    #[test]
    fn capture() {
        let mut host = InputHandler::default();
        host.set_capturing(true);
        let key = Input::Key(KeyCode::KeyA);
        assert!(!host.capture(Input::Key(KeyCode::F11), true) && host.capture(key, false));
        assert_eq!(None, host.take_captured());
        assert!(host.capture(key, true));
        assert_eq!(Some(key), host.take_captured());
        assert!(host.capture(key, true));
        host.set_capturing(false);
        assert_eq!(None, host.take_captured());
    }

    /// A key is only awaited while one of the machine is selected in the layout window, and this window has the focus.
    #[test]
    fn capture_focus() {
        let builder = Harness::builder().with_context_setup(load_badge_fonts);
        let mut window = builder.with_size(vec2(800.0, 400.0)).build_ui_state(
            |ui, (keycaps, host, keyboard): &mut (Keycaps, InputHandler, Keyboard)| {
                let mut bindings = Bindings::Keyboard(keyboard);
                keycaps.show_bindings(ui, host, &mut bindings);
                keycaps.show(ui, bindings, true);
            },
            (Keycaps::new(), InputHandler::default(), Keyboard::default()),
        );
        assert!(!window.state().1.is_capturing);
        window.get_by_label("STOP").click();
        window.run_steps(5);
        assert!(window.state().1.is_capturing);
        window.input_mut().focused = false;
        window.run_steps(1);
        assert!(!window.state().1.is_capturing);
    }
}
