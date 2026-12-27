//! The correspondence between the keyboard of the host and that of the machine.

use crate::controllers::BUTTONS;
use gilrs::Button;
use hacchi::pc8001::Keyboard;
use std::collections::BTreeMap;
use std::fmt;
use winit::event::{ElementState, WindowEvent};
use winit::keyboard::{KeyCode, PhysicalKey};

/// A position in the keyboard matrix, which is a row followed by a column (schematic, p. 1), or that of
/// [`Keyboard::TAB`].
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
        (Enter, Keyboard::RETURN, false),
        (NumpadEnter, Keyboard::RETURN, false),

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
        (NumpadSubtract, (5, 7), false), // -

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
        (NumpadDivide, (7, 6), false),
        (IntlRo, (7, 7), false), // _
        (IntlBackslash, (7, 7), false), // _

        (Home, (8, 0), true), // HOME, which is CLR with SHIFT
        (ArrowUp, (8, 1), false),
        (ArrowRight, (8, 2), false),
        (Backspace, (8, 3), false), // INS DEL
        (Delete, (8, 3), false), // INS DEL
        (AltLeft, Keyboard::GRAPH, false),
        (AltRight, Keyboard::GRAPH, false),
        (ShiftLeft, Keyboard::SHIFT, false),
        (ShiftRight, Keyboard::SHIFT, false),
        (ControlLeft, Keyboard::CTRL, false),
        (ControlRight, Keyboard::CTRL, false),

        (End, Keyboard::STOP, false),
        (Pause, Keyboard::STOP, false),
        (F1, (9, 1), false),
        (F2, (9, 2), false),
        (F3, (9, 3), false),
        (F4, (9, 4), false),
        (F5, (9, 5), false),
        (Space, (9, 6), false),
        (Escape, (9, 7), false),
        (Tab, Keyboard::TAB, false),

        // The KANA key stays down until it is pressed again, like Caps Lock. winit reports neither key on macOS, so
        // KANA is in the menu and on the drawn keyboard there, unless the user binds another key to it.
        (KanaMode, Keyboard::KANA, false),
        (CapsLock, Keyboard::KANA, false),

        // Some keys have two functions on the PC-8001, one of which requires SHIFT.
        (ArrowDown, (8, 1), true),
        (ArrowLeft, (8, 2), true),
        (Insert, (8, 3), true),
        (F6, (9, 1), true),
        (F7, (9, 2), true),
        (F8, (9, 3), true),
        (F9, (9, 4), true),
        (F10, (9, 5), true),
    ]
};

/// Returns the key of the PC-8001 that a key of the host stands for by default, and whether it has to be combined with
/// SHIFT.
fn default_position(key: KeyCode) -> Option<(Position, bool)> {
    let binding = DEFAULT_BINDINGS.iter().find(|(host_key, ..)| *host_key == key);
    binding.map(|(_, position, is_shifted)| (*position, *is_shifted))
}

/// The state of the keyboard of the host.
#[derive(Default)]
pub struct HostKeyboard {
    /// Whether the machine gets the keys that are pressed, as opposed to the interface. A key that it already has stays
    /// pressed until it is released.
    pub is_connected: bool,
    /// Whether the machine has a TAB key, as the PC-8001mkII and the PC-8001mkIISR do.
    pub has_tab: bool,
    /// The keys of the host that are pressed and stand for one of the machine, except for KANA.
    pressed: Vec<KeyCode>,
    /// Whether the KANA key is down. It stays in this position until it is pressed again.
    pub is_kana_locked: bool,
    /// The keys of the machine that were pressed during the last frame.
    last_positions: Vec<Position>,
    /// The keys of the host that the user has bound to another key of the PC-8001 than the default one, or to none.
    bindings: BTreeMap<KeyCode, Option<Binding>>,
    /// Whether the next key or button that is pressed is kept for the interface, which is how the user chooses what to
    /// bind. [`Self::set_capturing`] changes it.
    pub is_capturing: bool,
    captured: Option<Input>,
}

impl HostKeyboard {
    /// Returns the key of the PC-8001 that a key of the host stands for, and whether it has to be combined with SHIFT.
    pub fn position(&self, key: KeyCode) -> Option<Binding> {
        let binding = match self.bindings.get(&key) {
            Some(binding) => *binding,
            None => default_position(key),
        };
        binding.filter(|(position, _)| self.has_tab || *position != Keyboard::TAB)
    }

    /// Returns the keys of the host that stand for a key of the PC-8001, and whether each one presses SHIFT with it.
    pub fn host_keys(&self, position: Position) -> Vec<(KeyCode, bool)> {
        let defaults = DEFAULT_BINDINGS.iter().map(|(key, ..)| *key);
        let keys = defaults
            .chain(self.bindings.keys().copied().filter(|key| default_position(*key).is_none()));
        keys.filter_map(|key| {
            self.position(key)
                .filter(|(other, _)| *other == position)
                .map(|(_, shift)| (key, shift))
        })
        .collect()
    }

