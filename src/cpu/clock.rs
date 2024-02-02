use derive_more::{Add, AddAssign, Sub, SubAssign};

/// A unit of time corresponding to one CPU clock edge,
/// or half of a clock cycle.
#[derive(Add, AddAssign, Clone, Copy, Debug, Default, PartialEq, Sub, SubAssign)]
pub struct ClockEdges(pub usize);

impl ClockEdges {
    pub fn from_cycles(cycles: usize) -> Self {
        ClockEdges(cycles * 2)
    }
}

/// A clock tick represents a synchronization point at a boundary between CPU time units.
#[derive(PartialEq, Clone, Copy)]
pub(crate) enum ClockTick {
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
#[derive(PartialEq)]
pub enum ClockEdge {
    // A rising edge occurs at the beginning of a clock cycle
    Rising,
    // A falling edge occurs in the middle of a clock cycle
    Falling,
}

/// Represents a CPU clock, tracking time in terms of machine cycles and clock cycles within an instruction cycle.
#[derive(PartialEq)]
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

// TODO: unit tests
