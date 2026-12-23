//! The IEEE-488 interface of the PC-8011: a µPD8255A and TTL chips at ports D0 to DF.
//!
//! The pages of NEC's manual that describe the ports (appendix A) are missing from the only known scan. They come from
//! the following articles, which agree with each other:
//! - 石井 et al., 水産工学研究所技報 漁船工学 6, March 1985, pp. 71-109, with a block diagram (p. 92). The unit is a
//!   GS-8011, which runs NEC's PROMs for the interface.
//! - 木下, インターフェース, April 1981, from p. 146, with the ports, the main parts of the circuit and the switches.
//! - 宮島, 固体物理 16(4), April 1981, pp. 22-23, with the bits of the control signals.
//! - 三枝, インターフェース, January 1983, from p. 272, with routines for the same ports.
//!
//! Only the first was read in full, and the others in the excerpts that the National Diet Library shows for a search.
//!
//! The ports are the following. A0 is only connected to the 8255 (石井, p. 92), so each of the last four is repeated at
//! the next address.
//!
//! | Port | Use                                                               |
//! |------|-------------------------------------------------------------------|
//! | D0   | Output of the data lines, on port A of the 8255                   |
//! | D1   | Input of the data lines, on port B of the 8255                    |
//! | D2   | Output of the control signals, on port C of the 8255              |
//! | D3   | Control register of the 8255, which programs set to 82            |
//! | D8   | Input of the control signals, with the same bits as port D2       |
//! | DA   | Address of the unit on bits 0 to 4, and slave mode on bit 5       |
//! | DC   | Output that lets go of NRFD, whatever the data                    |
//! | DE   | Output that enables the interrupts of ATN (bit 0) and SRQ (bit 1) |
//!
//! A bit is 1 when its line is active. The interface behaves as follows:
//! - The falling edges of ATN and SRQ each set a flip-flop that asks for an interrupt, on levels 0 and 1. The
//!   acknowledge of the interrupt clears it, and it stays clear while port DE disables it (石井, p. 98). A reset
//!   disables both (p. 92).
//! - A device has 200 ns to activate NRFD after ATN, which is too short for a program. The falling edge of ATN sets a
//!   flip-flop that does it, and port DC clears it. It stays clear while the interrupt of ATN is disabled, as a
//!   program only enables it when the unit is not the controller (木下, pp. 148-149; 石井, p. 92).
//! - The drivers are 7406 (木下, pp. 148-149). A reset makes the ports of the 8255 inputs, which leaves the inputs of the
//!   drivers floating. They are taken to read high, as for any TTL chip, so that all the lines are active until a
//!   program sets up the 8255. This would explain the IFC that 石井 et al. saw while N-BASIC starts (p. 98), as N-BASIC
//!   does not write to these ports.
//! - Bits 6 and 7 of port DA read high (p. 97). 木下 calls them general-purpose switch inputs.

use super::BusOutputs;
use crate::cpu::io::Outputs;
use crate::ieee488::Lines;
use crate::multimeter::Hp3438a;
use crate::pc8001::clock::CPU_EDGE;
use crate::ppi::{Access, Port, I8255};

/// The bits of port DE, and of the requests for an interrupt.
const ATN: u8 = 1 << 0;
const SRQ: u8 = 1 << 1;

/// What DIP switch SW3 sets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Ieee488Switches {
    /// The address of the unit on the bus, from 0 to 30.
    pub address: u8,
    /// Whether another computer controls the bus. Only programs use this setting and the address.
    pub is_slave: bool,
}

/// The interface, with the device that is connected to it.
#[derive(Default)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Ieee488 {
    pub(super) switches: Ieee488Switches,
    ppi: I8255,
    /// The interrupts that are enabled, and those that are requested.
    enabled: u8,
    requests: u8,
    /// Whether the flip-flop that activates NRFD is set.
    is_holding_nrfd: bool,
    /// The state of the bus after the previous edge.
    lines: Lines,
    /// The multimeter on the bus, if any. It is boxed so that the unit does not take much more space when there is
    /// none.
    pub(in crate::pc8001) multimeter: Option<Box<Hp3438a>>,
}

