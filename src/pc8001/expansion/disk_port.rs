//! The port of NEC's expansion units for a mini disk unit such as the PC-8031: a µPD8255A at ports FC to FF, whose
//! ports A, B and C go to the cable of the disk unit (PC-8011B Expansion Unit Reference Manual, p. A-8). The PC-8033
//! is this port alone, and the PC-8011, PC-8012 and PC-8013 have it as well (NEC catalogues of the PC-8011, PC-8012
//! and PC-8013).
//!
//! The disk unit has its own CPU, which exchanges commands and data with N-BASIC through the 8255, with a handshake on
//! port C.

use super::BusOutputs;
use crate::disk_unit::Pc8031;
use crate::ppi::{Access, Port, I8255};

/// The first of the four ports of the 8255. It is selected when A2-A7 are high (see [`super::pc8033`]).
const PORTS: u8 = 0xFC;
/// The edges of the clock of the disk unit for each edge of the clock of the PC-8001, as the ratio of two integers:
/// 4 MHz against 3.9936 MHz.
const UNIT_EDGES: (u32, u32) = (625, 624);
/// The most edges that the disk unit can be late by, which is about half a millisecond.
const MAX_LATE_EDGES: u32 = 0x1000;

/// The 8255 of the port, with the disk unit on its cable, if any.
///
/// The disk unit only has an effect on the PC-8001 through this 8255, and the reverse, so nothing can tell when it runs
/// between two accesses to the 8255. It is left late in the meantime, and makes up for it at once before the next access,
/// which is much faster than to alternate between both machines on every edge.
#[derive(Default)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct DiskPort {
    ppi: I8255,
    disk_unit: Option<Pc8031>,
    /// The fraction of an edge of the clock of the disk unit that is due, in units of the denominator of
    /// [`UNIT_EDGES`].
    unit_phase: u32,
    /// The edges of the clock of the PC-8001 that the disk unit has yet to go through.
    late_edges: u32,
}

impl DiskPort {
    pub fn connect(&mut self, unit: Pc8031) {
        self.late_edges = 0;
        self.disk_unit = Some(unit);
        self.update_cable();
    }

    pub fn disconnect(&mut self) -> Option<Pc8031> {
        self.catch_up();
        let unit = self.disk_unit.take();
        self.update_cable();
        unit
    }

    pub fn disk_unit(&mut self) -> Option<&mut Pc8031> {
        self.catch_up();
        self.disk_unit.as_mut()
    }

    #[cfg(feature = "state")]
    pub fn disk_unit_ref(&self) -> Option<&Pc8031> {
        self.disk_unit.as_ref()
    }

    /// Updates the 8255 and the disk unit after an edge of the clock of the PC-8001, given the state of the bus after it
    /// and after the previous one. Returns the value that the 8255 drives on the data bus, if any.
    pub fn clock_edge(&mut self, bus: &BusOutputs, previous: &BusOutputs) -> Option<u8> {
        let is_accessed = bus.iorq || previous.iorq || bus.reset;
        if !is_accessed && !self.ppi.has_handshake() {
            self.late_edges += 1;
            if self.late_edges == MAX_LATE_EDGES {
                self.catch_up();
            }
            return None;
        }
        self.catch_up();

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

        self.late_edges = 1;
        self.catch_up();

        if now.is_read {
            self.ppi.read(now.address)
        } else {
            None
        }
    }

    /// Runs the disk unit for the edges that it is late by, during which the outputs of the 8255 did not change, and
    /// updates the cable.
    fn catch_up(&mut self) {
        let late_edges = std::mem::take(&mut self.late_edges);
        if late_edges == 0 {
            return;
        }
        if let Some(unit) = &mut self.disk_unit {
            self.unit_phase += UNIT_EDGES.0 * late_edges;
            unit.run(self.unit_phase / UNIT_EDGES.1);
            self.unit_phase %= UNIT_EDGES.1;
        }
        self.update_cable();
    }

    /// Connects the 8255 of the disk unit to this one: port B of each one goes to port A of the other, and the upper
    /// half of port C of each one to the lower half of the port C of the other (PC-Techknow 8801mkII, pp. 172-175).
    /// Without a disk unit, the inputs are pulled up.
    fn update_cable(&mut self) {
        let (b, c) = (self.ppi.outputs(Port::B).pulled_up(), self.ppi.outputs(Port::C).pulled_up());
        match &mut self.disk_unit {
            Some(unit) => {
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

    /// The value that the 8255 returns does not depend on whether the disk unit is late: a port that runs it on every
    /// edge gives the same ones as a port that leaves it late.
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
            // The first access sets the same mode as that of the disk unit. The others write port B and read port A, after a
            // delay that sometimes exceeds the most that the unit can be late by.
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
                punctual.catch_up();
                values.extend(value);
                previous = bus;
            }
        }
        values.sort_unstable();
        values.dedup();
        assert!(values.len() > 200, "the disk unit answers with changing values");
    }
}
