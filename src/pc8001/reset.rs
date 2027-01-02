use super::clock::CPU_EDGE;
use crate::clock::{Duration, MICROSECOND};

/// The circuit that generates the RESET signal (schematic, p. 2). The values of its resistors and capacitors come from
/// the parts list.
///
/// When the machine is powered on, the signal is active until a capacitor is charged (C81), which takes a time that
/// depends on the machine.
///
/// The reset button does not drive the signal: it clears a flip-flop (IC43) through a filter that removes its bounces
/// (R77, C98 and IC42). Once the button is released, the next opcode fetch sets the flip-flop again, and a gate (IC35)
/// compares its output with a copy that is delayed by R34 and C77, which makes a short pulse. The filter also delays
/// the release by about 3 ms (10 kΩ and 1 µF), which is left out, since releasing the button later has the same effect.
/// As a result of this circuit, holding the button does not have any effect, and neither the machine cycle that
/// precedes the reset nor the refresh of dynamic memory is disturbed, as the CPU completes an opcode fetch if its reset
/// begins there. This is presumably the purpose of the circuit: the manual of the PC-8011 expansion unit warns that the
/// contents of memory can be lost if the CPU stops refreshing it for too long (PC-8011B Expansion Unit Reference
/// Manual, p. 6-4). The first PC-8801 makes the pulse of its button with the same circuit (川村清, PC-8801 N88-BASIC
/// 解析マニュアル, 1982, p. 237).
///
/// C98 starts out discharged like C81, so the flip-flop is also cleared at power-on, and the first opcode fetch that
/// follows the power-on reset triggers the pulse as well.
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub(super) struct ResetCircuit {
    is_button_pressed: bool,
    /// Whether the flip-flop was cleared, and the pulse has yet to be triggered (IC43, inverted).
    is_armed: bool,
    /// The number of clock edges that remain in the power-on reset.
    power_on_edges: u32,
    /// The number of clock edges that remain in the pulse.
    pulse_edges: u32,
}

impl ResetCircuit {
    /// The duration of the pulse in CPU clock edges. NEC gives it as approximately 20 µs (PC-8011B Expansion Unit
    /// Reference Manual, p. 6-4).
    ///
    /// This agrees with the parts: it is the time that the output of a 74LS14 takes to bring C77 (0.22 µF) to
    /// the threshold of a 74LS27 through R34 (100 Ω), which is in the order of a third of the product of the
    /// capacitance and of the total resistance, given the resistance of the output itself.
    const PULSE_EDGES: u32 = (20 * MICROSECOND / CPU_EDGE) as u32;

    /// Returns the circuit in the state that it is in when the machine is powered on, given the duration of the reset
    /// that follows.
    pub fn new(power_on_reset: Duration) -> Self {
        Self {
            is_button_pressed: false,
            is_armed: true,
            power_on_edges: (power_on_reset / CPU_EDGE) as u32,
            pulse_edges: 0,
        }
    }

    pub fn set_button(&mut self, is_pressed: bool) {
        self.is_button_pressed = is_pressed;
        self.is_armed |= is_pressed;
    }

    /// Advances to the next edge of the CPU clock, given whether an opcode fetch has just begun.
    pub fn clock_edge(&mut self, is_fetch_starting: bool) {
        // The CPU does not fetch anything during the power-on reset. Its outputs are only undefined at the very
        // beginning, while C98 still clears the flip-flop.
        let is_fetch_starting = is_fetch_starting && self.power_on_edges == 0;
        self.power_on_edges = self.power_on_edges.saturating_sub(1);
        self.pulse_edges = self.pulse_edges.saturating_sub(1);

        if is_fetch_starting && self.is_armed && !self.is_button_pressed {
            self.is_armed = false;
            self.pulse_edges = Self::PULSE_EDGES;
        }
    }

    /// Returns the state of the RESET signal.
    pub fn is_active(&self) -> bool {
        self.power_on_edges > 0 || self.pulse_edges > 0
    }
}
