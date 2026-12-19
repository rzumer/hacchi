//! The correspondence between the keyboard of the host and that of the PC-8001.

use hacchi::pc8001::Keyboard;
use std::collections::HashMap;
use winit::event::{ElementState, WindowEvent};
use winit::keyboard::{KeyCode, PhysicalKey};

/// A position in the keyboard matrix, which is a row followed by a column (schematic, p. 1).
pub type Position = (usize, usize);

pub const SHIFT: Position = (8, 6);
pub const KANA: Position = (8, 5);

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
        (Enter, (1, 7), false),
        (NumpadEnter, (1, 7), false),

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

        (Home, (8, 0), false), // HOME CLR
        (ArrowUp, (8, 1), false),
        (ArrowRight, (8, 2), false),
        (Backspace, (8, 3), false), // INS DEL
        (Delete, (8, 3), false), // INS DEL
        (AltLeft, (8, 4), false), // GRAPH
        (AltRight, (8, 4), false), // GRAPH
        (ShiftLeft, SHIFT, false),
        (ShiftRight, SHIFT, false),
        (ControlLeft, (8, 7), false),
        (ControlRight, (8, 7), false),

        (End, (9, 0), false), // STOP
        (Pause, (9, 0), false), // STOP
        (F1, (9, 1), false),
        (F2, (9, 2), false),
        (F3, (9, 3), false),
        (F4, (9, 4), false),
        (F5, (9, 5), false),
        (Space, (9, 6), false),
        (Escape, (9, 7), false),

        // The KANA key stays down until it is pressed again, like Caps Lock.
        (KanaMode, KANA, false),
        (CapsLock, KANA, false),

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
    /// Whether the keyboard is connected to the machine, as opposed to the interface.
    is_connected: bool,
    /// The keys of the PC-8001 that are pressed.
    pressed: Vec<KeyCode>,
    /// Whether the KANA key is down. It stays in this position until it is pressed again.
    pub is_kana_locked: bool,
    /// The keys of the host that the user has bound to another key of the PC-8001 than the default one, or to none.
    bindings: HashMap<KeyCode, Option<Position>>,
    /// Whether the next key that is pressed is kept for the interface, which is how the user chooses a key to bind.
    is_capturing: bool,
    captured: Option<KeyCode>,
}

impl HostKeyboard {
    /// Connects or disconnects the keyboard of the machine. All keys are released in the latter case.
    pub fn set_connected(&mut self, is_connected: bool) {
        self.is_connected = is_connected;
        if !is_connected {
            self.pressed.clear();
        }
    }

