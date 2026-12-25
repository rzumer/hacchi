//! An emulator of the NEC µPD1990 serial input/output calendar and clock.
//!
//! It is based on NEC's documents from their 1983 data book, "Integrated Circuits for Consumer Use":
//! the data sheet, p. 792 to 804, and the application manual "How to use µPD1990AC", p. 1106 to 1127,
//! which is referred to as the manual.
//!
//! These describe the µPD1990AC, which the PC-8001mkII has. The PC-8001 has its predecessor, the
//! µPD1990C ("PC-8001活用研究", 1982, p. 340), whose data sheet was not found. Monthly Micom (October
//! 1979, p. 141) reproduces its pins, commands and block diagram. The only difference is that CS also
//! gates OUT ENBL, which is not emulated, since both are always active in the PC-8001.
//!
//! The manual of a board with a µPD1990C also says that this chip ignores the commands of its shift
//! register in test mode (Morrow Designs, "Wunderbus I/O Controller Technical Reference", 1981,
//! p. 37). This is not emulated either, since N-BASIC reads the time with these commands (ROM 1602)
//! and TIME$ follows the accelerated time of the test mode on a PC-8001 (I/O, April 1982, p. 228).
//!
//! The chip keeps time with a crystal oscillator, which the system drives by calling
//! [`Upd1990::tick`]. The CPU communicates with it one bit at a time through input and output ports:
//!
//! - Commands are set on C0-C2 and latched by STB. Those of group 0 (C2 = 0) control a 40-bit shift
//!   register, and those of group 1 (C2 = 1) select the frequency of the timing pulse output (TP) or
//!   the test mode. The last command of each group remains in effect.
//! - The shift register exchanges the time with the time counter as a whole, and with the CPU
//!   serially through DATA IN and DATA OUT, in synchronization with CLK.
//!
//! The documented delays and minimum durations, which are in the order of 2 to 4 µs, are left out,
//! except for the one that depends on the oscillator.

mod time;

use crate::clock::{self, Clocked, Duration};
pub use time::Time;

/// The number of stages in the frequency divider, from the oscillator down to 1 Hz.
const DIVIDER_STAGES: u32 = 15;
/// The number of stages that keep running while the time is being set.
const FREE_RUNNING_STAGES: u32 = 10;
/// The stage whose output replaces the last one in test mode, at 1024 Hz.
const TEST_STAGE: u32 = 5;

/// The operation of the shift register, as controlled by commands of group 0.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
enum RegisterMode {
    /// Register hold (000): the shift register does not change.
    Hold,
    /// Register shift (001): the shift register moves by one bit on each rising edge of CLK.
    Shift,
    /// Time set (010): the shift register is copied to the time counter, which stops.
    TimeSet,
    /// Time read (011): the time counter is copied to the shift register.
    TimeRead,
}

/// The timing pulse output, as controlled by commands of group 1.
///
/// Enri (<http://cmpslv3.stars.ne.jp/Pc80/Pcrtc.htm>) gives a pulse of 32 Hz for the register shift,
/// time set and time read commands. According to NEC, this is only the case in test mode (manual,
/// section 2-2).
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
enum PulseMode {
    /// 64 Hz (100).
    Hz64,
    /// 256 Hz (101).
    Hz256,
    /// 2048 Hz (110).
    Hz2048,
    /// Test mode (111), with a pulse of 32 Hz.
    Test,
}

/// The levels of the input pins.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Inputs {
    /// Command (C0-C2), in the lower three bits.
    pub command: u8,
    /// Strobe (STB), which latches the command.
    pub strobe: bool,
    /// Clock of the shift register (CLK).
    pub clock: bool,
    /// Data to shift into the shift register (DATA IN).
    pub data: bool,
    /// Chip select (CS), without which the strobe and the clock are ignored.
    pub chip_select: bool,
    /// Output enable (OUT ENBL), without which the data output is floating, except in test mode.
    pub output_enable: bool,
}

/// An NEC µPD1990C or µPD1990AC calendar clock.
#[derive(Clone, Debug)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Upd1990 {
    inputs: Inputs,
    register_mode: RegisterMode,
    /// The last register mode requested, which is delayed when leaving the time read mode.
    next_register_mode: RegisterMode,
    pulse_mode: PulseMode,
    shift_register: u64,
    time: Time,
    /// The frequency divider, where the least significant bit is the output of the first stage.
    divider: u32,
}