    /// Binds a key of the host to a key of the PC-8001, or to none.
    pub fn bind(&mut self, key: KeyCode, binding: Option<Binding>) {
        self.bindings.insert(key, binding);
        // A binding that is the default one does not have to be remembered.
        if binding == default_position(key) {
            self.bindings.remove(&key);
        }
        self.pressed.clear();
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
    pub fn process_event(&mut self, event: &WindowEvent) -> bool {
        match event {
            WindowEvent::KeyboardInput { event, .. } if self.is_capturing => {
                let PhysicalKey::Code(key) = event.physical_key else { return false };
                let is_pressed = event.state == ElementState::Pressed && !event.repeat;
                self.capture(Input::Key(key), is_pressed)
            }
            WindowEvent::KeyboardInput { event, .. } => {
                let PhysicalKey::Code(key) = event.physical_key else { return false };
                let is_pressed = event.state == ElementState::Pressed;
                if is_pressed && !self.is_connected {
                    return false;
                }
                // The machine is responsible for repeating keys.
                let is_mapped =
                    event.repeat && self.position(key).is_some() || self.set_key(key, is_pressed);
                is_mapped && self.is_connected
            }
            // The release of keys is not notified without the focus.
            WindowEvent::Focused(false) => {
                self.is_connected = false;
                self.pressed.clear();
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

    /// Presses or releases a key, and returns whether the machine has a corresponding one.
    pub fn set_key(&mut self, key: KeyCode, is_pressed: bool) -> bool {
        if self.position(key).is_some_and(|(position, _)| position == Keyboard::KANA) {
            self.is_kana_locked ^= is_pressed;
            return true;
        }

        self.pressed.retain(|pressed| *pressed != key);
        let is_mapped = self.position(key).is_some();
        if is_mapped && is_pressed {
            self.pressed.push(key);
        }
        is_mapped
    }

    /// Returns the keys of the machine that are pressed, by their position in its matrix.
    ///
    /// A key of the host that presses SHIFT along with a key of the machine does the opposite while SHIFT itself is
    /// held: it then presses that key alone. Home thus gives HOME, and CLR with SHIFT.
    pub fn positions(&self) -> Vec<Position> {
        let bindings: Vec<_> = self.pressed.iter().filter_map(|key| self.position(*key)).collect();
        let is_shift_held = bindings.contains(&(Keyboard::SHIFT, false));
        let is_inverted = is_shift_held && bindings.iter().any(|(_, is_shifted)| *is_shifted);

        let mut positions: Vec<_> = bindings.iter().map(|(position, _)| *position).collect();
        if is_inverted {
            positions.retain(|position| *position != Keyboard::SHIFT);
        } else if bindings.iter().any(|(_, is_shifted)| *is_shifted) {
            positions.push(Keyboard::SHIFT);
        }
        positions.extend(self.is_kana_locked.then_some(Keyboard::KANA));
        positions
    }

    /// Returns the keys to press during the next frame. BASIC reads SHIFT before the other keys, so it could read a key
    /// without the change of SHIFT that a key of the host makes along with it. Such a key follows a frame later.
    pub fn next_positions(&mut self) -> Vec<Position> {
        let mut positions = self.positions();
        let is_shifted = |positions: &[Position]| positions.contains(&Keyboard::SHIFT);
        if is_shifted(&positions) != is_shifted(&self.last_positions) {
            positions.retain(|key| *key == Keyboard::SHIFT || self.last_positions.contains(key));
        }
        self.last_positions.clone_from(&positions);
        positions
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keycaps::{load_badge_fonts, Keycaps};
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
            (KeyCode::End, Keyboard::STOP),
            (KeyCode::Escape, (9, 7)),
        ] {
            assert_eq!(Some((expected, false)), default_position(key), "{key:?}");
        }
        assert_eq!(None, default_position(KeyCode::F11));
    }

    /// Keys that require SHIFT press it while they are held. If the user holds SHIFT, they release it instead.
    #[test]
    fn shifted_keys() {
        let mut host = HostKeyboard::default();
        for (key, is_pressed, expected) in [
            (KeyCode::KeyA, true, &[(2, 1)][..]),
            (KeyCode::ArrowDown, true, &[(2, 1), (8, 1), Keyboard::SHIFT]),
            // The down arrow with SHIFT gives the up arrow, which is the same key without SHIFT.
            (KeyCode::ShiftLeft, true, &[(2, 1), (8, 1)]),
            (KeyCode::ArrowDown, false, &[(2, 1), Keyboard::SHIFT]),
            (KeyCode::ShiftLeft, false, &[(2, 1)]),
        ] {
            assert!(host.set_key(key, is_pressed));
            assert_eq!(expected, host.positions(), "{key:?}, {is_pressed}");
        }

        host.process_event(&WindowEvent::Focused(false));
        assert!(host.positions().is_empty());
    }

    /// A key that presses or releases SHIFT along with another key only presses that one in the next frame.
    #[test]
    fn delay_after_shift() {
        let mut host = HostKeyboard::default();
        for (key, is_pressed, expected) in [
            (KeyCode::ArrowDown, true, [&[Keyboard::SHIFT][..], &[(8, 1), Keyboard::SHIFT]]),
            (KeyCode::ArrowDown, false, [&[], &[]]),
            (KeyCode::ShiftLeft, true, [&[Keyboard::SHIFT], &[Keyboard::SHIFT]]),
            (KeyCode::ArrowDown, true, [&[], &[(8, 1)]]),
            (KeyCode::KeyA, true, [&[(8, 1), (2, 1)], &[(8, 1), (2, 1)]]),
        ] {
            host.set_key(key, is_pressed);
            for expected in expected {
                assert_eq!(expected, host.next_positions(), "{key:?}, {is_pressed}");
            }
        }
    }

    /// The PC-8001 has no TAB key, so it is left to the interface there.
    #[test]
    fn tab() {
        let mut host = HostKeyboard::default();
        assert!(!host.set_key(KeyCode::Tab, true));
        assert!(host.positions().is_empty());

        host.has_tab = true;
        assert!(host.set_key(KeyCode::Tab, true));
        assert_eq!(vec![Keyboard::TAB], host.positions());
        assert_eq!(vec![(KeyCode::Tab, false)], host.host_keys(Keyboard::TAB));
    }

    /// The KANA key remains down until it is pressed again.
    #[test]
    fn kana_lock() {
        let mut host = HostKeyboard::default();
        for (is_pressed, expected) in
            [(true, &[Keyboard::KANA][..]), (false, &[Keyboard::KANA]), (true, &[]), (false, &[])]
        {
            assert!(host.set_key(KeyCode::CapsLock, is_pressed));
            assert_eq!(expected, host.positions());
        }
    }

    /// Other keys are left to the interface.
    #[test]
    fn unmapped_keys() {
        let mut host = HostKeyboard::default();
        assert!(!host.set_key(KeyCode::F11, true));
        assert!(host.positions().is_empty());
    }

    /// A key of the host can be bound to another key of the PC-8001, or to none, and the default binding comes back
    /// when it is chosen again.
    #[test]
    fn bindings() {
        let mut host = HostKeyboard::default();
        assert_eq!(
            vec![(KeyCode::End, false), (KeyCode::Pause, false)],
            host.host_keys(Keyboard::STOP)
        );

        host.bind(KeyCode::F12, Some((Keyboard::STOP, false)));
        host.bind(KeyCode::Pause, None);
        host.bind(KeyCode::KeyA, Some(((2, 2), false)));
        assert_eq!(
            vec![(KeyCode::End, false), (KeyCode::F12, false)],
            host.host_keys(Keyboard::STOP)
        );
        assert!(host.host_keys((2, 1)).is_empty());
        assert!(host.set_key(KeyCode::KeyA, true) && host.set_key(KeyCode::F12, true));
        assert!(!host.set_key(KeyCode::Pause, true));
        assert_eq!(vec![(2, 2), Keyboard::STOP], host.positions());

        host.bind(KeyCode::KeyA, Some(((2, 1), false)));
        assert_eq!(2, host.bindings().len());
        // A key can press SHIFT along with the key that it is bound to.
        host.bind(KeyCode::F12, Some(((8, 3), true)));
        assert_eq!(
            vec![
                (KeyCode::Backspace, false),
                (KeyCode::Delete, false),
                (KeyCode::Insert, true),
                (KeyCode::F12, true)
            ],
            host.host_keys((8, 3))
        );
        let mut other = HostKeyboard::default();
        other.set_bindings(host.bindings());
        assert_eq!(host.host_keys(Keyboard::STOP), other.host_keys(Keyboard::STOP));

        // The order of the bindings is always the same, so that they are only saved when they change.
        for key in [KeyCode::F20, KeyCode::F13, KeyCode::F18, KeyCode::F15, KeyCode::F16] {
            host.bind(key, Some((Keyboard::STOP, false)));
        }
        assert!(host.bindings().is_sorted());
    }

    /// While a key is awaited for a binding, it is kept instead of being sent to the machine. F11 cannot be bound.
    #[test]
    fn capture() {
        let mut host = HostKeyboard::default();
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
            |ui, (keycaps, host): &mut (Keycaps, HostKeyboard)| {
                keycaps.show_bindings(ui, host, &mut Default::default());
                keycaps.show(ui, host, true);
            },
            (Keycaps::new(), HostKeyboard::default()),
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
