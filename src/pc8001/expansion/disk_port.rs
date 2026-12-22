//! The port of NEC's expansion units for a mini disk unit such as the PC-8031: a µPD8255A at ports FC to FF, whose
//! ports A, B and C go to the cable of the disk unit (PC-8011B Expansion Unit Reference Manual, p. A-8). The PC-8033
//! is this port alone, and the PC-8011, PC-8012 and PC-8013 have it as well (NEC catalogues of the PC-8011, PC-8012
//! and PC-8013).
//!
//! The disk unit has its own CPU, which exchanges commands and data with N-BASIC through the 8255, with a handshake on
//! port C. The cable also passes the RESET signal of the PC-8001 to it.

use super::BusOutputs;
use crate::clock::Domain;
use crate::disk_unit::Pc8031;
use crate::pc8001::clock::CPU_EDGE;
use crate::ppi::{Access, Port, I8255};

/// The first of the four ports of the 8255. It is selected when A2-A7 are high (see [`super::pc8033`]).
const PORTS: u8 = 0xFC;

/// The 8255 of the port, with the disk unit on its cable, if any.
///
/// The disk unit runs on its own clock, and only affects the PC-8001 through this 8255. The reverse is also true, so it
/// only has to catch up with the PC-8001 when the latter accesses the 8255 or is reset.
#[derive(Default)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct DiskPort {
    ppi: I8255,
    disk_unit: Option<Domain<Pc8031>>,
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

    #[cfg(feature = "state")]
    pub fn disk_unit_ref(&self) -> Option<&Pc8031> {
        self.disk_unit.as_ref().map(Domain::part)
    }

    /// Updates the 8255 and the disk unit after an edge of the clock of the PC-8001, given the state of the bus after it
    /// and after the previous one. Returns the value that the 8255 drives on the data bus, if any.
    pub fn clock_edge(&mut self, bus: &BusOutputs, previous: &BusOutputs) -> Option<u8> {
        let is_accessed = bus.iorq || previous.iorq || self.ppi.has_handshake();
        if !is_accessed && !bus.reset && !previous.reset {
            self.elapse();
            return None;
        }
        // The 8255 sees what the disk unit had on the cable before this edge.
        self.update_cable();

        if bus.reset {
            self.ppi.reset();
        }

        let access = |bus: &BusOutputs| {
            let is_selected = bus.port() & 0xFC == PORTS;
            Access {
                address: bus.port(),
                data: bus.data,
                is_read: is_selected && bus.is_io_read(),
                is_write: is_selected && bus.is_io_write(),
            }
        };
        let now = access(bus);
        self.ppi.follow_bus(now, access(previous));

        // The disk unit goes through the edges of its own clock up to this one before it sees the changes of the 8255.
        self.elapse();
        if let Some(unit) = &mut self.disk_unit {
            unit.sync().set_reset(bus.reset);
        }
        self.update_cable();

        if now.is_read {
            self.ppi.read(now.address)
        } else {
            None
        }
    }

    /// Leaves the disk unit behind by one more edge of the clock of the PC-8001.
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
    use crate::disk_unit::{Model, ROM_SIZE};

    /// Leaving the disk unit behind has no effect on the values read from the 8255, which are the same as when the unit
    /// is brought up to date on every edge.
    #[test]
    fn late_disk_unit() {
        #[rustfmt::skip]
        const FIRMWARE: [u8; 14] = [
            0x3E, 0x91, // LD A, 0x91: port A as an input, and port B as an output
            0xD3, 0xFF, // OUT (0xFF), A
            0xDB, 0xFC, // IN A, (0xFC)
            0x47,       // LD B, A
            0x0C,       // INC C
            0x79,       // LD A, C
            0xA8,       // XOR B
            0xD3, 0xFD, // OUT (0xFD), A
            0x18, 0xF6, // JR -10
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
        for access in 0..2000u16 {
            // The first access sets the same mode as that of the disk unit. The others write port B and read port A,
            // after a delay that sometimes exceeds the maximum one of the scheduler.
            let (address, data) = match access {
                0 => (0xFF, 0x91),
                _ if access % 3 == 0 => (0xFD, access as u8),
                _ => (0xFC, 0),
            };
            let delay = if access % 100 == 99 { 10_000 } else { access * 7 % 61 };
            for edge in 0..delay + 4 {
                let is_active = edge >= delay;
                let bus = BusOutputs {
                    address,
                    data,
                    iorq: is_active,
                    rd: is_active && address == 0xFC,
                    wr: is_active && address != 0xFC,
                    ..BusOutputs::default()
                };
                let value = late.clock_edge(&bus, &previous);
                assert_eq!(punctual.clock_edge(&bus, &previous), value, "{access}, {edge}");
                punctual.disk_unit();
                values.extend(value);
                previous = bus;
            }
        }
        values.sort_unstable();
        values.dedup();
        assert!(values.len() > 200, "the disk unit answers with changing values");
    }

    /// A reset of the PC-8001 starts the firmware of the disk unit again and turns its motors off, but keeps its RAM.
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
