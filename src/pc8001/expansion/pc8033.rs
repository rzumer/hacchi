//! The PC-8033, NEC's interface between the expansion bus and a mini disk unit such as the PC-8031.
//!
//! It is made for a PC-8001 without an expansion unit, as the PC-8011 has the same interface (PC-8031B/32B Mini Disk
//! Unit Reference Manual, section 2.1).
//!
//! No schematic of the PC-8033 was found. Its circuit follows an open-hardware clone by barbeque
//! (<https://github.com/barbeque/pc8033-clone-interface>), whose schematic has the 8255, a 74LS30 that selects it when
//! A2-A7 are high, 74LS32 gates that pass RD and WR during I/O cycles, an inverter for RESET, and a jumper that ties
//! EXTON to ground. Only the lower byte of the address is decoded, so that the ports are repeated in every block of 256
//! addresses. A real PC-8033 has the same chips, "8255、LS04、LS30、LS32", and passes RESET through the inverter to the
//! 8255, and through it again to the disk unit (Ryo Mukai, "PC-8033の中身", 2020, with a photograph of its board). Its
//! ports have pull-up resistors of 5.1 kΩ, where the clone has 4.7 kΩ, so that the inputs read high without a disk
//! unit.

use super::{BusInputs, BusOutputs, Device, DiskPort};

/// A PC-8033, with the disk unit on its cable, if any.
#[derive(Default)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Pc8033 {
    pub(super) disk_port: DiskPort,
}

impl Device for Pc8033 {
    fn clock_edge(&mut self, bus: &BusOutputs) -> BusInputs {
        let data = self.disk_port.clock_edge(bus, |bus| bus.address as u8 & 0xFC == 0xFC);
        BusInputs { data, exton: true, ..BusInputs::default() }
    }
}