impl Default for Upd1990 {
    /// Returns a chip that was just powered on.
    ///
    /// The µPD1990C is then in test mode, which a timing pulse command must end (Monthly Micom,
    /// October 1979, p. 141; Morrow Designs, p. 37). Such a command is the first one that N-BASIC
    /// gives (ROM 164C). The rest of the state of the chip is not documented. Here, everything is
    /// zero, which is not a valid date, and the shift register is held, although the command for it
    /// would end the test mode.
    fn default() -> Self {
        Self {
            inputs: Inputs::default(),
            register_mode: RegisterMode::Hold,
            next_register_mode: RegisterMode::Hold,
            pulse_mode: PulseMode::Test,
            shift_register: 0,
            time: Time::default(),
            divider: 0,
        }
    }
}

impl Upd1990 {
    /// Returns a chip that a battery has kept running since a program last used it, so that it is not
    /// in test mode. [`Upd1990::set_time`] gives it its time. The other modes that the program left
    /// it in are not known, but the ROM of the PC-8001mkII selects them again when it starts (164C).
    pub fn with_battery() -> Self {
        Self { pulse_mode: PulseMode::Hz64, ..Self::default() }
    }

    /// Returns the time held by the time counter.
    pub fn time(&self) -> Time {
        self.time
    }

    /// Changes the time held by the time counter directly, without going through its pins.
    ///
    /// This has no effect in the time set mode, where it is dictated by the shift register.
    pub fn set_time(&mut self, time: Time) {
        // Discard the bits that the time counter does not have.
        self.time = Time::from_register(time.to_register());
        self.transfer_time();
    }

    /// Sets the levels of the input pins, which can change at any time, independently from the
    /// oscillator.
    ///
    /// They take effect at once, except for a command that ends the time read mode, which waits for
    /// [`Upd1990::tick`]. The data must be set no later than the rising edge of the clock that shifts
    /// it in.
    pub fn set_inputs(&mut self, inputs: Inputs) {
        // CS gates both signals (NEC, block diagram), so that it can cause clock edges as well.
        let is_clock_rising =
            inputs.clock && inputs.chip_select && !(self.inputs.clock && self.inputs.chip_select);
        self.inputs = inputs;

        if is_clock_rising && self.register_mode == RegisterMode::Shift {
            self.shift_register = self.shift_register >> 1 | u64::from(inputs.data) << 39;
        }

        // The command must remain stable until STB is released, although it takes effect at most
        // 4 µs after its activation (NEC, "Timing diagram for setting commands"). This suggests that
        // the latch is transparent for as long as STB is active.
        if inputs.strobe && inputs.chip_select {
            self.latch_command(inputs.command & 0x07);
        }

        self.transfer_time();
    }

    /// Advances the oscillator by one period, at a nominal frequency of 32.768 kHz.
    ///
    /// The documents do not mention which edge the chip acts on. This is not observable, since no
    /// other signal is synchronized with the oscillator.
    pub fn tick(&mut self) {
        // A command that ends the time read mode takes up to 40 µs to do so, as it is synchronized
        // with the oscillator (manual, section 2-1). We assume that it waits for the next period, or
        // 30.5 µs at most, and takes effect before the time counter advances, so that the shift
        // register keeps the previous time.
        if self.register_mode != self.next_register_mode {
            self.set_register_mode(self.next_register_mode);
        }

        self.divider = (self.divider + 1) % (1 << DIVIDER_STAGES);

        if self.pulse_mode != PulseMode::Test {
            if self.divider == 0 {
                self.time.advance();
            }
        } else if self.divider.trailing_zeros() >= TEST_STAGE {
            // OUT ENBL selects one of two test modes (manual, section 2-2).
            if self.inputs.output_enable {
                self.time.advance();
            } else {
                self.time.advance_fields();
            }
        }

        // In the time set mode, this also holds the time counter and the last stages of the divider.
        self.transfer_time();
    }

