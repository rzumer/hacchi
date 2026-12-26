//! The SSG (software-controlled sound generator) of a YM2203, which has three tone generators, a noise generator and an
//! envelope generator. It is compatible with a YM2149 (manual, p. 1), but its clock comes from the prescaler.

/// The numbers of the registers (manual, table 2-2, p. 14).
mod register {
    pub const NOISE_PERIOD: usize = 0x6;
    pub const MIXER: usize = 0x7;
    pub const VOLUMES: usize = 0x8;
    pub const ENVELOPE_PERIOD: usize = 0xB;
    pub const ENVELOPE_SHAPE: usize = 0xD;
    pub const PORTS: usize = 0xE;
}

/// The bits that each register has.
const IMPLEMENTED_BITS: [u8; 16] = [
    0xFF, 0x0F, 0xFF, 0x0F, 0xFF, 0x0F, 0x1F, 0xFF, 0x1F, 0x1F, 0x1F, 0xFF, 0xFF, 0x0F, 0xFF, 0xFF,
];

/// The bits of the mixer that turn the first port into an output, and the tone and the noise of the first channel off.
/// Those of the next ports and channels follow.
mod mixer {
    pub const TONE_OFF: u8 = 1 << 0;
    pub const NOISE_OFF: u8 = 1 << 3;
    pub const OUTPUT: u8 = 1 << 6;
}

/// The bit of a volume that selects the level of the envelope rather than that of the other four bits.
const ENVELOPE_VOLUME: u8 = 1 << 4;

/// The bits of the shape of the envelope (manual, p. 43).
mod shape {
    pub const HOLD: u8 = 1 << 0;
    pub const ALTERNATE: u8 = 1 << 1;
    pub const ATTACK: u8 = 1 << 2;
    pub const CONTINUE: u8 = 1 << 3;
}

/// The voltages of the 32 levels, relative to a silent output. The 16 volumes are the odd levels (manual, figure 3-6,
/// p. 47). jotego measured them in steps of 5 mV (first sheet), so the lowest ones are only approximate. His
/// measurements of two chips with a load of 1 kΩ (sheet "dc") differ by 7 % or 5 mV at most. No measurement of the even
/// levels is known, which only the envelope has. They are assumed to be halfway between their neighbors on a
/// logarithmic scale, since the steps in the figure are logarithmic, and level 0 to be silent.
const VOLTAGES: [f32; 32] = [
    0.000, 0.005, 0.007, 0.010, 0.012, 0.015, 0.019, 0.024, 0.029, 0.034, 0.041, 0.049, 0.058,
    0.068, 0.082, 0.098, 0.116, 0.137, 0.157, 0.181, 0.214, 0.254, 0.297, 0.347, 0.412, 0.489,
    0.564, 0.650, 0.777, 0.929, 1.072, 1.237,
];

#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
struct Tone {
    count: u16,
    /// Whether the count was below the end of the half period when it was last compared.
    is_counting: bool,
    is_high: bool,
}

#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
struct Noise {
    count: u8,
    /// Whether the count reached the end of the period while the clock was low.
    is_period_over: bool,
    /// A shift register of 17 bits, whose last bit is the inverse of the output.
    register: u32,
}

/// The position of the envelope in its shape, which is made of ramps of 32 steps.
#[derive(Clone, Copy, Debug, Default)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
struct Ramp {
    step: u8,
    /// Whether the first ramp is over.
    is_repeated: bool,
    /// Whether the ramp goes the other way from the first one.
    is_reversed: bool,
}

impl Ramp {
    fn next(self, shape: u8) -> Self {
        if self.step < 31 {
            return Self { step: self.step + 1, ..self };
        }
        Self {
            step: if shape & shape::HOLD != 0 { 31 } else { 0 },
            is_repeated: true,
            is_reversed: self.is_reversed != (shape & shape::ALTERNATE != 0),
        }
    }

    fn level(self, shape: u8) -> u8 {
        if self.is_repeated && shape & shape::CONTINUE == 0 {
            0
        } else if self.is_reversed == (shape & shape::ATTACK != 0) {
            31 - self.step
        } else {
            self.step
        }
    }
}

#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
struct Envelope {
    count: u16,
    /// Whether the count reached the end of the period, so that the next step is due when the counter runs again.
    is_step_due: bool,
    ramp: Ramp,
    /// The position before the step that the last rising edge of the clock made, for as long as the clock is high.
    previous_ramp: Option<Ramp>,
    /// Whether a write of the shape is to restart the envelope.
    is_restart_requested: bool,
    /// Whether the last rising edge of the clock took this request. Until the next one, a write cannot make another.
    is_restarting: bool,
}

impl Envelope {
    /// Steps and counts, once every 4 clock cycles.
    fn count(&mut self, period: u16, shape: u8) {
        if std::mem::take(&mut self.is_step_due)
            && !(self.ramp.is_repeated && shape & shape::HOLD != 0)
        {
            self.previous_ramp = Some(self.ramp);
            self.ramp = self.ramp.next(shape);
        }
        if std::mem::take(&mut self.is_restart_requested) {
            self.is_restarting = true;
            self.count = 0;
        } else if u32::from(self.count) + 1 >= u32::from(period) {
            self.is_step_due = true;
            self.count = 0;
        } else {
            self.count += 1;
        }
    }
}

