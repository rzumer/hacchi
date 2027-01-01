//! The game controllers of the host, which act together as a joystick that presses keys of the machine.

use crate::keyboard::Position;
use crate::window_manager::Event;
use gilrs::ev::filter::axis_dpad_to_button;
use gilrs::ev::AxisOrBtn;
use gilrs::{Axis, Button, Filter, Gamepad, GilrsBuilder};
use hacchi::pc8001::Keyboard;
use std::collections::{HashMap, HashSet};
use std::thread;
use std::time::Duration;
use winit::event_loop::EventLoopProxy;

/// The joysticks that the controllers can act as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Joystick {
    /// The JOY-801 for the PC-8001 and the JOY-801MK for the PC-8001mkII, by スピタル産業.
    ///
    /// They have a stick with switches for 2, 4, 6 and 8 of the numeric keypad, and two buttons. The keyboard works
    /// while they are connected (I/O, July 1983, p. 401, <https://archive.org/details/Io19837/page/n404>). The buttons of
    /// the JOY-801MK press SPACE and RETURN (I/O, January 1984, p. 200,
    /// <https://archive.org/details/Io19841/page/n201>), and those of the JOY-801 are taken to do the same.
    ///
    /// The JOY-801MK goes between the keyboard and the main board of the computer. Its board only has connectors on the
    /// photograph of an owner (<http://www5f.biglobe.ne.jp/~apaslothy/cgi_bin/adiary/adiary.cgi/073>), so the contacts
    /// are taken to be in parallel with those of the keys. The JOY-801 is taken to be connected in the same way.
    Joy801,
    /// A joystick on the PORT connector of the PC-8001mkIISR, as described for [`BUTTONS`].
    Port,
}

impl Joystick {
    /// Returns whether the joystick can press the key at the given position.
    pub fn has_key(self, position: Position) -> bool {
        const JOY_801: [Position; 6] = [(0, 2), (0, 4), (0, 6), (1, 0), (9, 6), Keyboard::RETURN]; // 2, 4, 6, 8, SPACE, RETURN

        self == Self::Port || JOY_801.contains(&position)
    }
}

/// The buttons of a controller, with their names in the interface, and the position of the key of the machine that each
/// one is bound to unless the user decides otherwise. The left stick also presses those of the D-pad. The names tell
/// where the buttons are, as their marks depend on the maker. The host keeps the guide button for itself.
///
/// The keys are those of a home-made joystick for the PC-8001mkIISR (I/O, September 1986, p. 165): 2, 4, 6 and 8 of the
/// numeric keypad for the directions, X or SPACE for one button, and Z or RETURN for the other, chosen with switches.
/// The JOY-88SR, which was sold for this machine, has the same ones (テクノポリス, May 1985, p. 93). Here, X, SPACE, Z
/// and RETURN have a button each, as on the エキサイター88 for the PC-8801mkII and mkIISR (advertisement of ツクモ,
/// マイコンBASICマガジン, May 1985, <https://archive.org/details/basic-1985-05/page/n30>).
///
/// A diagonal presses two keys, as with the four contacts of the home-made joystick. Most games of the PC-8001 and
/// PC-8801 series expect this, according to an owner of the β-88, an adapter for joysticks
/// (<http://www5f.biglobe.ne.jp/~apaslothy/cgi_bin/adiary/adiary.cgi/073>). An adapter for PlayStation 4 controllers
/// also has four directions on the left stick, and eight on the right one
/// (<https://pasopia700.blogspot.com/2024/07/88mk280sr.html>). The JOY-88SR and the β-88 have a switch for eight
/// directions, with which a diagonal only presses 1, 3, 7 or 9 ([`DIAGONALS`]). [`Controllers::is_eight_way`] is this
/// switch.
#[rustfmt::skip]
pub const BUTTONS: [(Button, &str, Option<Position>); 18] = [
    (Button::DPadUp, "Joystick up", Some((1, 0))), // 8
    (Button::DPadDown, "Joystick down", Some((0, 2))), // 2
    (Button::DPadLeft, "Joystick left", Some((0, 4))), // 4
    (Button::DPadRight, "Joystick right", Some((0, 6))), // 6
    (Button::South, "Bottom face button", Some((9, 6))), // SPACE
    (Button::East, "Right face button", Some(Keyboard::RETURN)),
    (Button::West, "Left face button", Some((5, 0))), // X
    (Button::North, "Top face button", Some((5, 2))), // Z
    (Button::C, "C button", None),
    (Button::Z, "Z button", None),
    (Button::LeftTrigger, "Left shoulder", None),
    (Button::RightTrigger, "Right shoulder", None),
    (Button::LeftTrigger2, "Left trigger", None),
    (Button::RightTrigger2, "Right trigger", None),
    (Button::Select, "Select button", None),
    (Button::Start, "Start button", None),
    (Button::LeftThumb, "Left stick button", None),
    (Button::RightThumb, "Right stick button", None),
];

