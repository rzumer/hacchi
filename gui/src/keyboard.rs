//! The correspondence between the keyboard of the host and that of the PC-8001.

use hacchi::pc8001::Keyboard;
use winit::event::{ElementState, WindowEvent};
use winit::keyboard::{KeyCode, PhysicalKey};

/// A position in the keyboard matrix, which is a row followed by a column (schematic, p. 1).
type Position = (usize, usize);

const SHIFT: Position = (8, 6);
const KANA: Position = (8, 5);

/// Returns the key of the PC-8001 that a key of the host stands for, and whether it has to be combined with SHIFT.
///
/// Keys are matched by position rather than by character. The layout is almost the same as that of modern Japanese
/// keyboards, so the keys that others do not have are replaced with the ones that are closest to them.
fn position(key: KeyCode) -> Option<(Position, bool)> {
    use KeyCode::*;

    let unshifted = match key {
        Numpad0 => (0, 0),
        Numpad1 => (0, 1),
        Numpad2 => (0, 2),
        Numpad3 => (0, 3),
        Numpad4 => (0, 4),
        Numpad5 => (0, 5),
        Numpad6 => (0, 6),
        Numpad7 => (0, 7),
        Numpad8 => (1, 0),
        Numpad9 => (1, 1),
        NumpadMultiply => (1, 2),
        NumpadAdd => (1, 3),
        NumpadEqual => (1, 4),
        NumpadComma => (1, 5),
        NumpadDecimal => (1, 6),
        Enter | NumpadEnter => (1, 7),

        BracketLeft => (2, 0), // @
        KeyA => (2, 1),
        KeyB => (2, 2),
        KeyC => (2, 3),
        KeyD => (2, 4),
        KeyE => (2, 5),
        KeyF => (2, 6),
        KeyG => (2, 7),
        KeyH => (3, 0),
        KeyI => (3, 1),
        KeyJ => (3, 2),
        KeyK => (3, 3),
        KeyL => (3, 4),
        KeyM => (3, 5),
        KeyN => (3, 6),
        KeyO => (3, 7),
        KeyP => (4, 0),
        KeyQ => (4, 1),
        KeyR => (4, 2),
        KeyS => (4, 3),
        KeyT => (4, 4),
        KeyU => (4, 5),
        KeyV => (4, 6),
        KeyW => (4, 7),
        KeyX => (5, 0),
        KeyY => (5, 1),
        KeyZ => (5, 2),
        BracketRight => (5, 3),           // [
        IntlYen | Backquote => (5, 4),    // ¥
        Backslash => (5, 5),              // ]
        Equal => (5, 6),                  // ^
        Minus | NumpadSubtract => (5, 7), // -

        Digit0 => (6, 0),
        Digit1 => (6, 1),
        Digit2 => (6, 2),
        Digit3 => (6, 3),
        Digit4 => (6, 4),
        Digit5 => (6, 5),
        Digit6 => (6, 6),
        Digit7 => (6, 7),
        Digit8 => (7, 0),
        Digit9 => (7, 1),
        Quote => (7, 2), // :
        Semicolon => (7, 3),
        Comma => (7, 4),
        Period => (7, 5),
        Slash | NumpadDivide => (7, 6),
        IntlRo | IntlBackslash => (7, 7), // _

        Home => (8, 0), // HOME CLR
        ArrowUp => (8, 1),
        ArrowRight => (8, 2),
        Backspace | Delete => (8, 3), // INS DEL
        AltLeft | AltRight => (8, 4), // GRAPH
        ShiftLeft | ShiftRight => SHIFT,
        ControlLeft | ControlRight => (8, 7),

        End | Pause => (9, 0), // STOP
        F1 => (9, 1),
        F2 => (9, 2),
        F3 => (9, 3),
        F4 => (9, 4),
        F5 => (9, 5),
        Space => (9, 6),
        Escape => (9, 7),

        _ => {
            // Some keys have two functions on the PC-8001, one of which requires SHIFT.
            let shifted = match key {
                ArrowDown => ArrowUp,
                ArrowLeft => ArrowRight,
                Insert => Backspace,
                F6 => F1,
                F7 => F2,
                F8 => F3,
                F9 => F4,
                F10 => F5,
                _ => return None,
            };
            return position(shifted).map(|(position, _)| (position, true));
        }
    };

    Some((unshifted, false))
}

/// Returns whether a key of the host stands for the KANA key.
fn is_kana(key: KeyCode) -> bool {
    matches!(key, KeyCode::KanaMode | KeyCode::CapsLock)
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
}

impl HostKeyboard {
    /// Connects or disconnects the keyboard of the machine. All keys are released in the latter case.
    pub fn set_connected(&mut self, is_connected: bool) {
        self.is_connected = is_connected;
        if !is_connected {
            self.pressed.clear();
        }
    }

    /// Processes an event, and returns whether it was intended for the machine.
    pub fn process_event(&mut self, event: &WindowEvent) -> bool {
        match event {
            WindowEvent::KeyboardInput { event, .. } if self.is_connected => {
                let PhysicalKey::Code(key) = event.physical_key else { return false };
                // The machine is responsible for repeating keys.
                event.repeat && (is_kana(key) || position(key).is_some())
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
        if is_kana(key) {
            self.is_kana_locked ^= is_pressed;
            return true;
        }

        self.pressed.retain(|pressed| *pressed != key);
        let is_mapped = position(key).is_some();
        if is_mapped && is_pressed {
            self.pressed.push(key);
        }
        is_mapped
    }

    /// Returns the corresponding state of the keyboard of the machine.
    pub fn state(&self) -> Keyboard {
        let mut keyboard = Keyboard::default();
        let mut press = |(row, column)| keyboard.set_key(row, column, true);
        for (position, is_shifted) in self.pressed.iter().filter_map(|key| position(*key)) {
            press(position);
            if is_shifted {
                press(SHIFT);
            }
        }
        if self.is_kana_locked {
            press(KANA);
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
            assert_eq!(Some((expected, false)), position(key), "{key:?}");
        }
        assert_eq!(None, position(KeyCode::F11));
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
            assert_eq!(keyboard(expected), host.state(), "{key:?}, {is_pressed}");
        }

        host.set_connected(false);
        assert_eq!(keyboard(&[]), host.state());
    }

    /// The KANA key remains down until it is pressed again.
    #[test]
    fn kana_lock() {
        let mut host = HostKeyboard::default();
        for (is_pressed, expected) in
            [(true, &[KANA][..]), (false, &[KANA]), (true, &[]), (false, &[])]
        {
            assert!(host.set_key(KeyCode::CapsLock, is_pressed));
            assert_eq!(keyboard(expected), host.state());
        }
    }

    /// Other keys are left to the interface.
    #[test]
    fn unmapped_keys() {
        let mut host = HostKeyboard::default();
        assert!(!host.set_key(KeyCode::F11, true));
        assert_eq!(keyboard(&[]), host.state());
    }
}
