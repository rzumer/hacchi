//! The signals of the expansion bus.

use crate::cpu::io::Outputs;
use crate::ppi::Access;
use std::ops::RangeInclusive;

/// The signals that the PC-8001 drives on the expansion bus, with active signals as `true` whatever their level.
///
/// The memory and I/O strobes only come from the CPU: while the DMA controller has the bus, IC38 leaves them inactive,
/// so devices do not take part in its transfers.
///
/// The bus also carries the timing signals of the dynamic RAM of the board (RAS0, RAS1, MUX and WE, p. 3), for
/// additional memory to share. The PC-8012 passes them to its slots for RAM cards (PC-8001mkII User's Manual, pp. 13-15
/// and 13-16; I/O, October 1984, p. 238). They are left out, as a device can find the cycles that they time from the
/// other signals.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct BusOutputs {
    /// The address on AB0-AB15, the data on DB0-DB7, which only comes from the CPU during a write cycle, and the
    /// control signals. The connector has no pin for BUSACK.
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

/// The signals that devices on the expansion bus drive, with active signals as `true` whatever their level.
///
/// The default value is what the board sees when nothing is connected.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct BusInputs {
    /// The value that a device puts on DB0-DB7, during a read cycle or an interrupt acknowledge cycle.
    pub data: Option<u8>,
    /// INT, which goes straight to the CPU. The board of the PC-8001 has no source of interrupts.
    pub int: bool,
    /// NMI, which goes straight to the CPU.
    pub nmi: bool,
    /// WAIT, which is combined with the WAIT signal of the board (IC9). NEC warns that the dynamic RAM is not refreshed
    /// during WAIT states, and may lose its contents if they last too long (PC-8011B manual, p. 6-4).
    pub wait: bool,
    /// BUSRQ, which takes the bus away from the CPU once its machine cycle ends. The connector has no pin for it, and
    /// only the graphics of the PC-8001mkII use it.
    pub busrq: bool,
    /// EXTON, which expansion units activate to tell N-BASIC that they are there. It is read from bit 3 of port 40.
    pub exton: bool,
    /// ROMDS0-ROMDS3, each of which disables one of the ROM sockets, in the order of their addresses (IC6, p. 4). This
    /// lets a device answer reads from the addresses of that socket instead.
    pub rom_disable: [bool; 4],
}
