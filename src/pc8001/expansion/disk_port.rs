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

/// The 8255 of the port, with the disk unit on its cable, if any.
#[derive(Default)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct DiskPort {
    ppi: I8255,
    /// The state of the bus after the previous edge, whose data the 8255 takes at the end of a write.
    previous: BusOutputs,
    disk_unit: Option<Pc8031>,
    /// The fraction of an edge of the clock of the disk unit that is due, in units of the denominator of
    /// [`UNIT_EDGES`].
    unit_phase: u32,
}

impl DiskPort {
    pub fn connect(&mut self, unit: Pc8031) {
        self.disk_unit = Some(unit);
        self.update_cable();
    }

    pub fn disconnect(&mut self) -> Option<Pc8031> {
        let unit = self.disk_unit.take();
        self.update_cable();
        unit
    }

    pub fn disk_unit(&mut self) -> Option<&mut Pc8031> {
        self.disk_unit.as_mut()
    }

    #[cfg(feature = "state")]
    pub fn disk_unit_ref(&self) -> Option<&Pc8031> {
        self.disk_unit.as_ref()
    }

    /// Updates the 8255 and the disk unit after an edge of the clock of the PC-8001. Returns the value that the 8255
    /// drives on the data bus, if any.
    pub fn clock_edge(&mut self, bus: &BusOutputs) -> Option<u8> {
        if bus.reset {
            self.ppi.reset();
        }

        let access = |bus: &BusOutputs| {
            let is_selected = bus.iorq && bus.address as u8 & 0xFC == PORTS;
            Access {
                address: bus.address as u8,
                data: bus.data,
                is_read: is_selected && bus.rd,
                is_write: is_selected && bus.wr,
            }
        };
        let now = access(bus);
        self.ppi.follow_bus(now, access(&self.previous));
        self.previous = *bus;

        if let Some(unit) = &mut self.disk_unit {
            self.unit_phase += UNIT_EDGES.0;
            while self.unit_phase >= UNIT_EDGES.1 {
                self.unit_phase -= UNIT_EDGES.1;
                unit.clock_edge();
            }
        }
        self.update_cable();

        if now.is_read {
            self.ppi.read(now.address)
        } else {
            None
        }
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
