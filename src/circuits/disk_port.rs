//! The port of NEC's expansion units for a mini disk unit such as the PC-8031: a µPD8255A at ports FC to FF, whose
//! ports A, B and C go to the cable of the disk unit (PC-8011B Expansion Unit Reference Manual, p. A-8). The PC-8033 is
//! this port alone, and the PC-8011, PC-8012 and PC-8013 have it as well (NEC catalogs of the PC-8011, PC-8012 and
//! PC-8013). The PC-8001mkII has it on its board (see [`crate::pc8001::mk2`]), and so does the PC-8801 (川村清, PC-8801
//! N88-BASIC 解析マニュアル, 1982, p. 246, IC140).
//!
//! The disk unit has its own CPU, which exchanges commands and data with BASIC through the 8255, with a handshake on
//! port C. The cable also passes the RESET signal of the machine to it.

use super::bus::BusOutputs;
use super::clock::CPU_EDGE;
use crate::clock::Domain;
use crate::disk_unit::Pc8031;
use crate::ppi::{Port, I8255};
use std::ops::RangeInclusive;

/// The ports of the 8255. It is selected when A2-A7 are high (see `pc8001::expansion::pc8033`).
const PORTS: RangeInclusive<u8> = 0xFC..=0xFF;

/// The 8255 of the port, with the disk unit on its cable, if any.
///
/// The disk unit runs on its own clock, and only affects the machine through this 8255. The reverse is also true, so it
/// only has to catch up with the machine during accesses to the 8255 and resets. In modes 1 and 2, where the signals
/// of the disk unit change the state of the 8255, it does so on every edge.
#[derive(Default)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct DiskPort {
    ppi: I8255,
    pub disk_unit: Option<Domain<Pc8031>>,
}

impl DiskPort {
    pub fn connect(&mut self, unit: Pc8031) {
        let unit = self.disk_unit.insert(Domain::new(unit));
        unit.sync().set_reset(false);
        self.update_cable();
    }

    pub fn disconnect(&mut self) -> Option<Pc8031> {
        let unit = self.disk_unit.take().map(Domain::into_part);
        self.update_cable();
        unit
    }

    pub fn disk_unit(&mut self) -> Option<&mut Pc8031> {
        self.disk_unit.as_mut().map(Domain::sync)
    }

    /// Updates the 8255 and the disk unit after an edge of the clock of the machine, given the state of the bus after
    /// it and after the previous one. Returns the value that the 8255 drives on the data bus, if any.
    #[inline]
    pub fn clock_edge(&mut self, bus: &BusOutputs, previous: &BusOutputs) -> Option<u8> {
        let selected = |bus: &BusOutputs| bus.cpu.iorq && PORTS.contains(&bus.cpu.port());
        let is_accessed = selected(bus) || selected(previous) || self.ppi.has_handshake();
        if is_accessed || bus.reset || previous.reset {
            return self.follow_bus(bus, previous);
        }
        self.elapse();
        None
    }

    /// Updates the 8255 and the disk unit when the 8255 is accessed or reset, or depends on the disk unit.
    #[inline(never)]
    fn follow_bus(&mut self, bus: &BusOutputs, previous: &BusOutputs) -> Option<u8> {
        // The 8255 sees what the disk unit had on the cable before this edge.
        self.update_cable();

        if bus.reset {
            self.ppi.reset();
        }

        let access = bus.access(PORTS);
        self.ppi.follow_bus(access, previous.access(PORTS));

        // The disk unit goes through the edges of its own clock up to this one before it sees the changes of the 8255.
        self.elapse();
        if let Some(unit) = &mut self.disk_unit {
            unit.sync().set_reset(bus.reset);
        }
        self.update_cable();

        if access.is_read {
            self.ppi.read(access.address)
        } else {
            None
        }
    }

    /// Leaves the disk unit behind by one more edge of the clock of the machine.
    fn elapse(&mut self) {
        if let Some(unit) = &mut self.disk_unit {
            unit.elapse(CPU_EDGE);
        }
    }