/// The pairs of directions that press a single key of the numeric keypad with a joystick for eight directions, with the
/// name of the diagonal in the interface and the position of the key.
const DIAGONALS: [([Button; 2], &str, Position); 4] = [
    ([Button::DPadUp, Button::DPadLeft], "Joystick up left", (0, 7)), // 7
    ([Button::DPadUp, Button::DPadRight], "Joystick up right", (1, 1)), // 9
    ([Button::DPadDown, Button::DPadLeft], "Joystick down left", (0, 1)), // 1
    ([Button::DPadDown, Button::DPadRight], "Joystick down right", (0, 3)), // 3
];

/// The state of the controllers.
#[derive(Default)]
pub struct Controllers {
    /// The buttons that are pressed on any of them.
    pub pressed: HashSet<Button>,
    /// The buttons that the user has bound to another key of the machine than the default one, or to none.
    pub bindings: HashMap<Button, Option<Position>>,
    /// Whether two neighboring directions of a joystick on the PORT connector press the key of the numeric keypad
    /// between them, which is 1, 3, 7 or 9, instead of those that they are bound to.
    pub is_eight_way: bool,
}

impl Controllers {
    /// Returns the position of the key that a button is bound to, if any.
    pub fn position(&self, button: Button) -> Option<Position> {
        let default = || BUTTONS.iter().find(|(other, ..)| *other == button)?.2;
        self.bindings.get(&button).copied().unwrap_or_else(default)
    }

    /// Returns the positions of the keys that the controllers press as the given joystick.
    pub fn positions(&self, joystick: Joystick) -> Vec<Position> {
        let mut pressed = self.pressed.clone();
        let mut positions = Vec::new();
        for (directions, _, position) in DIAGONALS {
            if self.diagonal(joystick, position).is_some()
                && directions.iter().all(|button| self.pressed.contains(button))
            {
                pressed.retain(|button| !directions.contains(button));
                positions.push(position);
            }
        }
        positions.extend(pressed.iter().filter_map(|button| self.position(*button)));
        positions.retain(|position| joystick.has_key(*position));
        positions
    }

    /// Returns the buttons that are bound to the key at the given position.
    pub fn buttons(&self, position: Position) -> Vec<Button> {
        let buttons = BUTTONS.iter().map(|(button, ..)| *button);
        buttons.filter(|button| self.position(*button) == Some(position)).collect()
    }

    /// Returns the name of the diagonal of a joystick that presses the key at the given position, if any.
    pub fn diagonal(&self, joystick: Joystick, position: Position) -> Option<&'static str> {
        let is_eight_way = self.is_eight_way && joystick == Joystick::Port;
        let mut diagonals = DIAGONALS.iter().filter(|_| is_eight_way);
        diagonals.find(|(.., other)| *other == position).map(|(_, name, _)| *name)
    }

    /// Returns the bindings that differ from the default ones. Their order is always the same, so that they are only
    /// saved when they change.
    pub fn changed_bindings(&self) -> Vec<(Button, Option<Position>)> {
        let buttons = BUTTONS.iter();
        let changed = buttons.filter(|(button, _, default)| self.position(*button) != *default);
        changed.map(|(button, ..)| (*button, self.position(*button))).collect()
    }
}

/// Starts the thread that reads the controllers, and sends the buttons that are pressed and released to the event loop.
///
/// The functions of gilrs can block until a controller is unplugged, and panic when one is plugged in
/// (<https://gitlab.com/gilrs-project/gilrs/-/issues/196> and 206), so no other thread calls them. After a panic, the
/// controllers do nothing until the next launch.
pub fn start(proxy: EventLoopProxy<Event>) {
    thread::spawn(move || {
        // Force feedback writes to the controllers even if it is not used, which stops some of them after a few minutes
        // (issue 210), and the default filters drop the first push of some D-pads.
        let builder = GilrsBuilder::new().with_force_feedback(false).with_default_filters(false);
        // The host may lack support for controllers.
        let Ok(mut gilrs) = builder.build() else { return };
        let mut pressed = [false; BUTTONS.len()];
        loop {
            // The filter turns a D-pad that is a hat into buttons.
            let event = gilrs.next_event_blocking(None).filter_ev(&axis_dpad_to_button, &mut gilrs);
            let Some(event) = event else {
                // On Linux, gilrs can return without an event again and again (issue 195).
                thread::sleep(Duration::from_millis(1));
                continue;
            };
            gilrs.update(&event);
            for (was_pressed, (button, ..)) in pressed.iter_mut().zip(BUTTONS) {
                let mut controllers = gilrs.gamepads();
                let is_pressed =
                    controllers.any(|(_, controller)| presses(&controller, button, *was_pressed));
                if is_pressed != *was_pressed {
                    *was_pressed = is_pressed;
                    if proxy.send_event(Event::Button(button, is_pressed)).is_err() {
                        return;
                    }
                }
            }
        }
    });
}

