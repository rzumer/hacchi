//! An emulator of the General Instrument AY-3-8910, a programmable sound generator that has three tone generators,
//! a noise generator, an envelope generator and two I/O ports.
//!
//! Comments refer to the data manual: General Instrument, "AY-3-8910/8912 Programmable Sound Generator Data Manual",
//! February 1979. It only gives the frequencies. This emulator follows the circuit that deathsoft drew from
//! a photograph of the die (<https://github.com/lvd2/ay-3-8910_reverse_engineered>), and had the same levels as lvd's
//! model of this circuit, at each edge of the clock, when both ran the same random accesses and resets.
//!
//! The differences from the SSG of a YM2203 (see [`crate::fm`]) that software can notice are:
//! - The envelope has 16 steps rather than 32, which last twice as long.
//! - A write takes effect at once, and a reset also restarts the generators.
//! - The bits that a register does not have are read as 0. A test program that writes 1F to register 1 reads 0F
//!   back from this chip (<http://blog.tynemouthsoftware.co.uk/2023/01/>). In the circuit, the internal bus
//!   keeps these bits after a write, until software selects a register again. They are assumed to fade before that.
//!
//! An envelope with a period of 0 is as fast as one with a period of 1, like a tone. MAME has it twice as fast, which
//! does not agree with the circuit.

pub(crate) mod common;

use common::{NoiseRegister, Ramp, Registers, Volume};

/// The voltages of the 16 levels, relative to a silent output. The outputs are transistors of 15 sizes that supply
/// a current, so these depend on the load. Couriersud measured them with a load of 983 Ω (`ay8910.cpp` of
/// <https://github.com/mamedev/mame>).
const VOLTAGES: [f32; 16] = [
    0.0000, 0.0106, 0.0150, 0.0222, 0.0320, 0.0466, 0.0665, 0.1039, 0.1237, 0.1986, 0.2803, 0.3548,
    0.4702, 0.6030, 0.7530, 0.9250,
];

/// The positions in a sequence of 8 clock cycles at which the generators compare their counts with their periods, and
/// at which they count. The first one is on the third rising edge after a reset.
const COMPARISON: u8 = 3;
const COUNT: u8 = 4;

/// What the circuit around the chip has it do, with the signals BDIR, BC2 and BC1 (data manual, p. 14).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub enum Function {
    #[default]
    Inactive,
    /// The chip drives the selected register on the bus.
    Read,
    /// The selected register follows the bus.
    Write,
    /// The bus selects a register.
    LatchAddress,
}

/// The counter of a generator, and the flip-flop that changes whenever the count reaches the end of the period. This is
/// the output of a tone. The noise and the envelope only advance when it rises.
#[derive(Clone, Debug)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
struct Counter {
    count: u16,
    /// Whether the count is held at 0 until its next step.
    is_held: bool,
    is_high: bool,
}

impl Default for Counter {
    /// Returns a counter that was just reset.
    fn default() -> Self {
        Self { count: 0, is_held: true, is_high: true }
    }
}

impl Counter {
    /// Compares the count with the period. Returns whether the flip-flop rises.
    fn compare(&mut self, period: u16) -> bool {
        if self.is_held || self.count < period {
            return false;
        }
        *self = Self { count: 0, is_held: true, is_high: !self.is_high };
        self.is_high
    }

    fn count(&mut self) {
        self.count += 1;
        self.is_held = false;
    }
}

/// An AY-3-8910.
///
/// The circuit around the chip sets the levels of its inputs, then runs it for as long as they last with [`Self::run`].
/// Periods end with a rising edge of the clock.
#[derive(Clone, Debug)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Ay38910 {
    function: Function,
    /// The levels of the bus.
    data: u8,
    is_reset: bool,
    registers: Registers,
    /// The position in a sequence of 8 clock cycles.
    position: u8,
    tones: [Counter; 3],
    noise: Counter,
    noise_register: NoiseRegister,
    envelope: Counter,
    /// The position in the shape of the envelope (data manual, p. 26), whose ramps have 16 steps.
    ramp: Ramp<15>,
    /// The levels of the three channels, from 0 to 15.
    levels: [u8; 3],
}