    /// Returns the key of the PC-8001 that a key of the host stands for, and whether it has to be combined with SHIFT.
    fn position(&self, key: KeyCode) -> Option<(Position, bool)> {
        match self.bindings.get(&key) {
            Some(position) => position.map(|position| (position, false)),
            None => default_position(key),
        }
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
    pub fn bind(&mut self, key: KeyCode, position: Option<Position>) {
        self.bindings.insert(key, position);
        // A binding that is the default one does not have to be remembered.
        if position.map(|position| (position, false)) == default_position(key) {
            self.bindings.remove(&key);
        }
        self.pressed.clear();
    }

    /// Returns the bindings that differ from the default ones.
    pub fn bindings(&self) -> Vec<(KeyCode, Option<Position>)> {
        self.bindings.iter().map(|(key, position)| (*key, *position)).collect()
    }

    /// Replaces the bindings that differ from the default ones.
    pub fn set_bindings(
        &mut self,
        bindings: impl IntoIterator<Item = (KeyCode, Option<Position>)>,
    ) {
        self.bindings = bindings.into_iter().collect();
        self.pressed.clear();
    }

    /// Keeps the next key that is pressed for [`Self::take_captured`], or stops doing so.
    pub fn set_capturing(&mut self, is_capturing: bool) {
        self.is_capturing = is_capturing;
        if !is_capturing {
            self.captured = None;
        }
    }

    /// Removes and returns the key that was pressed since [`Self::set_capturing`], if any.
    pub fn take_captured(&mut self) -> Option<KeyCode> {
        self.captured.take()
    }

    /// Processes an event, and returns whether it was intended for the machine.
    pub fn process_event(&mut self, event: &WindowEvent) -> bool {
        match event {
            WindowEvent::KeyboardInput { event, .. } if self.is_capturing => {
                if let PhysicalKey::Code(key) = event.physical_key {
                    if event.state == ElementState::Pressed && !event.repeat {
                        self.captured = Some(key);
                    }
                }
                true
            }
            WindowEvent::KeyboardInput { event, .. } if self.is_connected => {
                let PhysicalKey::Code(key) = event.physical_key else { return false };
                // The machine is responsible for repeating keys.
                event.repeat && self.position(key).is_some()
                    || self.set_key(key, event.state == ElementState::Pressed)
            }
            // The release of keys is not notified without the focus.
            WindowEvent::Focused(false) => {
                self.pressed.clear();
                false
            }
            _ => false,
        }
    }

    /// Presses or releases a key, and returns whether the machine has a corresponding one.
    fn set_key(&mut self, key: KeyCode, is_pressed: bool) -> bool {
        if self.position(key).is_some_and(|(position, _)| position == KANA) {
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
    pub fn positions(&self) -> Vec<Position> {
        let keys = self.pressed.iter().filter_map(|key| self.position(*key));
        let mut positions: Vec<_> = keys
            .flat_map(|(position, is_shifted)| [Some(position), is_shifted.then_some(SHIFT)])
            .flatten()
            .collect();
        positions.extend(self.is_kana_locked.then_some(KANA));
        positions
    }

    /// Returns the corresponding state of the keyboard of the machine, along with other keys that are pressed.
    pub fn state(&self, others: impl IntoIterator<Item = Position>) -> Keyboard {
        let mut keyboard = Keyboard::default();
        for (row, column) in self.positions().into_iter().chain(others) {
            keyboard.set_key(row, column, true);
        }

        keyboard
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Returns a keyboard with the given keys pressed.
    fn keyboard(positions: &[Position]) -> Keyboard {
        let mut keyboard = Keyboard::default();
        for (row, column) in positions {
            keyboard.set_key(*row, *column, true);
        }
        keyboard
    }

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
            (KeyCode::End, (9, 0)),
            (KeyCode::Escape, (9, 7)),
        ] {
            assert_eq!(Some((expected, false)), default_position(key), "{key:?}");
        }
        assert_eq!(None, default_position(KeyCode::F11));
    }

    /// SHIFT remains pressed until none of the keys that require it are.
    #[test]
    fn shifted_keys() {
        let mut host = HostKeyboard::default();
        for (key, is_pressed, expected) in [
            (KeyCode::KeyA, true, &[(2, 1)][..]),
            (KeyCode::ArrowDown, true, &[(2, 1), (8, 1), SHIFT]),
            (KeyCode::ShiftLeft, true, &[(2, 1), (8, 1), SHIFT]),
            (KeyCode::ArrowDown, false, &[(2, 1), SHIFT]),
            (KeyCode::ShiftLeft, false, &[(2, 1)]),
        ] {
            assert!(host.set_key(key, is_pressed));
            assert_eq!(keyboard(expected), host.state([]), "{key:?}, {is_pressed}");
        }

        host.set_connected(false);
        assert_eq!(keyboard(&[]), host.state([]));
    }

    /// The KANA key remains down until it is pressed again.
    #[test]
    fn kana_lock() {
        let mut host = HostKeyboard::default();
        for (is_pressed, expected) in
            [(true, &[KANA][..]), (false, &[KANA]), (true, &[]), (false, &[])]
        {
            assert!(host.set_key(KeyCode::CapsLock, is_pressed));
            assert_eq!(keyboard(expected), host.state([]));
        }
    }

    /// Other keys are left to the interface.
    #[test]
    fn unmapped_keys() {
        let mut host = HostKeyboard::default();
        assert!(!host.set_key(KeyCode::F11, true));
        assert_eq!(keyboard(&[]), host.state([]));
    }

    /// A key of the host can be bound to another key of the PC-8001, or to none, and the default binding comes back
    /// when it is chosen again.
    #[test]
    fn bindings() {
        let mut host = HostKeyboard::default();
        assert_eq!(vec![(KeyCode::End, false), (KeyCode::Pause, false)], host.host_keys((9, 0)));

        host.bind(KeyCode::F12, Some((9, 0)));
        host.bind(KeyCode::Pause, None);
        host.bind(KeyCode::KeyA, Some((2, 2)));
        assert_eq!(vec![(KeyCode::End, false), (KeyCode::F12, false)], host.host_keys((9, 0)));
        assert!(host.host_keys((2, 1)).is_empty());
        assert!(host.set_key(KeyCode::KeyA, true) && host.set_key(KeyCode::F12, true));
        assert!(!host.set_key(KeyCode::Pause, true));
        assert_eq!(keyboard(&[(2, 2), (9, 0)]), host.state([]));

        host.bind(KeyCode::KeyA, Some((2, 1)));
        assert_eq!(2, host.bindings().len());
        let mut other = HostKeyboard::default();
        other.set_bindings(host.bindings());
        assert_eq!(host.host_keys((9, 0)), other.host_keys((9, 0)));
    }

    /// While a key is awaited for a binding, it is kept instead of being sent to the machine.
    #[test]
    fn capture() {
        let mut host = HostKeyboard::default();
        host.set_capturing(true);
        assert_eq!(None, host.take_captured());
        host.captured = Some(KeyCode::KeyA);
        assert_eq!(Some(KeyCode::KeyA), host.take_captured());
        host.captured = Some(KeyCode::KeyA);
        host.set_capturing(false);
        assert_eq!(None, host.take_captured());
    }
}