/// The SSG. The registers reset to 0, but the counters and the outputs of the tones go on from where they were.
#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Ssg {
    registers: [u8; 16],
    /// The register that the last address selected, unless it belongs to the FM part.
    selected: Option<usize>,
    clock: bool,
    /// The position in a sequence of 8 clock cycles, over which the generators take turns.
    turn: u8,
    tones: [Tone; 3],
    noise: Noise,
    envelope: Envelope,
    /// The levels of the three channels, from 0 to 31.
    levels: [u8; 3],
}

impl Ssg {
    /// Resets the registers. This lasts for as long as IC is low, during which the clock is held low as well.
    pub fn reset(&mut self) {
        self.registers = [0; 16];
        self.selected = None;
        self.envelope.is_restart_requested = true;
        self.envelope.is_restarting = false;
        // The noise restarts from this value, unless it was about to take its turn.
        if self.turn != 6 {
            self.noise.register = 0;
        }
        self.update_levels();
    }

    pub fn select(&mut self, address: u8) {
        self.selected = Some(address.into()).filter(|&register| register < self.registers.len());
    }

    /// Runs half a period of φM, given the level of the clock and the data on the bus during a write. The registers
    /// follow this data for as long as the write lasts (manual, p. 9).
    pub fn run_half_period(&mut self, clock: bool, data: Option<u8>) {
        let is_rising_edge = clock && !self.clock;
        if is_rising_edge {
            self.rising_edge();
        } else if !clock {
            self.envelope.previous_ramp = None;
        }
        self.clock = clock;

        if let (Some(data), Some(register)) = (data, self.selected) {
            self.registers[register] = data & IMPLEMENTED_BITS[register];
            if register == register::ENVELOPE_SHAPE {
                self.envelope.is_restart_requested |= !self.envelope.is_restarting;
                // A step that is in progress ends according to the new shape.
                if let Some(ramp) = self.envelope.previous_ramp {
                    self.envelope.ramp = ramp.next(data);
                }
            }
        }

        self.noise.is_period_over |=
            !clock && self.noise.count + 1 >= self.registers[register::NOISE_PERIOD];
        if is_rising_edge || data.is_some() {
            self.update_levels();
        }
    }

    fn rising_edge(&mut self) {
        self.envelope.is_restarting = false;
        if self.envelope.is_restart_requested {
            self.envelope.ramp = Ramp::default();
            self.envelope.is_step_due = false;
        }

        let is_noise_due = std::mem::take(&mut self.noise.is_period_over);
        match self.turn {
            0 | 4 => {
                for tone in &mut self.tones {
                    if tone.is_counting {
                        tone.count += 1;
                    } else {
                        tone.count = 0;
                        tone.is_high = !tone.is_high;
                    }
                }
                let period = self.period(register::ENVELOPE_PERIOD);
                self.envelope.count(period, self.registers[register::ENVELOPE_SHAPE]);
            }
            turn => {
                let channel = usize::from(3 - turn % 4);
                let period = self.period(2 * channel);
                let tone = &mut self.tones[channel];
                tone.is_counting = tone.count + 1 < period;
            }
        }
        if self.turn == 6 {
            let Noise { count, register, .. } = &mut self.noise;
            if is_noise_due {
                let feedback = (*register >> 16 ^ *register >> 13) & 1 != 0 || *register == 0;
                *register = (*register << 1 | u32::from(feedback)) & 0x1_FFFF;
            }
            let is_over = *count + 1 >= self.registers[register::NOISE_PERIOD];
            *count = if is_over { 0 } else { *count + 1 };
        }
        self.turn = (self.turn + 1) % 8;
    }

    /// Returns a period of 16 bits.
    fn period(&self, register: usize) -> u16 {
        u16::from_le_bytes([self.registers[register], self.registers[register + 1]])
    }

    fn update_levels(&mut self) {
        let mixer = self.registers[register::MIXER];
        let is_noise_high = self.noise.register >> 16 == 0;
        self.levels = std::array::from_fn(|channel| {
            let is_tone_on = self.tones[channel].is_high || mixer & mixer::TONE_OFF << channel != 0;
            let is_noise_on = is_noise_high || mixer & mixer::NOISE_OFF << channel != 0;
            let volume = self.registers[register::VOLUMES + channel];
            if !(is_tone_on && is_noise_on) {
                0
            } else if volume & ENVELOPE_VOLUME != 0 {
                self.envelope.ramp.level(self.registers[register::ENVELOPE_SHAPE])
            } else {
                2 * volume + 1
            }
        });
    }

    pub fn levels(&self) -> [u8; 3] {
        self.levels
    }

    /// Returns the value of a port, if it is an output.
    pub fn output(&self, port: usize) -> Option<u8> {
        let is_output = self.registers[register::MIXER] & mixer::OUTPUT << port != 0;
        is_output.then(|| self.registers[register::PORTS + port])
    }

    /// Returns what software reads from the selected register, given the levels that the circuit around the chip drives
    /// on the pins of the ports, and the last byte on the bus, which remains in the bits that no register drives.
    pub fn read(&self, inputs: [u8; 2], remnant: u8) -> u8 {
        let Some(register) = self.selected else { return remnant };
        match register.checked_sub(register::PORTS) {
            Some(port) => inputs[port] & self.output(port).unwrap_or(0xFF),
            None => self.registers[register] | remnant & !IMPLEMENTED_BITS[register],
        }
    }

    pub fn voltages(&self) -> [f32; 3] {
        self.levels.map(|level| VOLTAGES[usize::from(level)])
    }
}