impl Default for Ay38910 {
    /// Returns a chip that was just reset. Its state is not defined when it is powered on.
    fn default() -> Self {
        Self {
            function: Function::default(),
            data: 0,
            is_reset: false,
            registers: Registers::default(),
            position: 0,
            tones: Default::default(),
            noise: Counter::default(),
            noise_register: NoiseRegister::default(),
            envelope: Counter::default(),
            ramp: Ramp::default(),
            levels: [0; 3],
        }
    }
}

impl Ay38910 {
    /// Sets the levels of the bus control signals and of the bus.
    pub fn set_bus(&mut self, function: Function, data: u8) {
        let was_writing_shape = self.is_writing_shape();
        self.function = function;
        self.data = data;
        if self.is_reset {
            return;
        }
        match function {
            Function::LatchAddress => self.registers.select(data),
            Function::Write => self.registers.write(data),
            Function::Inactive | Function::Read => {}
        }
        if was_writing_shape || self.is_writing_shape() {
            self.restart_envelope();
        }
        if function == Function::Write {
            // A shorter period can end at once.
            if self.position == COMPARISON {
                self.compare();
            }
            self.update_levels();
        }
    }

    /// Sets the level of RESET, which resets the chip while it is active.
    pub fn set_reset(&mut self, is_active: bool) {
        if is_active {
            let Self { function, data, .. } = *self;
            *self = Self { function, data, is_reset: true, ..Self::default() };
        } else {
            self.is_reset = false;
            // The chip still latches an address that is on the bus.
            self.set_bus(self.function, self.data);
        }
    }

    /// Returns the byte that the chip drives on the bus, given the levels that the circuit around it drives on the pins
    /// of the two ports, with `1` for those that it does not drive, which have pull-up resistors.
    pub fn read(&self, inputs: [u8; 2]) -> Option<u8> {
        if self.function == Function::Read {
            self.registers.read(inputs, 0)
        } else {
            None
        }
    }

    /// Returns the voltages of the analog outputs A, B and C, relative to those of silent channels.
    pub fn analog_outputs(&self) -> [f32; 3] {
        self.levels.map(|level| VOLTAGES[usize::from(level)])
    }

    /// Runs the chip with constant inputs for the given number of periods of its clock, or until an analog output
    /// changes. Returns the number of periods that have passed.
    pub fn run(&mut self, periods: u64) -> u64 {
        if self.is_reset {
            return periods;
        }
        let levels = self.levels;
        let mut elapsed = 0;
        while elapsed < periods && self.levels == levels {
            self.position = (self.position + 1) % 8;
            elapsed += 1;
            match self.position {
                COMPARISON => {
                    self.compare();
                    self.update_levels();
                }
                COUNT => {
                    for counter in
                        self.tones.iter_mut().chain([&mut self.noise, &mut self.envelope])
                    {
                        counter.count();
                    }
                }
                _ => {}
            }
        }
        elapsed
    }

    fn compare(&mut self) {
        for (channel, tone) in self.tones.iter_mut().enumerate() {
            tone.compare(self.registers.tone_period(channel));
        }
        if self.noise.compare(self.registers.noise_period().into()) {
            self.noise_register.shift();
        }
        if self.is_writing_shape() {
            self.restart_envelope();
        }
        let shape = self.registers.envelope_shape();
        if self.envelope.compare(self.registers.envelope_period()) && !self.ramp.is_held(shape) {
            self.ramp = self.ramp.next(shape);
        }
    }

    fn is_writing_shape(&self) -> bool {
        self.function == Function::Write && self.registers.is_shape_selected()
    }

    /// Restarts the envelope, which a write of its shape does for as long as it lasts.
    fn restart_envelope(&mut self) {
        // The flip-flops of the counter have already taken their next values in the second half of the 8 clock cycles.
        // Bit 0 keeps its value then, as it does not depend on another bit.
        self.envelope = if self.position >= COUNT {
            Counter { count: self.envelope.count & 1, is_held: false, is_high: true }
        } else {
            Counter::default()
        };
        self.ramp = Ramp::default();
    }

    fn update_levels(&mut self) {
        let is_noise_high = self.noise_register.is_high();
        self.levels = std::array::from_fn(|channel| {
            match self.registers.volume(channel, self.tones[channel].is_high, is_noise_high) {
                Volume::Silent => 0,
                Volume::Fixed(volume) => volume,
                Volume::Envelope => self.ramp.level(self.registers.envelope_shape()),
            }
        });
    }
}
