//! The PC-8033, NEC's interface between the expansion bus and a mini disk unit such as the PC-8031.
//!
//! It is made for a PC-8001 without an expansion unit, as the PC-8011 has the same interface (PC-8031B/32B Mini Disk
//! Unit Reference Manual, section 2.1).
//!
//! Its schematic is in 月刊マイコン (May 1981, p. 128):
//! - A 74LS30 selects the µPD8255A when A2-A7 are high. Only the lower byte of the address is decoded, so that the
//!   ports are repeated in every block of 256 addresses. 74LS32 gates pass RD and WR during I/O cycles.
//! - RESET goes through an inverter to the 8255, and through a second one to the disk unit (74LS04).
//! - The three ports have pull-up resistors of 5.1 kΩ, so that the inputs read high without a disk unit.
//! - EXTON is grounded.
//!
//! The board of a real PC-8033 has the same chips and resistors (Ryo Mukai, "PC-8033の中身", 2020,
//! <https://web.archive.org/web/20211107030655/https://blog.goo.ne.jp/tk-80/e/6ac4226f93ae2f80224ee7fcf31cb796>).

use super::{BusInputs, Device};
use crate::circuits::bus::BusOutputs;
use crate::circuits::disk_port::DiskPort;

/// A PC-8033, with the disk unit on its cable, if any.
#[derive(Default)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Pc8033 {
    pub(super) disk_port: DiskPort,
}

impl Device for Pc8033 {
    fn clock_edge(&mut self, bus: &BusOutputs, previous: &BusOutputs) -> BusInputs {
        let data = self.disk_port.clock_edge(bus, previous);
        BusInputs { data, exton: true, ..BusInputs::default() }
    }
}
