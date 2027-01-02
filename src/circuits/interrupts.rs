//! The interrupt controller of NEC's expansion units and of the PC-8801, around one or two µPB8214, with the real-time
//! interrupt. It also stands for the gate array that controls the interrupts of the PC-8001mkII (see `pc8001::mk2`).
//!
//! The PC-8011B Expansion Unit Reference Manual (chapter 7) and 月刊マイコン (June 1981, pp. 122-123) document the
//! following:
//! - The PC-8011 has two µPB8214, the first at port E4 and the second at port E5, which together handle 16 levels.
//!   Level 0 of the first is the highest, and the ENLG output of the first enables the second through its ETLG input.
//!   The PC-8012 and PC-8013 have one.
//! - An OUT to the port of a chip writes its current status from bits 0 to 3 of the data, which go to B0 to B2 and
//!   SGS. Writing level n stops the levels from n down, and FF accepts all of them.
//! - The levels of the first chip of the PC-8011 are those of the IEEE-488 interface (0 and 1), the real-time interrupt
//!   (2), the two serial channels (4 and 5), and lines 9 and 8 of the parallel connector (6 and 7). Those of the second
//!   chip are lines 7 to 0 of the extended I/O bus. The CPU runs in mode 2. The vectors of the first chip are twice the
//!   level, from 00 to 0E, and those of the second one follow, from 10 to 1E.
//! - The real-time interrupt divides SCLOCK, 76.8 kHz, by 128, to 600 Hz. An OUT to port E6 with bit 0 set enables
//!   it, and with bit 0 clear disables it.
//!
//! The pages of the manual with the logic of the controller and of the real-time interrupt are missing from the only
//! known scan. The units are taken to work like the first PC-8801, which has the same chips at the same ports (川村清,
//! PC-8801 N88-BASIC 解析マニュアル, 1982, pp. 244-248), with two µPB8214 connected like those of Intel's controller
//! for 16 levels (8080 Microcomputer Systems User's Manual, September 1975, p. 5-158):
//! - The µPB8214 activates INT for a single clock period, so a µPB8212 latches the level, from A0 to A2 on data bits 1
//!   to 3, and requests an interrupt from the CPU until the interrupt acknowledge cycle reads it. Bit 4 is the ENLG
//!   output of the first chip, which is only high when the second one has the interrupt, and the other bits are 0. A
//!   reset clears the request of the µPB8212.
//! - With a single chip, the µPB8212 is only selected while ENLG is low (p. 244, IC144). ENLG rises if a device
//!   withdraws its request and the program then writes a current status that accepts all levels. The CPU then gets no
//!   vector for an interrupt that the µPB8212 already requests, and the request stays. With two chips, the µPB8212 is
//!   taken to be always selected, as the second one needs it while ENLG is high.
//! - The chips share their INT line (月刊マイコン, p. 122, figure 2), so an interrupt from either disables both until
//!   their current status is written, as the data sheet in the manual describes (p. C-6). N-BASIC only writes that of
//!   the first, so a program that takes the interrupts of the second chip has to write its port as well.
//! - CLK is the clock of the CPU, INTE is always high, and ELR always active.
//! - The real-time interrupt sets a flip-flop every 128 periods of SCLOCK, which the interrupt acknowledge cycle of its
//!   level clears and keeps clear until it ends, as the manual has external devices do for their requests (figure 7-2).
//!   The PC-8012 also latches those of its slots (堀口, pp. 136-137, see [`crate::pc8001::Pc8012`]). Without a flip-flop,
//!   a request that is still there once the handler writes the current status again would be taken again. The flip-flop
//!   also stays clear while the interrupt is disabled, as it is after a reset. On the PC-8801, its clock is the last
//!   output of a divider that is never reset, and whose first one has the frequency of SCLOCK (pp. 245 and 248). Here,
//!   a counter of the falling edges of SCLOCK stands for the other outputs, and sets the flip-flop when the last one
//!   rises.
//! - Port E6 takes its data at the end of a write. 月刊マイコン asks programs to disable the interrupts of the µPB8214
//!   before they disable the real-time interrupt, but leaves out the reason (p. 124).
//!
//! The PC-8012 and PC-8013 have jumpers. CN1 puts the chip at port E4 or E5 (月刊マイコン, pp. 122 and 127), CN3 gives
//! level 0 to line 7 of the slots or to the real-time interrupt, and CN5 sets the vectors (PC-8001マシン語活用ハンドブック
//! 中級編, 1983, frame 94 at the National Diet Library, and 堀口, both read in its excerpts), those of the first or of
//! the second chip of the PC-8011 (Enri). They are taken to be at E4, the real-time interrupt, and the first. N-BASIC
//! only writes to port E4, and the program of the magazine for a PC-8012 uses this port, with the real-time interrupt
//! on level 0 (p. 124). CN3 and CN5 are set that way on the board of a PC-8012A
//! (<https://forum.vcfed.org/index.php?threads/searching-for-nec-pc-8001a-software-hardware.36037/>, post 16).