    /// Connects the 8255 of the disk unit to this one: port B of each one goes to port A of the other, and the upper
    /// half of port C of each one to the lower half of the port C of the other (PC-Techknow 8801mkII, pp. 172-175).
    /// Without a disk unit, the inputs are pulled up.
    fn update_cable(&mut self) {
        let (b, c) = (self.ppi.outputs(Port::B).pulled_up(), self.ppi.outputs(Port::C).pulled_up());
        match &mut self.disk_unit {
            Some(unit) => {
                let unit = unit.sync();
                unit.set_cable_inputs(Port::A, b);
                unit.set_cable_inputs(Port::C, c >> 4 | 0xF0);
                self.ppi.set_inputs(Port::A, unit.cable_outputs(Port::B));
                self.ppi.set_inputs(Port::C, unit.cable_outputs(Port::C) >> 4 | 0xF0);
            }
            None => {
                self.ppi.set_inputs(Port::A, 0xFF);
                self.ppi.set_inputs(Port::C, 0xFF);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cpu::io::Outputs;
    use crate::disk_unit::{Model, ROM_SIZE};

    /// Leaving the disk unit behind has no effect on the values read from the 8255, which are the same as when the unit
    /// is brought up to date on every edge.
    #[test]
    fn late_disk_unit() {
        /// The input buffer of port B is full, in mode 1.
        const IBF_B: u8 = 1 << 1;
        #[rustfmt::skip]
        const FIRMWARE: [u8; 16] = [
            0x3E, 0x91, // LD A, 0x91: port A as an input, and port B as an output
            0xD3, 0xFF, // OUT (0xFF), A
            0xDB, 0xFC, // IN A, (0xFC)
            0x47,       // LD B, A
            0x0C,       // INC C
            0x79,       // LD A, C
            0xA8,       // XOR B
            0xD3, 0xFD, // OUT (0xFD), A
            0xD3, 0xFE, // OUT (0xFE), A: bit 6 drives the strobe of port B on the host
            0x18, 0xF4, // JR -12
        ];
        let mut firmware = [0; ROM_SIZE];
        firmware[..FIRMWARE.len()].copy_from_slice(&FIRMWARE);
        let connect = || {
            let mut port = DiskPort::default();
            port.connect(Pc8031::new(&firmware, Model::default(), false));
            port
        };
        let (mut late, mut punctual) = (connect(), connect());

        let mut previous = BusOutputs::default();
        let mut values = Vec::new();
        let mut ibf_changes = 0;
        for access in 0..2000u16 {
            // Port B is an output in mode 0, then an input in mode 1, where the disk unit strobes it. Each access writes
            // the given byte or reads, after a delay that sometimes exceeds the maximum one of the scheduler.
            let (address, data) = match access % 200 {
                0 => (0xFF, Some(0x91)),
                100 => (0xFF, Some(0x97)),
                _ if access % 5 == 0 => (0xC3, Some(0x55)), // Another device
                phase if access % 3 == 0 => (0xFD, (phase < 100).then_some(access as u8)),
                _ => (0xFC, None),
            };
            let delay = if access % 100 == 99 { 10_000 } else { access * 7 % 61 };
            for edge in 0..delay + 4 {
                let is_active = edge >= delay;
                let cpu = Outputs {
                    address,
                    data: data.unwrap_or(0),
                    iorq: is_active,
                    rd: is_active && data.is_none(),
                    wr: is_active && data.is_some(),
                    ..Outputs::default()
                };
                let bus = BusOutputs { cpu, ..BusOutputs::default() };
                let has_ibf = late.ppi.outputs(Port::C).pulled_up() & IBF_B != 0;
                let value = late.clock_edge(&bus, &previous);
                assert_eq!(punctual.clock_edge(&bus, &previous), value, "{access}, {edge}");
                punctual.update_cable();
                let outputs = late.ppi.outputs(Port::C);
                assert_eq!(punctual.ppi.outputs(Port::C), outputs, "{access}, {edge}");
                ibf_changes += u32::from((outputs.pulled_up() & IBF_B != 0) != has_ibf);
                values.extend(value);
                previous = bus;
            }
        }
        values.sort_unstable();
        values.dedup();
        assert!(values.len() > 200, "the disk unit answers with changing values");
        assert!(ibf_changes > 20, "the disk unit strobes port B, and the host reads it");
    }

    /// A reset of the machine starts the firmware of the disk unit again and turns its motors off, but keeps its RAM.
    #[test]
    fn reset() {
        #[rustfmt::skip]
        const FIRMWARE: [u8; 15] = [
            0x3E, 0x91,       // LD A, 0x91: port B as an output
            0xD3, 0xFF,       // OUT (0xFF), A
            0x21, 0x00, 0x40, // LD HL, 0x4000
            0x34,             // INC (HL)
            0x7E,             // LD A, (HL)
            0xD3, 0xFD,       // OUT (0xFD), A
            0xD3, 0xF8,       // OUT (0xF8), A: the motor of the first drive for an odd value
            0x18, 0xFE,       // JR -2
        ];
        let mut firmware = [0; ROM_SIZE];
        firmware[..FIRMWARE.len()].copy_from_slice(&FIRMWARE);
        let mut port = DiskPort::default();
        port.connect(Pc8031::new(&firmware, Model::default(), false));

        let mut previous = BusOutputs::default();
        let mut run = |port: &mut DiskPort, reset| {
            let bus = BusOutputs { reset, ..BusOutputs::default() };
            for _ in 0..1000 {
                port.clock_edge(&bus, &previous);
                previous = bus;
            }
            let unit = port.disk_unit().unwrap();
            (unit.cable_outputs(Port::B), unit.drive(0).unwrap().is_motor_on())
        };
        assert_eq!((1, true), run(&mut port, false));
        assert_eq!((1, true), run(&mut port, false));
        assert_eq!((0xFF, false), run(&mut port, true));
        assert_eq!((2, false), run(&mut port, false));
        run(&mut port, true);
        assert_eq!((3, true), run(&mut port, false));
    }
}