/// Returns whether a controller presses a button. The left stick also presses the buttons of the D-pad once it is
/// pushed halfway, and releases them a little below that.
fn presses(controller: &Gamepad, button: Button, was_pressed: bool) -> bool {
    use Axis::{LeftStickX, LeftStickY};
    use Button::{DPadDown, DPadLeft, DPadRight, DPadUp};

    // The position of the D-pad between two opposite buttons, from -1 to 1. If it is an axis, which has a dead zone,
    // gilrs only knows one of them, whose value covers the whole axis, from 0 for left or up to 1 for right or down
    // (issue 42).
    let d_pad = |low, high| match [low, high].map(|button| controller.button_code(button)) {
        [Some(axis), None] | [None, Some(axis)] if controller.deadzone(axis).is_some() => {
            controller.state().button_data(axis).map_or(0.0, |data| 2.0 * data.value() - 1.0)
        }
        _ => f32::from(controller.is_pressed(high)) - f32::from(controller.is_pressed(low)),
    };
    // The axes of the stick go up and to the right.
    let levels = match button {
        DPadUp => [controller.value(LeftStickY), -d_pad(DPadUp, DPadDown)],
        DPadDown => [-controller.value(LeftStickY), d_pad(DPadUp, DPadDown)],
        DPadLeft => [-controller.value(LeftStickX), -d_pad(DPadLeft, DPadRight)],
        DPadRight => [controller.value(LeftStickX), d_pad(DPadLeft, DPadRight)],
        // `Gamepad::is_pressed` can give the state of another button for one that the controller does not have.
        _ => {
            let mut buttons = controller.state().buttons().filter(|(_, data)| data.is_pressed());
            let name = Some(AxisOrBtn::Btn(button));
            return buttons.any(|(code, _)| controller.axis_or_btn_name(code) == name);
        }
    };
    levels.iter().any(|level| *level > if was_pressed { 0.4 } else { 0.5 })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPACE: Position = (9, 6);
    const UP: Position = (8, 1);

    /// Buttons press the key that they are bound to, if any. The default bindings are not saved.
    #[test]
    fn bindings() {
        let mut controllers = Controllers::default();
        controllers.pressed.extend([Button::South, Button::Start]);
        assert_eq!(vec![SPACE], controllers.positions(Joystick::Port));
        assert_eq!(vec![Button::South], controllers.buttons(SPACE));

        controllers.bindings.extend([
            (Button::Start, Some(UP)),
            (Button::South, None),
            (Button::East, Some(Keyboard::RETURN)),
        ]);
        assert_eq!(vec![UP], controllers.positions(Joystick::Port));
        assert_eq!(vec![Button::Start], controllers.buttons(UP));
        assert!(controllers.buttons(SPACE).is_empty());
        let expected = vec![(Button::South, None), (Button::Start, Some(UP))];
        assert_eq!(expected, controllers.changed_bindings());
    }

    /// A diagonal presses the keys of two directions. With eight directions, it presses the key between them on the
    /// numeric keypad instead, whatever they are bound to, while a direction alone keeps its binding.
    #[test]
    fn diagonals() {
        use Button::{DPadDown, DPadLeft, DPadRight, DPadUp, South};
        let press = |controllers: &mut Controllers, buttons: &[Button]| {
            controllers.pressed = buttons.iter().copied().collect();
            let mut positions = controllers.positions(Joystick::Port);
            positions.sort();
            positions
        };
        let mut four_way = Controllers::default();
        let mut eight_way = Controllers { is_eight_way: true, ..Default::default() };
        // The digits of the numeric keypad are the first keys of the matrix.
        let digit = |digit: usize| (digit / 8, digit % 8);
        for (directions, keys, key) in [
            ([DPadDown, DPadLeft], [2, 4], 1),
            ([DPadDown, DPadRight], [2, 6], 3),
            ([DPadUp, DPadLeft], [4, 8], 7),
            ([DPadUp, DPadRight], [6, 8], 9),
        ] {
            assert_eq!(keys.map(digit).to_vec(), press(&mut four_way, &directions));
            assert_eq!(vec![digit(key)], press(&mut eight_way, &directions));
        }

        eight_way.bindings.extend([(DPadUp, Some(UP)), (DPadLeft, None)]);
        assert_eq!(vec![digit(7), SPACE], press(&mut eight_way, &[DPadUp, DPadLeft, South]));
        assert_eq!(vec![UP], press(&mut eight_way, &[DPadUp]));
        assert!(press(&mut eight_way, &[DPadLeft]).is_empty());
    }
}