use super::bus::BusOutputs;
use crate::pic::{Inputs, I8214};

/// The port of the current status of the first chip, and the port that enables the real-time interrupt.
const STATUS_PORT: u8 = 0xE4;
const TIMER_PORT: u8 = 0xE6;
/// The number of periods of SCLOCK between two real-time interrupts.
const TIMER_DIVISOR: u8 = 128;

/// An interrupt controller, with the real-time interrupt.
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct InterruptController {
    /// The chip at port E4, and the one at port E5, which only the PC-8011 has.
    first: I8214,
    second: Option<I8214>,
    /// The level of the real-time interrupt on the first chip, 0 for the highest.
    timer_level: u8,
    /// The data of the µPB8212 and whether it requests an interrupt.
    vector: u8,
    is_requesting: bool,
    /// Whether the µPB8212 is selected during interrupt acknowledge cycles.
    is_selected: bool,
    /// The vector that the µPB8212 drives during the interrupt acknowledge cycle under way, if it has one.
    acknowledged: Option<u8>,
    /// The requests of the other devices, and whether the INT line of the chips was active, after the previous edge.
    levels: u8,
    was_interrupting: bool,
    /// The real-time interrupt: whether it is enabled, the periods of SCLOCK counted towards it, and its flip-flop.
    is_timer_enabled: bool,
    timer_count: u8,
    is_timer_requesting: bool,
}

impl InterruptController {
    /// Returns a controller with the given number of chips, and the real-time interrupt on the given level of the
    /// first.
    pub fn new(chips: usize, timer_level: u8) -> Self {
        Self {
            first: I8214::default(),
            second: (chips == 2).then(I8214::default),
            timer_level,
            vector: 0,
            is_requesting: false,
            is_selected: true,
            acknowledged: None,
            levels: 0,
            was_interrupting: false,
            is_timer_enabled: false,
            timer_count: 0,
            is_timer_requesting: false,
        }
    }

    /// Updates the controller after an edge of the clock, given the requests of the other devices to the first chip,
    /// bit n for level n. Returns the vector that it drives on the data bus during an interrupt acknowledge cycle, if
    /// any, and whether it requests an interrupt.
    #[inline]
    pub fn clock_edge(
        &mut self,
        bus: &BusOutputs,
        previous: &BusOutputs,
        levels: u8,
    ) -> (Option<u8>, bool) {
        let mut is_interrupting = self.first.set_clock(bus.clock);
        if let Some(second) = &mut self.second {
            is_interrupting |= second.set_clock(bus.clock);
        }
        // The chips only change along with their inputs, which stay the same on most edges.
        if bus.cpu.iorq
            || previous.cpu.iorq
            || bus.reset
            || bus.sclock != previous.sclock
            || levels != self.levels
            || is_interrupting != self.was_interrupting
        {
            self.levels = levels;
            self.update(bus, previous, is_interrupting);
        }
        (self.acknowledged, self.is_requesting)
    }

