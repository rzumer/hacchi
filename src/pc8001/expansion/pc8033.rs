//! The PC-8033, NEC's interface between the expansion bus and a mini disk unit such as the PC-8031.
//!
//! It is made for a PC-8001 without an expansion unit, as the PC-8011 has the same interface (PC-8031B/32B Mini Disk
//! Unit Reference Manual, section 2.1). The disk unit has its own CPU, which exchanges commands and data with N-BASIC
//! through a µPD8255A at ports FC to FF (PC-8011B Expansion Unit Reference Manual, p. A-8), with a handshake on
//! port C.
//!
//! No schematic of the PC-8033 was found. Its circuit follows an open-hardware clone by barbeque
//! (<https://github.com/barbeque/pc8033-clone-interface>), whose schematic has the 8255, a 74LS30 that selects it when
//! A2-A7 are high, 74LS32 gates that pass RD and WR during I/O cycles, an inverter for RESET, and a jumper that ties
//! EXTON to ground. Only the lower byte of the address is decoded, so that the ports are repeated in every block of 256
//! addresses. A real PC-8033 has the same chips, "8255、LS04、LS30、LS32", and passes RESET through the inverter to the
//! 8255, and through it again to the disk unit (Ryo Mukai, "PC-8033の中身", 2020, with a photograph of its board). Its
//! ports have pull-up resistors of 5.1 kΩ, where the clone has 4.7 kΩ, so that the inputs read high without a disk
//! unit.

use super::{BusInputs, BusOutputs, Device};
use crate::disk_unit::Pc8031;
use crate::ppi::{Access, Port, I8255};

/// The edges of the clock of the disk unit for each edge of the clock of the PC-8001, as the ratio of two integers:
/// 4 MHz against 3.9936 MHz.
const UNIT_EDGES: (u32, u32) = (625, 624);

/// A PC-8033, with the disk unit on its cable, if any.
#[derive(Default)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Pc8033 {
    ppi: I8255,
    /// The state of the bus after the previous edge, whose data the 8255 takes at the end of a write.
    previous: BusOutputs,
    disk_unit: Option<Pc8031>,
    /// The fraction of an edge of the clock of the disk unit that is due, in units of the denominator of
    /// [`UNIT_EDGES`].
    unit_phase: u32,
}

impl Pc8033 {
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

/// Returns the bus as the 8255 sees it, which it selects at ports FC to FF.
fn access(bus: &BusOutputs) -> Access {
    let is_selected = bus.iorq && bus.address as u8 & 0xFC == 0xFC;
    Access {
        address: bus.address as u8,
        data: bus.data,
        is_read: is_selected && bus.rd,
        is_write: is_selected && bus.wr,
    }
}

impl Device for Pc8033 {
    fn clock_edge(&mut self, bus: &BusOutputs) -> BusInputs {
        if bus.reset {
            self.ppi.reset();
        }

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

        BusInputs {
            data: if now.is_read { self.ppi.read(now.address) } else { None },
            exton: true,
            ..BusInputs::default()
        }
    }
}
