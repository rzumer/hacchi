use derive_more::{Add, AddAssign, Sub, SubAssign};
use std::fmt;

/// A unit of time corresponding to one CPU clock edge,
/// or half of a clock cycle.
#[derive(Add, AddAssign, Clone, Copy, Debug, Default, PartialEq, Sub, SubAssign)]
pub struct ClockEdges(pub usize);

impl ClockEdges {
    /// Returns a new `ClockEdges` instance from the given number of clock cycles.
    pub fn from_cycles(cycles: usize) -> Self {
        ClockEdges(cycles * 2)
    }

    /// Returns a tuple of the number of cycles in self along with
    /// a boolean indicating whether there is an edge remaining.
    pub fn to_cycles(&self) -> (usize, bool) {
        (self.0 / 2, self.0 % 2 != 0)
    }
}

/// A clock tick represents a synchronization point at a boundary between CPU time units.
#[derive(Debug, PartialEq, Clone, Copy)]
pub enum ClockTick {
    /// A clock edge tick represents a half clock cycle step.
    /// It may occur on the rising or falling edge of a CPU clock cycle.
    ClockEdge,
    /// A clock cycle tick represents a clock cycle boundary.
    /// It occurs on the rising edge of a CPU clock cycle.
    ClockCycle,
    /// A machine cycle tick represents a machine cycle boundary.
    MachineCycle,
    /// An instruction cycle tick represents an instruction fetch-decode-execute cycle boundary.
    InstructionCycle,
}

/// Represents an edge of a CPU clock cycle.
#[derive(Debug, PartialEq)]
pub enum ClockEdge {
    // A rising edge occurs at the beginning of a clock cycle
    Rising,
    // A falling edge occurs in the middle of a clock cycle
    Falling,
}

/// Represents a CPU clock, tracking time in terms of machine cycles and clock cycles within an instruction cycle.
#[derive(Debug, PartialEq)]
pub(crate) struct Clock {
    /// The machine cycle (M cycle) within the current instruction cycle
    pub machine_cycle: u8,
    /// The clock cycle (T state) within the current machine cycle
    pub clock_cycle: u8,
    /// The clock edge (half cycle) within the current clock cycle
    pub clock_edge: ClockEdge,
}

impl Clock {
    /// Updates the clock based on the given tick and returns the number of clock edges elapsed since the last update,
    /// which is 1 when ticking a single clock edge or to the next clock period from a falling edge, and 2 otherwise.
    /// Thus, ticks occurring at overlapping boundaries should call the function once with the largest applicable unit.
    pub fn tick(&mut self, tick: ClockTick) -> ClockEdges {
        // Determine whether this tick will advance the clock by one or two clock edges.
        let edges = if self.clock_edge == ClockEdge::Rising && tick != ClockTick::ClockEdge {
            ClockEdges(2)
        } else {
            ClockEdges(1)
        };

        match tick {
            ClockTick::ClockEdge => {
                // Advance the clock by half a cycle, incrementing the cycle count on the rising edge.
                match &self.clock_edge {
                    ClockEdge::Rising => {
                        self.clock_edge = ClockEdge::Falling;
                    }
                    ClockEdge::Falling => {
                        self.clock_cycle += 1;
                        self.clock_edge = ClockEdge::Rising;
                    }
                };
            }
            ClockTick::ClockCycle => {
                // Advance the clock to the next cycle, resetting the edge.
                self.clock_cycle += 1;
                self.clock_edge = ClockEdge::Rising;
            }
            ClockTick::MachineCycle => {
                // Advance the clock to the next machine cycle, resetting the edge and the clock cycle.
                self.machine_cycle += 1;
                self.clock_cycle = 1;
                self.clock_edge = ClockEdge::Rising;
            }
            ClockTick::InstructionCycle => {
                // Reset the clock to mark the start of a new instruction cycle.
                self.reset();
            }
        }

        edges
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

impl Default for Clock {
    fn default() -> Self {
        Clock {
            machine_cycle: 1,
            clock_cycle: 1,
            clock_edge: ClockEdge::Rising,
        }
    }
}

impl fmt::Display for Clock {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(
            f,
            "M{}T{} ({})",
            self.machine_cycle,
            self.clock_cycle,
            match self.clock_edge {
                ClockEdge::Rising => "↑",
                ClockEdge::Falling => "↓",
            }
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_clock_edges_from_cycles() {
        assert_eq!(ClockEdges::from_cycles(1), ClockEdges(2));
        assert_eq!(ClockEdges::from_cycles(2), ClockEdges(4));
    }

    #[test]
    fn test_clock_edges_to_cycles() {
        assert_eq!(ClockEdges(2).to_cycles(), (1, false));
        assert_eq!(ClockEdges(3).to_cycles(), (1, true));
        assert_eq!(ClockEdges(4).to_cycles(), (2, false));
    }

    #[test]
    fn test_clock_edge_tick() {
        let mut clock = Clock::default();
        assert_eq!(clock.tick(ClockTick::ClockEdge), ClockEdges(1));
        assert_eq!(clock.tick(ClockTick::ClockEdge), ClockEdges(1));
    }

    #[test]
    fn test_clock_cycle_tick() {
        let mut clock = Clock::default();
        assert_eq!(clock.tick(ClockTick::ClockCycle), ClockEdges(2));
        assert_eq!(clock.tick(ClockTick::ClockCycle), ClockEdges(2));
    }

    #[test]
    fn test_machine_cycle_tick() {
        let mut clock = Clock::default();
        assert_eq!(clock.tick(ClockTick::MachineCycle), ClockEdges(2));
        assert_eq!(clock.tick(ClockTick::MachineCycle), ClockEdges(2));
    }

    #[test]
    fn test_instruction_cycle_tick() {
        let mut clock = Clock::default();
        assert_eq!(clock.tick(ClockTick::InstructionCycle), ClockEdges(2));
        assert_eq!(clock.tick(ClockTick::InstructionCycle), ClockEdges(2));
    }

    #[test]
    fn test_clock_cycle_tick_on_falling_edge() {
        let mut clock = Clock::default();
        clock.clock_edge = ClockEdge::Falling;
        assert_eq!(clock.tick(ClockTick::ClockCycle), ClockEdges(1));
    }

    #[test]
    fn test_machine_cycle_tick_on_falling_edge() {
        let mut clock = Clock::default();
        clock.clock_edge = ClockEdge::Falling;
        assert_eq!(clock.tick(ClockTick::MachineCycle), ClockEdges(1));
    }

    #[test]
    fn test_instruction_cycle_tick_on_falling_edge() {
        let mut clock = Clock::default();
        clock.clock_edge = ClockEdge::Falling;
        assert_eq!(clock.tick(ClockTick::InstructionCycle), ClockEdges(1));
    }

    #[test]
    fn test_clock_reset() {
        let mut clock = Clock::default();
        clock.tick(ClockTick::ClockEdge);
        clock.reset();
        assert_eq!(clock, Clock::default());
    }
}