    /// Updates the controller after a change of its inputs or of the INT line of the chips.
    #[inline(never)]
    fn update(&mut self, bus: &BusOutputs, previous: &BusOutputs, is_interrupting: bool) {
        if bus.reset {
            self.is_requesting = false;
            self.is_timer_enabled = false;
            self.is_timer_requesting = false;
        }
        if let Some((TIMER_PORT, data)) = bus.cpu.ended_io_write(&previous.cpu) {
            self.is_timer_enabled = data & 1 != 0;
            self.is_timer_requesting &= self.is_timer_enabled;
        }
        if !bus.sclock && previous.sclock {
            self.timer_count = (self.timer_count + 1) % TIMER_DIVISOR;
            // The last output of the counter is high for the second half of its period.
            self.is_timer_requesting |=
                self.is_timer_enabled && self.timer_count == TIMER_DIVISOR / 2;
        }

        // The interrupt acknowledge cycle reads the vector, which clears the request of the µPB8212, and that of the
        // real-time interrupt if it is the one that is taken.
        if !(bus.cpu.iorq && bus.cpu.m1) {
            self.acknowledged = None;
        } else if self.acknowledged.is_none() && self.is_requesting && self.is_selected {
            self.acknowledged = Some(self.vector);
            self.is_requesting = false;
        }
        if self.acknowledged == Some(self.timer_level << 1) {
            self.is_timer_requesting = false;
        }

        let levels = self.levels | u8::from(self.is_timer_requesting) << self.timer_level;
        let is_writing = bus.cpu.is_io_write();
        let inputs = Inputs {
            // R7 is the highest request of a chip, which is level 0.
            requests: levels.reverse_bits(),
            status: bus.cpu.data & 0x0F,
            ecs: is_writing && bus.cpu.port() == STATUS_PORT,
            int: is_interrupting,
            inte: true,
            elr: true,
            etlg: true,
        };
        let first = self.first.update(&inputs);
        let mut vector = first.level << 1;
        self.is_selected = self.second.is_some() || !first.enlg;
        if let Some(second) = &mut self.second {
            let second = second.update(&Inputs {
                // The requests come from the extended I/O bus, where nothing is connected.
                requests: 0,
                ecs: is_writing && bus.cpu.port() == STATUS_PORT + 1,
                etlg: first.enlg,
                ..inputs
            });
            vector = u8::from(first.enlg) << 4 | (first.level & second.level) << 1;
        }
        // The latch follows its inputs while INT is active, and requests an interrupt once it ends.
        if is_interrupting {
            self.vector = vector;
        } else if self.was_interrupting {
            self.is_requesting = true;
        }
        self.was_interrupting = is_interrupting;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cpu::io::Outputs;
    use test_case::test_case;

    /// A controller with a single chip and the real-time interrupt on level 0, and the previous state of its bus.
    struct Test {
        controller: InterruptController,
        previous: BusOutputs,
    }

    impl Test {
        /// Returns a controller that accepts all levels.
        fn new() -> Self {
            let controller = InterruptController::new(1, 0);
            let mut test = Self { controller, previous: BusOutputs::default() };
            test.write(STATUS_PORT, 0xFF);
            test
        }

        /// Goes through a cycle of the CPU clock with the given outputs of the CPU, which is also a period of SCLOCK
        /// here. Returns the vector that the controller drives, if any, and whether it requests an interrupt.
        fn run(&mut self, cpu: Outputs) -> (Option<u8>, bool) {
            let [_, outputs] = [true, false].map(|level| {
                let bus = BusOutputs { cpu, clock: level, sclock: level, reset: false };
                let outputs = self.controller.clock_edge(&bus, &self.previous, 0);
                self.previous = bus;
                outputs
            });
            outputs
        }

        /// Writes a value to a port in a single cycle. The write only ends at the beginning of the next one.
        fn write(&mut self, port: u8, data: u8) {
            let address = port.into();
            self.run(Outputs { address, data, iorq: true, wr: true, ..Outputs::default() });
        }

        /// Returns whether the controller requests an interrupt during any of the given number of cycles.
        fn has_request(&mut self, cycles: u8) -> bool {
            (0..cycles).any(|_| self.run(Outputs::default()).1)
        }
    }

    /// Port E6 takes its data at the end of a write, so a period of the real-time interrupt that ends during the write
    /// gives no interrupt.
    #[test]
    fn timer_enable() {
        let mut test = Test::new();
        assert!(!test.has_request(TIMER_DIVISOR / 2 - 2));
        // The 64th period ends during this write, and the next interrupt comes 128 periods later.
        test.write(TIMER_PORT, 1);
        assert!(!test.has_request(TIMER_DIVISOR));
        assert!(test.has_request(3));
    }

    /// The acknowledge cycle of the real-time interrupt ignores another period that ends before it does.
    #[test]
    fn timer_acknowledge() {
        let mut test = Test::new();
        test.write(TIMER_PORT, 1);
        assert!(test.has_request(TIMER_DIVISOR));
        for _ in 0..TIMER_DIVISOR {
            let outputs = test.run(Outputs { m1: true, iorq: true, ..Outputs::default() });
            assert_eq!((Some(0), false), outputs);
        }
        test.write(STATUS_PORT, 0xFF);
        assert!(!test.has_request(TIMER_DIVISOR - 10));
        assert!(test.has_request(10));
    }

    /// An interrupt that was already requested from the CPU only loses its vector if its device withdraws it and the
    /// program then accepts all levels.
    #[test_case(&[], (Some(0), false); "pending")]
    #[test_case(&[(TIMER_PORT, 0)], (Some(0), false); "withdrawn")]
    #[test_case(&[(TIMER_PORT, 0), (STATUS_PORT, 0x00)], (Some(0), false); "withdrawn and masked")]
    #[test_case(&[(TIMER_PORT, 0), (STATUS_PORT, 0xFF)], (None, true); "withdrawn and accepted")]
    fn withdrawn_interrupt(writes: &[(u8, u8)], expected: (Option<u8>, bool)) {
        let mut test = Test::new();
        test.write(TIMER_PORT, 1);
        assert!(test.has_request(TIMER_DIVISOR));
        for &(port, data) in writes {
            test.write(port, data);
            test.run(Outputs::default());
        }
        let outputs = test.run(Outputs { m1: true, iorq: true, ..Outputs::default() });
        assert_eq!(expected, outputs);
    }
}
