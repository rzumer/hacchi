//! The lines of the IEEE-488 bus, also called HP-IB or GP-IB, which connects up to 15 instruments, computers and
//! printers.
//!
//! One of them, the controller, chooses which device sends data, the talker, and which ones receive it, the listeners.
//! To do so, it activates ATN and sends commands on the data lines. A device reads the bytes that follow as data once
//! ATN is inactive again.
//!
//! Each byte is transferred with a handshake on three lines, so that the slowest device sets the pace. A device that
//! receives bytes releases NRFD when it is ready for one. The sender puts the byte on the data lines, and activates DAV
//! once no device drives NRFD. A device releases NDAC when it has read the byte, and the sender releases DAV once no
//! device drives NDAC.

use std::ops::BitOr;

/// The lines that a device drives, or the state of the whole bus. The lines are active low and have pull-up resistors,
/// so a line is active, or `true`, if at least one device drives it. The [`BitOr`] of what each device drives is
/// therefore the state of the bus.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Lines {
    /// DIO1 to DIO8, in bits 0 to 7.
    pub data: u8,
    /// Data valid.
    pub dav: bool,
    /// Not ready for data.
    pub nrfd: bool,
    /// Not data accepted.
    pub ndac: bool,
    /// Attention: the controller sends commands.
    pub atn: bool,
    /// Interface clear, which ends every transfer.
    pub ifc: bool,
    /// Service request, from any device to the controller.
    pub srq: bool,
    /// Remote enable, which lets the controller take the place of the front panels.
    pub ren: bool,
    /// End or identify, which marks the last byte of a message.
    pub eoi: bool,
}

impl BitOr for Lines {
    type Output = Self;

    fn bitor(self, other: Self) -> Self {
        Self {
            data: self.data | other.data,
            dav: self.dav | other.dav,
            nrfd: self.nrfd | other.nrfd,
            ndac: self.ndac | other.ndac,
            atn: self.atn | other.atn,
            ifc: self.ifc | other.ifc,
            srq: self.srq | other.srq,
            ren: self.ren | other.ren,
            eoi: self.eoi | other.eoi,
        }
    }
}
