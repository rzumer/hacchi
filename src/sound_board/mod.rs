//! An emulator of the sound boards for the slots of the PC-8001mkII and of the PC-8001mkIISR: the GSX-8800 of HAL研究所
//! (HAL Laboratory), released in 1983, and NEC's PC-8801-10 of 1984. Both also work in the PC-8801.
//!
//! Each board has two AY-3-8910 (see [`crate::psg`]) and an amplifier for its own speaker. Ports A0 and A1 select
//! a register of the first one and access it, and ports A2 and A3 do the same for the second one.
//!
//! No manual or schematic of the boards was found. The circuit of the GSX-8800 comes from these sources:
//! - HAL's catalogue, which has a block diagram of the board, its ports and its registers
//!   (<https://www.dtmstation.com/archives/51664335.html>).
//! - Photographs of both sides of a board, on which most of the circuit was traced
//!   (<https://jp.mercari.com/item/m88817755073>).
//! - A photograph of the board of its designer, 藤本健, which shows the values of the resistors
//!   (<https://weekly.ascii.jp/elem/000/002/635/2635125/>).
//!
//! It works as follows:
//! - A flip-flop halves the clock of the CPU for the chips. The tables of notes of programs agree with this frequency,
//!   1.9968 MHz.
//! - Jumpers move the ports to A4 to A7, so that a machine can have two boards.
//! - The board has no contact for the WAIT signal or for interrupts.
//! - Port A of the first chip goes to a connector, for which no device is known. The other ports of the chips are open.
//! - The board is reset along with the machine. The trace was only seen up to the first chip.
//! - BC1 of a chip is active during reads, and BDIR during writes. BC2 has its own line, which is taken to be A0, as
//!   nothing else could distinguish data from the number of a register. A read of port A0 or A2 then has the chip latch
//!   an address. Nothing drives the bus meanwhile, so it is taken to be FF, which selects no register.
//! - The six voices are equally loud. Each output has its own resistor of 1 kΩ to ground, then one of 100 kΩ before the
//!   amplifier, whose filter and volume are not known.
//!
//! N80SR-BASIC writes to ports A0 to A3 for the PC-8801-10 (ROM 63A4; Reference Manual, 1985, p. 2-195), which has the
//! same chips (<http://vuj.sakura.ne.jp/pc88/88_10.html>). The rest is taken to work like the GSX-8800.
//! It also has a MIDI interface (see [`Midi`]) and, besides the built-in mono speaker, two LINE OUT jacks with three
//! voices each (月刊マイコン, December 1985, p. 346, <https://archive.org/details/micom-1985-12/page/n347/mode/1up>).
//! Each chip is reported to play on its own side (<https://mydocuments.g2.xrea.com/html/p8/soundinfo.html>).
//! On board 5100045GB, IC15 output Y5 appears to select IC20 at A2/A3 through IC11.
//! IC20 feeds R through IC21 and C18, leaving IC12 (A0/A1) on L through C21. Some traces
//! are hidden under the chips (<https://auctions.yahoo.co.jp/jp/auction/q1161930580>).

mod midi;

use crate::circuits::clock::CPU_EDGE;
use crate::clock::{Clocked, Domain, Duration};
use crate::cpu::io::Outputs;
use crate::pc8001::SAMPLE_RATE;
use crate::psg::{Ay38910, Function};
use crate::speaker::Speaker;
pub use midi::{Midi, TimedByte};

/// The number of edges of the CPU clock in a period of the clock of the chips.
const EDGES: u64 = 4;

/// The models of the board.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub enum Model {
    Gsx8800(Ports),
    Pc8801_10,
}

/// The ports of a GSX-8800, which a jumper selects so that a machine can have two of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub enum Ports {
    /// A0 to A3, like those of the PC-8801-10.
    A0 = 0xA0,
    /// A4 to A7.
    A4 = 0xA4,
}

/// The chips, and the speaker that their sound goes to, which has a channel for each chip.
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
struct SoundGenerator {
    chips: [Ay38910; 2],
    /// The number of edges of the CPU clock since the last rising edge of that of the chips.
    phase: u64,
    speaker: Speaker,
}

impl Clocked for SoundGenerator {
    /// The time between two edges of the CPU clock, so that the speaker is never behind that of the machine.
    const PERIOD: Duration = CPU_EDGE;

    fn run(&mut self, edges: u64) {
        let end = self.phase + edges;
        for (channel, chip) in self.chips.iter_mut().enumerate() {
            let mut time = self.phase;
            while time < end {
                let voltage: f32 = chip.analog_outputs().iter().sum();
                // The output can only change on a rising edge.
                let period = time / EDGES;
                let periods = end / EDGES - period;
                let next = if periods > 0 { (period + chip.run(periods)) * EDGES } else { end };
                self.speaker.drive(channel, voltage, (next - time) * CPU_EDGE);
                time = next;
            }
        }
        self.phase = end % EDGES;
    }
}