impl Ieee488 {
    /// Updates the interface and the bus after an edge of the clock of the PC-8001, given the state of the expansion
    /// bus after it and after the previous one. Returns the value that the interface drives on the data bus, if any.
    pub fn clock_edge(&mut self, bus: &BusOutputs, previous: &BusOutputs) -> Option<u8> {
        let is_accessed = bus.cpu.iorq || previous.cpu.iorq || bus.reset;
        if !is_accessed && self.multimeter.is_none() {
            return None;
        }

        if bus.reset {
            self.ppi.reset();
            self.enabled = 0;
        }
        let access = |cpu: &Outputs| {
            let is_selected = cpu.port() & 0xFC == 0xD0;
            Access {
                address: cpu.port(),
                data: cpu.data,
                is_read: is_selected && cpu.is_io_read(),
                is_write: is_selected && cpu.is_io_write(),
            }
        };
        let now = access(&bus.cpu);
        self.ppi.follow_bus(now, access(&previous.cpu));
        if let Some((port, data)) = bus.cpu.ended_io_write(&previous.cpu) {
            match port & 0xFE {
                0xDC => self.is_holding_nrfd = false,
                0xDE => self.enabled = data & (ATN | SRQ),
                _ => {}
            }
        }
        self.requests &= self.enabled;
        self.is_holding_nrfd &= self.enabled & ATN != 0;

        let mut lines = self.outputs();
        if let Some(multimeter) = &mut self.multimeter {
            multimeter.advance(CPU_EDGE, lines | multimeter.lines());
            lines = lines | multimeter.lines();
        }
        if lines.atn && !self.lines.atn && self.enabled & ATN != 0 {
            self.requests |= ATN;
            self.is_holding_nrfd = true;
            lines.nrfd = true;
        }
        if lines.srq && !self.lines.srq {
            self.requests |= self.enabled & SRQ;
        }
        self.lines = lines;

        if !bus.cpu.is_io_read() {
            return None;
        }
        match bus.cpu.port() & 0xFE {
            0xD0 | 0xD2 => {
                self.ppi.set_inputs(Port::B, lines.data);
                self.ppi.read(now.address)
            }
            0xD8 => Some(control_signals(&lines)),
            0xDA => {
                let Ieee488Switches { address, is_slave } = self.switches;
                Some(0xC0 | u8::from(is_slave) << 5 | address)
            }
            _ => None,
        }
    }

    /// Returns the lines that the interface drives.
    fn outputs(&self) -> Lines {
        let control = self.ppi.outputs(Port::C).pulled_up();
        Lines {
            data: self.ppi.outputs(Port::A).pulled_up(),
            srq: control & 1 << 7 != 0,
            atn: control & 1 << 6 != 0,
            ifc: control & 1 << 5 != 0,
            ren: control & 1 << 4 != 0,
            eoi: control & 1 << 3 != 0,
            dav: control & 1 << 2 != 0,
            nrfd: control & 1 << 1 != 0 || self.is_holding_nrfd,
            ndac: control & 1 << 0 != 0,
        }
    }

    /// Returns the interrupt levels that the interface requests, bit n for level n.
    pub fn requests(&self) -> u8 {
        self.requests
    }

    /// Clears the request whose vector is on the data bus in an interrupt acknowledge cycle.
    pub fn acknowledge(&mut self, vector: u8) {
        match vector {
            0x00 => self.requests &= !ATN,
            0x02 => self.requests &= !SRQ,
            _ => {}
        }
    }
}

/// Returns the control signals of the bus as the bits of port D8.
fn control_signals(lines: &Lines) -> u8 {
    let Lines { srq, atn, ifc, ren, eoi, dav, nrfd, ndac, .. } = *lines;
    [srq, atn, ifc, ren, eoi, dav, nrfd, ndac]
        .into_iter()
        .fold(0, |bits, line| bits << 1 | u8::from(line))
}
