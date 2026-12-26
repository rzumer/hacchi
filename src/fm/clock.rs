//! The clocks of a YM2203, and the circuits that bring the writes of the processor to them.

/// A combination of the divisions of φM for the internal clock of the FM part and for the clock of the SSG (manual,
/// table 3-3, p. 20).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Division {
    /// 1/6 and 1/4.
    Sixth,
    /// 1/3 and 1/2.
    Third,
    /// 1/2 and 1/1.
    Half,
}

impl Division {
    /// Returns the period of the internal clock, in periods of φM.
    pub fn period(self) -> u64 {
        match self {
            Division::Sixth => 6,
            Division::Third => 3,
            Division::Half => 2,
        }
    }

    /// Returns the half periods of φM in which the prescaler sends pulses to the master and to the slave of the
    /// flip-flop that generates the internal clock, in a cycle of 6 that begins with bit 0.
    fn pulses(self) -> [u8; 2] {
        match self {
            Division::Sixth => [0b000110, 0b100000],
            Division::Third => [0b010010, 0b001001],
            Division::Half => [0b010101, 0b101010],
        }
    }
}

/// A request that a write makes. It goes through two flip-flops on φM, so the circuit that waits for it sees it two
/// periods later, then clears it.
#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
struct Request {
    is_pending: bool,
    flip_flops: [bool; 2],
}

impl Request {
    /// Clocks the flip-flops, at the beginning of a period.
    fn clock(&mut self) {
        self.flip_flops = [self.is_pending, self.flip_flops[0]];
    }

    fn output(&self) -> bool {
        self.flip_flops[1]
    }

    /// Makes the request, which lasts longer than the write does, unless it is being cleared.
    fn update(&mut self, is_write: bool, is_clear: bool) {
        self.is_pending = !is_clear && (self.is_pending || is_write);
    }

    fn is_idle(&self) -> bool {
        !self.is_pending && self.flip_flops == [false; 2]
    }
}

/// The prescaler, which divides φM for the SSG and selects the division of the internal clock.
#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Prescaler {
    selection: Request,
    /// The bits that addresses 2E and 2F set. The latter prevails.
    is_third: bool,
    is_half: bool,
    /// The position in a cycle of 4 periods.
    position: u8,
}

impl Prescaler {
    pub fn division(&self) -> Division {
        match (self.is_half, self.is_third) {
            (true, _) => Division::Half,
            (false, true) => Division::Third,
            (false, false) => Division::Sixth,
        }
    }

    /// Begins a period.
    pub fn clock(&mut self, is_reset: bool) {
        self.position = if is_reset { 0 } else { (self.position + 1) % 4 };
        self.selection.clock();
    }

    /// Selects a division in the middle of a period, given the latch of the bus. Every address makes a request, and is
    /// only compared with those of the prescaler when the request arrives.
    pub fn select(&mut self, latch: u8, is_address: bool, is_reset: bool) {
        let is_selecting = self.selection.output();
        self.selection.update(is_address, is_selecting);
        match latch {
            _ if is_reset => (self.is_third, self.is_half) = (false, false),
            0x2D if is_selecting => self.is_half = false,
            0x2E if is_selecting => self.is_third = true,
            0x2F if is_selecting => (self.is_third, self.is_half) = (false, true),
            _ => {}
        }
    }

    /// Returns the level of the clock of the SSG in a half of the current period.
    pub fn ssg_clock(&self, is_second_half: bool) -> bool {
        match self.division() {
            Division::Sixth => self.position & 2 != 0,
            Division::Third => self.position & 1 != 0,
            Division::Half => is_second_half,
        }
    }

    pub fn is_idle(&self) -> bool {
        self.selection.is_idle()
    }
}

/// The generator of the internal clock. It is a flip-flop that changes on every pulse of the prescaler.
#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct InternalClock {
    /// The half period of φM, in a cycle of 6 that only begins 3 periods after a reset does.
    phase: i8,
    /// The pulse of the master of the flip-flop, which is also the clock of the serial output, φS.
    is_master_pulse: bool,
    /// Whether the master is ready for the next change of the slave.
    is_ready: bool,
    is_high: bool,
}

/// What the generator of the internal clock does in half a period of φM.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Event {
    RisingEdge,
    FallingEdge,
    /// φS rises again before the internal clock changes, since the division has.
    RepeatedSerialClock,
}

impl InternalClock {
    pub fn is_high(&self) -> bool {
        self.is_high
    }

    /// Restarts the clock when a reset begins, and returns whether this makes it fall.
    pub fn reset(&mut self) -> bool {
        std::mem::replace(self, Self { phase: -6, ..Self::default() }).is_high
    }

    /// Runs half a period of φM.
    pub fn run_half_period(&mut self, division: Division) -> Option<Event> {
        let [master, slave] = division.pulses();
        let phase = self.phase;
        self.phase = if phase == 5 { 0 } else { phase + 1 };
        let is_pulse = |pulses: u8| phase >= 0 && pulses >> phase & 1 != 0;

        let was_master_pulse = std::mem::replace(&mut self.is_master_pulse, is_pulse(master));
        if self.is_master_pulse {
            let was_ready = std::mem::replace(&mut self.is_ready, true);
            return (was_ready && !was_master_pulse).then_some(Event::RepeatedSerialClock);
        }
        if !(is_pulse(slave) && std::mem::take(&mut self.is_ready)) {
            return None;
        }
        self.is_high = !self.is_high;
        Some(if self.is_high { Event::RisingEdge } else { Event::FallingEdge })
    }
}

/// The circuit that loads a register of the FM part from the latch of the bus, once the internal clock has taken the
/// request of the write.
#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct WriteStrobe {
    request: Request,
    /// The two bits of a shift register, which its input reaches on a rising edge and its output on a falling edge.
    inputs: [bool; 2],
    outputs: [bool; 2],
}

impl WriteStrobe {
    /// Begins a period of φM.
    pub fn clock(&mut self) {
        self.request.clock();
    }

    /// Makes the request during a write, in the middle of a period.
    pub fn request(&mut self, is_write: bool) {
        self.request.update(is_write, self.outputs[0]);
    }

    pub fn rising_edge(&mut self) {
        self.inputs = [self.request.output(), self.outputs[0]];
    }

    /// Returns whether the register is loaded on this falling edge.
    pub fn falling_edge(&mut self) -> bool {
        self.outputs = self.inputs;
        self.outputs[1]
    }

    pub fn is_idle(&self) -> bool {
        self.request.is_idle() && self.inputs == [false; 2] && self.outputs == [false; 2]
    }
}