/// The port jumper or MIDI interface fitted to the selected [`Model`].
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
enum Hardware {
    Gsx8800(Ports),
    Pc8801_10(Box<Midi>),
}

/// A sound board.
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct SoundBoard {
    hardware: Hardware,
    sound: Domain<SoundGenerator>,
    /// The function that each chip has, and whether the board is reset.
    functions: [Function; 2],
    is_reset: bool,
}

impl SoundBoard {
    /// Returns a board that was just powered on.
    pub(crate) fn new(model: Model) -> Self {
        let speaker = Speaker::new(SAMPLE_RATE, 2);
        // The clock of the chips rises on every second rising edge of that of the CPU, whose first edge is rising.
        // Which ones these are is a matter of chance on a real board.
        let sound = Domain::new(SoundGenerator { chips: Default::default(), phase: 1, speaker });
        let hardware = match model {
            Model::Gsx8800(ports) => Hardware::Gsx8800(ports),
            Model::Pc8801_10 => Hardware::Pc8801_10(Box::new(Midi::new())),
        };
        Self { hardware, sound, functions: Default::default(), is_reset: false }
    }

    /// Follows the CPU after an edge of its clock, given its outputs, those after the previous edge, and whether the
    /// machine resets the board. Returns the byte that the board drives on the data bus, if any.
    #[inline]
    pub(crate) fn clock_edge(
        &mut self,
        cpu: &Outputs,
        previous: &Outputs,
        is_reset: bool,
    ) -> Option<u8> {
        self.sound.elapse(CPU_EDGE);
        if let Hardware::Pc8801_10(midi) = &mut self.hardware {
            midi.elapse();
        }
        // Only time passes outside of I/O cycles and resets, which is the case on most edges.
        if !(cpu.iorq || previous.iorq || is_reset || self.is_reset) {
            return None;
        }
        self.follow_bus(cpu, previous, is_reset)
    }

    /// Updates the chips and the MIDI interface during an I/O cycle or a reset, and when it ends.
    #[inline(never)]
    fn follow_bus(&mut self, cpu: &Outputs, previous: &Outputs, is_reset: bool) -> Option<u8> {
        let (ports, midi_data) = match &mut self.hardware {
            Hardware::Gsx8800(ports) => (*ports, None),
            Hardware::Pc8801_10(midi) => (Ports::A0, midi.follow_bus(cpu, previous, is_reset)),
        };
        if is_reset != self.is_reset {
            self.is_reset = is_reset;
            self.sound.sync().chips.iter_mut().for_each(|chip| chip.set_reset(is_reset));
        }

        let offset = cpu.port().wrapping_sub(ports as u8);
        let is_data = offset % 2 != 0;
        let function = match (cpu.is_io_write(), cpu.is_io_read()) {
            (false, false) => Function::Inactive,
            _ if !is_data => Function::LatchAddress,
            (true, _) => Function::Write,
            (false, _) => Function::Read,
        };
        // Nothing drives the bus while a chip latches an address during a read.
        let data = if cpu.is_io_write() { cpu.data } else { 0xFF };
        let functions = std::array::from_fn(|chip| {
            if usize::from(offset / 2) == chip {
                function
            } else {
                Function::Inactive
            }
        });
        if functions != self.functions {
            self.functions = functions;
            for (chip, function) in self.sound.sync().chips.iter_mut().zip(functions) {
                chip.set_bus(function, data);
            }
        }
        if !functions.contains(&Function::Read) {
            return midi_data;
        }
        // Nothing is connected to the I/O ports of the chips.
        self.sound.sync().chips.iter().find_map(|chip| chip.read([0xFF; 2]))
    }

    /// Returns the output of the timer of a PC-8801-10, which requests an interrupt when it rises.
    pub(crate) fn timer_output(&self) -> bool {
        matches!(&self.hardware, Hardware::Pc8801_10(midi) if midi.timer_output())
    }

    /// Returns the MIDI interface, which only a PC-8801-10 has.
    pub fn midi(&mut self) -> Option<&mut Midi> {
        match &mut self.hardware {
            Hardware::Pc8801_10(midi) => Some(midi),
            Hardware::Gsx8800(_) => None,
        }
    }

    /// Returns the speaker, whose audio samples have the same times as those of the speaker of the machine. They are
    /// the sum of the voltages of the six voices, which go from 0 to 0.925.
    pub fn speaker(&mut self) -> &mut Speaker {
        &mut self.sound.sync().speaker
    }

    /// Takes the samples of the stereo output of a PC-8801-10, in left/right order (A0, A2).
    /// This drains the same samples as [`Speaker::take_samples`], whose values are their sums.
    /// Returns `None` for a GSX-8800 and leaves its speaker untouched.
    pub fn take_stereo_samples(&mut self) -> Option<Vec<[f32; 2]>> {
        match self.hardware {
            Hardware::Pc8801_10(_) => Some(self.speaker().take_pairs()),
            Hardware::Gsx8800(_) => None,
        }
    }
}