    /// Returns the level of the DATA OUT output.
    ///
    /// Since it is an open-drain output, it is high both for a one and while it is disabled, given
    /// that a pull-up resistor is required.
    pub fn data_out(&self) -> bool {
        let level = match self.register_mode {
            RegisterMode::Hold => self.divider_output(DIVIDER_STAGES), // 1 Hz
            _ => self.shift_register & 1 != 0,
        };

        let is_enabled = self.inputs.output_enable || self.pulse_mode == PulseMode::Test;
        level || !is_enabled
    }

    /// Returns the level of the timing pulse (TP) output, which has a duty cycle of 50%.
    ///
    /// The time set mode does not affect it, even in test mode (manual, section 2-2), as it comes
    /// from the stages of the divider that keep running.
    pub fn timing_pulse(&self) -> bool {
        self.divider_output(match self.pulse_mode {
            PulseMode::Hz64 => 9,
            PulseMode::Hz256 => 7,
            PulseMode::Hz2048 => 4,
            PulseMode::Test => 10,
        })
    }

    /// Returns the output of a stage of the divider, counting from 1. Each one divides the frequency
    /// by two.
    ///
    /// The time set mode resets the last stage, and time is counted from the end of this mode (manual,
    /// section 3-2), so a second starts when this stage goes low. NEC does not give the levels of TP
    /// and of the 1 Hz signal at that time, which are assumed to be those of the stages. On the
    /// µPD4990A, TP is low while its stage is reset (NEC, data sheet IC-1755, 1997, p. 7 and 10).
    fn divider_output(&self, stage: u32) -> bool {
        self.divider >> (stage - 1) & 1 != 0
    }

    /// Executes a command, which only affects the group that it belongs to in general.
    fn latch_command(&mut self, command: u8) {
        match command {
            0 => self.request_register_mode(RegisterMode::Hold),
            1 => self.request_register_mode(RegisterMode::Shift),
            2 => self.request_register_mode(RegisterMode::TimeSet),
            3 => self.request_register_mode(RegisterMode::TimeRead),
            4 => self.pulse_mode = PulseMode::Hz64,
            5 => self.pulse_mode = PulseMode::Hz256,
            6 => self.pulse_mode = PulseMode::Hz2048,
            // The manual states that the test mode cannot be entered from the register hold mode
            // (section 2-2), so the command has no effect then. The data sheet does not mention it.
            _ if self.register_mode == RegisterMode::Hold => {}
            _ => self.pulse_mode = PulseMode::Test,
        }
    }

    /// Changes the register mode immediately or, from the time read mode, on the next oscillator
    /// period. The data sheet could be understood as delaying commands of group 1 as well in this
    /// mode, but the manual only mentions the transition to another register mode (section 1-6).
    fn request_register_mode(&mut self, mode: RegisterMode) {
        self.next_register_mode = mode;
        if self.register_mode != RegisterMode::TimeRead {
            self.set_register_mode(mode);
        }
    }

    fn set_register_mode(&mut self, mode: RegisterMode) {
        self.register_mode = mode;

        // The register hold mode also ends the test mode, which turns into the 64 Hz mode (NEC,
        // p. 798). A reader of I/O suggests the same of the µPD1990C (April 1982, p. 228 and 229).
        if mode == RegisterMode::Hold && self.pulse_mode == PulseMode::Test {
            self.pulse_mode = PulseMode::Hz64;
        }
    }

    /// Applies the modes that copy the time between the shift register and the time counter.
    ///
    /// Both copy it continuously. In particular, the least significant bit of the seconds goes
    /// through the shift register to DATA OUT in the time read mode, which NEC describes as a signal
    /// of 0.5 Hz, or 512 Hz in test mode.
    fn transfer_time(&mut self) {
        match self.register_mode {
            RegisterMode::TimeSet => {
                self.time = Time::from_register(self.shift_register);
                // The last stages of the divider are held, so that the first second comes 31/32 s to
                // 1 s after leaving this mode.
                self.divider %= 1 << FREE_RUNNING_STAGES;
            }
            RegisterMode::TimeRead => self.shift_register = self.time.to_register(),
            _ => {}
        }
    }
}

impl Clocked for Upd1990 {
    /// The period of the oscillator, whose nominal frequency is 32.768 kHz.
    const PERIOD: Duration = clock::period(32_768, 1);

    fn run(&mut self, periods: u64) {
        for _ in 0..periods {
            self.tick();
        }
    }
}
