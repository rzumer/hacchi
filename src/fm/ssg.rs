//! The SSG (software-controlled sound generator) of a YM2203, which has three tone generators, a noise generator and an
//! envelope generator. It is compatible with a YM2149 (manual, p. 1), but its clock comes from the prescaler.

use crate::psg::common::{NoiseRegister, Ramp, Registers, Volume};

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
    register: NoiseRegister,
}

#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
struct Envelope {
    count: u16,
    /// Whether the count reached the end of the period, so that the next step is due when the counter runs again.
    is_step_due: bool,
    /// The position in the shape (manual, p. 43), whose ramps have 32 steps.
    ramp: Ramp<31>,
    /// The position before the step that the last rising edge of the clock made, for as long as the clock is high.
    previous_ramp: Option<Ramp<31>>,
    /// Whether a write of the shape is to restart the envelope.
    is_restart_requested: bool,
    /// Whether the last rising edge of the clock took this request. Until the next one, a write cannot make another.
    is_restarting: bool,
}

impl Envelope {
    /// Steps and counts, once every 4 clock cycles.
    fn count(&mut self, period: u16, shape: u8) {
        if std::mem::take(&mut self.is_step_due) && !self.ramp.is_held(shape) {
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
    registers: Registers,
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
        self.registers = Registers::default();
        self.envelope.is_restart_requested = true;
        self.envelope.is_restarting = false;
        // The noise restarts from this value, unless it was about to take its turn.
        if self.turn != 6 {
            self.noise.register = NoiseRegister::default();
        }
        self.update_levels();
    }

    pub fn select(&mut self, address: u8) {
        self.registers.select(address);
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

        if let Some(data) = data {
            self.registers.write(data);
            if self.registers.is_shape_selected() {
                self.envelope.is_restart_requested |= !self.envelope.is_restarting;
                // A step that is in progress ends according to the new shape.
                if let Some(ramp) = self.envelope.previous_ramp {
                    self.envelope.ramp = ramp.next(data);
                }
            }
        }

        self.noise.is_period_over |=
            !clock && self.noise.count + 1 >= self.registers.noise_period();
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
                let registers = &self.registers;
                self.envelope.count(registers.envelope_period(), registers.envelope_shape());
            }
            turn => {
                let channel = usize::from(3 - turn % 4);
                let period = self.registers.tone_period(channel);
                let tone = &mut self.tones[channel];
                tone.is_counting = tone.count + 1 < period;
            }
        }
        if self.turn == 6 {
            let Noise { count, register, .. } = &mut self.noise;
            if is_noise_due {
                register.shift();
            }
            let is_over = *count + 1 >= self.registers.noise_period();
            *count = if is_over { 0 } else { *count + 1 };
        }
        self.turn = (self.turn + 1) % 8;
    }

    fn update_levels(&mut self) {
        let is_noise_high = self.noise.register.is_high();
        self.levels = std::array::from_fn(|channel| {
            match self.registers.volume(channel, self.tones[channel].is_high, is_noise_high) {
                Volume::Silent => 0,
                Volume::Fixed(volume) => 2 * volume + 1,
                Volume::Envelope => self.envelope.ramp.level(self.registers.envelope_shape()),
            }
        });
    }

    pub fn levels(&self) -> [u8; 3] {
        self.levels
    }

    /// Returns the value of a port, if it is an output.
    pub fn output(&self, port: usize) -> Option<u8> {
        self.registers.output(port)
    }

    /// Returns what software reads from the selected register, given the levels that the circuit around the chip drives
    /// on the pins of the ports, and the last byte on the bus, which remains in the bits that no register drives.
    pub fn read(&self, inputs: [u8; 2], remnant: u8) -> u8 {
        self.registers.read(inputs, remnant).unwrap_or(remnant)
    }

    pub fn voltages(&self) -> [f32; 3] {
        self.levels.map(|level| VOLTAGES[usize::from(level)])
    }
}
