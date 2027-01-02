//! The bus that carries the signals of the CPU to the circuits and devices around it.

use crate::cpu::io::Outputs;
use crate::ppi::Access;
use std::ops::RangeInclusive;

/// The value read when nothing drives the data bus.
///
/// The CPU of the PC-8001 reads the bus through a buffer (IC21), whose inputs are joined by those of the output latches
/// (IC14, IC15, IC26 and IC27). The schematic does not show any pull-up resistors, but the inputs of such LS-TTL chips
/// supply current themselves, and are only low when something draws it. The PC-8001mkII has such inputs on the data bus
/// of its CPU as well (PS, see `pc8001::mk2`, IC28 and IC31), and so does the first PC-8801 (川村清, PC-8801 N88-BASIC
/// 解析マニュアル, 1982, p. 237, IC156). No measurement on these machines was found to confirm it, but unused ports read FF
/// on a PC-8801FH (<https://github.com/MiSTer-devel/PC88_MiSTer/pull/239>). That one may have pull-up resistors on this
/// bus though, like the PC-8801mkII (PC-Techknow 8801mkII, 1985, p. 306, MR13) and the PC-8001mkIISR (TM, see
/// `pc8001::mk2::sr`, MR24).
///
/// When a device on the expansion bus drives the data bus at the same time as the board, which working hardware never
/// does, the result is taken to be the AND of both. A low output wins, as LS-TTL outputs sink more current at a low
/// level than they source at a high one: 24 mA against 2.6 mA for the 74LS367 that buffers the status of port 40
/// (IC25), and against 15 mA for a 74LS245 (Texas Instruments, SN74LS367A and SN74LS245 data sheets).
pub const FLOATING_BUS: u8 = 0xFF;

/// The signals that the board drives on its expansion bus or in its slots, with active signals as `true` whatever their
/// level.
///
/// The memory and I/O strobes only come from the CPU. While the DMA controller has the bus, IC38 leaves them inactive
/// on the PC-8001, so devices do not take part in its transfers.
///
/// The expansion bus of the PC-8001 also carries the timing signals of the dynamic RAM of the board (RAS0, RAS1, MUX
/// and WE, p. 3), for additional memory to share. The PC-8012 passes them to its slots for RAM cards (PC-8001mkII
/// User's Manual, pp. 13-15 and 13-16; I/O, October 1984, p. 238). They are left out, as a device can find the cycles
/// that they time from the other signals.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct BusOutputs {
    /// The address on AB0-AB15, the data on DB0-DB7, which only comes from the CPU during a write cycle, and the
    /// control signals. The expansion bus has no pin for BUSACK.
    pub cpu: Outputs,
    pub reset: bool,
    /// φ, the CPU clock (3.9936 MHz).
    pub clock: bool,
    /// SCLOCK, a clock of 76.8 kHz with a duty cycle of 50%, which NEC suggests for baud rates (PC-8011B manual,
    /// p. 6-5). Its expansion units divide it down to 600 Hz for interrupts (月刊マイコン, June 1981, p. 123).
    pub sclock: bool,
}

impl BusOutputs {
    /// Returns the access of the CPU to a chip at the given ports.
    pub fn access(&self, ports: RangeInclusive<u8>) -> Access {
        let port = self.cpu.port();
        let is_selected = ports.contains(&port);
        Access {
            address: port,
            data: self.cpu.data,
            is_read: is_selected && self.cpu.is_io_read(),
            is_write: is_selected && self.cpu.is_io_write(),
        }
    }
}
