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
use crate::ppi::I8255;

/// A PC-8033 without a disk unit.
#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Pc8033 {
    ppi: I8255,
    /// The state of the bus after the previous edge, whose data the 8255 takes at the end of a write.
    previous: BusOutputs,
}

/// Returns whether the bus selects the 8255 for a read or a write.
fn access(bus: &BusOutputs) -> (bool, bool) {
    let is_selected = bus.iorq && bus.address as u8 & 0xFC == 0xFC;
    (is_selected && bus.rd, is_selected && bus.wr)
}

impl Device for Pc8033 {
    fn clock_edge(&mut self, bus: &BusOutputs) -> BusInputs {
        if bus.reset {
            self.ppi.reset();
        }

        let (is_reading, is_writing) = access(bus);
        let (was_reading, was_writing) = access(&self.previous);
        let address = bus.address as u8;
        let previous_address = self.previous.address as u8;
        if was_reading && !is_reading {
            self.ppi.end_read(previous_address);
        }
        if was_writing && !is_writing {
            self.ppi.write(previous_address, self.previous.data);
        }
        if is_reading && !was_reading {
            self.ppi.start_read(address);
        }
        if is_writing && !was_writing {
            self.ppi.start_write(address);
        }
        self.previous = *bus;

        BusInputs {
            data: if is_reading { self.ppi.read(address) } else { None },
            exton: true,
            ..BusInputs::default()
        }
    }
}
