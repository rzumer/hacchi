//! The game controllers of the host, which act together as a joystick on the PORT connector of a PC-8001mkIISR.

use crate::keyboard::Position;
use crate::window_manager::Event;
use gilrs::ev::filter::axis_dpad_to_button;
use gilrs::ev::AxisOrBtn;
use gilrs::{Axis, Button, Filter, Gamepad, GilrsBuilder};
use hacchi::pc8001::Keyboard;
use std::collections::HashSet;
use std::thread;
use std::time::Duration;
use winit::event_loop::EventLoopProxy;

/// The buttons of a controller that press a key of the machine, with the position of this key.
///
/// The keys are those of a home-made joystick for the PC-8001mkIISR (I/O, September 1986, p. 165): 2, 4, 6 and 8 of the
/// numeric keypad for the directions, X or SPACE for one button, and Z or RETURN for the other, chosen with switches.
/// Here, each of these four keys has a button. The JOY-88SR, which was sold for this machine, has the same ones
/// (テクノポリス, May 1985, p. 93). It can also press 1, 3, 7 and 9 for the diagonals, which press two keys here.
const BUTTONS: [(Button, Position); 8] = [
    (Button::DPadUp, (1, 0)),    // 8
    (Button::DPadDown, (0, 2)),  // 2
    (Button::DPadLeft, (0, 4)),  // 4
    (Button::DPadRight, (0, 6)), // 6
    (Button::South, (9, 6)),     // SPACE
    (Button::East, Keyboard::RETURN),
    (Button::West, (5, 0)),  // X
    (Button::North, (5, 2)), // Z
];

/// The state of the controllers.
#[derive(Default)]
pub struct Controllers {
    /// The buttons that are pressed on any of them.
    pub pressed: HashSet<Button>,
}

impl Controllers {
    /// Returns the positions of the keys that the controllers press.
    pub fn positions(&self) -> Vec<Position> {
        let pressed = BUTTONS.iter().filter(|(button, _)| self.pressed.contains(button));
        pressed.map(|(_, position)| *position).collect()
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
            for (was_pressed, (button, _)) in pressed.iter_mut().zip(BUTTONS) {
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
