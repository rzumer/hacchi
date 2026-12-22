//! An emulator of the Intel 8255A programmable peripheral interface (PPI), and of its NEC equivalent the µPD8255A.
//!
//! Comments refer to the following documents by the name of their author, with the year if needed:
//! - Intel, "8255A/8255A-5", 1979 Peripheral Design Handbook, p. 1-52 to 1-72.
//! - Intel, "8255A Programmable Peripheral Interface Applications", application note in the same book, p. 2-115 to
//!   2-145. It states what writes to port C do in modes 1 and 2, which the data sheet does not.
//! - NEC, "µPD8255, µPD8255A-5", 1980 Microcomputer Catalog, p. 367 to 373, and "µPD8255A-2, µPD8255A-5", 1984
//!   Microcomputer Catalog, p. 6-213 to 6-219. The PC-8011B Expansion Unit Reference Manual reprints the former
//!   (appendix E).
//! - Mitsubishi, "M5L8255AP", 1980 LSI Data Book, p. 9-63 to 9-73, and Oki, "MSM82C55A-2", 1990 Microprocessor Data
//!   Book, p. 329 to 343. These are compatible chips, which are only referred to where Intel and NEC are silent. The
//!   latter is a CMOS design that clears its port latches on reset, unlike what NEC says of its own.
//! - NEC, "µPD71055 Parallel Interface Unit", 1987 data sheet, and Harris, "82C55A", 1998 data sheet. These are later
//!   CMOS designs with the same function, which only support an assumption.
//! - A. Osborne, "An Introduction to Microcomputers, Volume II", 1977, on the Intel 8255 that came before the 8255A.
//! - CPCWiki, "8255", on the chips of Mitsubishi, NEC and Toshiba that Amstrad CPCs have, which programs rely on.
//!
//! The chip has three ports of 8 bits. Group A is made of port A and the upper half of port C, and group B of port B
//! and the lower half of port C. Each group works in a mode of its own:
//! - Mode 0, in which each port and each half of port C is an input or an output. Outputs are latched, inputs are not.
//! - Mode 1, in which port A or B is an input or an output with a handshake, through 3 bits of port C. The others
//!   remain inputs or outputs as in mode 0.
//! - Mode 2, for group A only, in which port A is both an input and an output, with a handshake through 5 bits of
//!   port C.
//!
//! The bits of port C that carry the handshake of a port are the following (Intel, p. 1-60 to 1-63):
//!
//! | Bit | Mode 1, input | Mode 1, output | Mode 2 |
//! |-----|---------------|----------------|--------|
//! | 7   |               | OBF A          | OBF A  |
//! | 6   |               | ACK A          | ACK A  |
//! | 5   | IBF A         |                | IBF A  |
//! | 4   | STB A         |                | STB A  |
//! | 3   | INTR A        | INTR A         | INTR A |
//! | 2   | STB B         | ACK B          |        |
//! | 1   | IBF B         | OBF B          |        |
//! | 0   | INTR B        | INTR B         |        |
//!
//! Where the documents are silent, the following is assumed:
//! - The interrupt enable (INTE) flip-flops are the bits of the output latch of port C at the position of the strobe
//!   inputs, STB and ACK. Intel only says that they are set and reset through those bits, and that reads of port C
//!   return them there, but its application note warns that "if a write to Port C is issued, the INTEA and INTEB bits
//!   may be inadvertently modified", while the flags and INTR "will not be modified" (p. 2-121), and a change of mode
//!   resets both (Intel, p. 1-55 and 1-56). Writes to port C therefore write every bit of its latch, which only
//!   reaches the pins that are outputs in mode 0 or are left over by modes 1 and 2. This agrees with Intel's
//!   instruction to set the outputs left over in the upper half with bit set/reset (p. 1-65), since a write to port C
//!   would also change the INTE flip-flops there. Other designs differ: Osborne says that port C of the 8255 "cannot"
//!   be written as a whole in modes 1 and 2, and NEC that the µPD71055 only lets it be in mode 0 (p. 10).
//! - Every write of a mode resets the output latches and the handshake, even if the mode is the same. Intel says that
//!   they are reset "whenever the mode is changed" (p. 1-55), and NEC does not mention it, but Harris says that an
//!   output port "is initialized to all zeros when the control word is written", and CPCWiki warns that on the CPC,
//!   "Writing to PIO Control Register (with Bit7 set), automatically resets PIO Ports A,B,C to 00h each!"
//! - A reset does likewise, as it sets the chip to mode 0 with every port as an input. Intel does not say what
//!   happens to the output latches, NEC only says that the input latches are not cleared, and Mitsubishi that every
//!   register is. It does not matter: the latches only reach the pins after a write of the mode, which clears them.
//! - Reading an output port returns its latch, as Intel's application note relies on (p. 2-120), and this applies to
//!   the bits of port C. In mode 2, reading port A returns its input latch.
//! - Reading the control register leaves the data bus floating. Intel and Mitsubishi call it an illegal condition, and
//!   only later CMOS designs return the control word, such as Harris's. The chips of Mitsubishi, NEC and Toshiba in
//!   the Amstrad CPC "can give a different pattern of values that are read back" (CPCWiki), but these are not known.
//! - INTR follows the function that every data sheet prints next to the timing of mode 2, from the levels of IBF, OBF,
//!   INTE, STB, ACK, RD and WR, rather than the edges that their text describes. It only differs when INTE is set
//!   while a flag is already active, in which case INTR becomes active at once. The µPD71055 describes its own as such
//!   a level: "INT become high level when RIE [...] is 1 and STB, IBF and RD are all high" (p. 17). RD and WR only
//!   reset INTR when they select the port of its group.
//! - IBF is set for as long as STB is low, and OBF is reset for as long as ACK is low, as Intel words it (p. 1-60 and
//!   1-61), rather than on their falling edges as Mitsubishi and Oki word it. The input latch of a port holds the
//!   value of its pins while STB is low, as data must only be valid around the rising edge (Intel, p. 1-69). The
//!   latch of the µPD71055 does likewise: "if STB becomes low level before IBF becomes low, the contents of the port
//!   latch will change" (p. 18).
//!
//! The NEC µPD8255, which came before the µPD8255A, takes data on the falling edge of WR instead of the rising one
//! (NEC 1980, p. 370). It is not emulated, and neither are the delays of the outputs, which are only documented as
//! maximums.

/// A port of the chip.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Port {
    A,
    B,
    C,
}

/// The levels that the chip drives on the pins of a port. The other pins are in the high-impedance state.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct PortOutputs {
    /// The levels of the pins, with `1` for high, and `0` for those that the chip does not drive.
    pub levels: u8,
    /// The pins that the chip drives.
    pub driven: u8,
}

impl PortOutputs {
    /// Returns the levels of the pins, with those that the chip does not drive pulled up.
    pub fn pulled_up(&self) -> u8 {
        self.levels | !self.driven
    }
}

/// The bus as the chip sees it at an edge of the clock of the processor: whether it is selected for a read or for a
/// write, and the address and the data on the bus.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Access {
    pub address: u8,
    pub data: u8,
    pub is_read: bool,
    pub is_write: bool,
}

/// The bits of port C that carry a handshake in one direction: a strobe input, which is STB for an input and ACK for
/// an output, and a flag output, which is IBF for an input and OBF for an output.
#[derive(Clone, Copy)]
struct Handshake {
    strobe: u8,
    flag: u8,
}

/// The handshake of a group in mode 1 or 2.
#[derive(Clone, Copy)]
struct Group {
    /// The port of the group, as an index.
    port: usize,
    input: Option<Handshake>,
    output: Option<Handshake>,
    /// The bit of port C that carries INTR.
    intr: u8,
}

impl Group {
    /// Returns the bits of port C that are outputs of the handshake.
    fn outputs(&self) -> u8 {
        let flags =
            [self.input, self.output].into_iter().flatten().map(|handshake| 1 << handshake.flag);
        flags.fold(1 << self.intr, |bits, flag| bits | flag)
    }

    /// Returns the bits of port C that are inputs of the handshake.
    fn inputs(&self) -> u8 {
        let strobes = [self.input, self.output].into_iter().flatten();
        strobes.fold(0, |bits, handshake| bits | 1 << handshake.strobe)
    }
}

/// The bits of the mode word (Intel, p. 1-55).
mod mode {
    pub const SET: u8 = 1 << 7;
    pub const GROUP_A: u8 = 0b11 << 5;
    pub const GROUP_A_MODE_1: u8 = 0b01 << 5;
    pub const PORT_A_INPUT: u8 = 1 << 4;
    pub const UPPER_C_INPUT: u8 = 1 << 3;
    pub const GROUP_B_MODE_1: u8 = 1 << 2;
    pub const PORT_B_INPUT: u8 = 1 << 1;
    pub const LOWER_C_INPUT: u8 = 1 << 0;
    /// The mode after a reset: mode 0 for both groups, with every port as an input.
    pub const RESET: u8 = SET | PORT_A_INPUT | UPPER_C_INPUT | PORT_B_INPUT | LOWER_C_INPUT;
}

/// An Intel 8255A or NEC µPD8255A.
///
/// The CPU accesses it through [`Self::follow_bus`], which finds the edges of RD and WR while the chip is selected, and
/// [`Self::read`], which gives the value on the data bus for as long as RD is active. Each edge also has a method of
/// its own, with the address on A0 and A1. Read cycles go through [`Self::start_read`] and [`Self::end_read`], and
/// write cycles through [`Self::start_write`] and [`Self::write`], which takes the data on the rising edge of WR
/// (Intel, p. 1-69).
#[derive(Clone, Debug)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct I8255 {
    mode: u8,
    /// The output latches of the ports.
    latches: [u8; 3],
    /// The input latches of ports A and B, which strobes load in modes 1 and 2.
    input_latches: [u8; 2],
    /// The levels that the peripherals drive on the pins of the ports.
    pins: [u8; 3],
    /// The IBF and OBF flip-flops of ports A and B, as active signals.
    ibf: [bool; 2],
    obf: [bool; 2],
    /// The ports that are being read or written, while RD or WR is active.
    reading: Option<u8>,
    writing: Option<u8>,
    /// What the chip drives on the pins of the ports.
    outputs: [PortOutputs; 3],
}

impl Default for I8255 {
    /// Returns a chip that was just reset. The peripherals drive every pin high until they are told otherwise.
    fn default() -> Self {
        let mut chip = Self {
            mode: mode::RESET,
            latches: [0; 3],
            input_latches: [0; 2],
            pins: [0xFF; 3],
            ibf: [false; 2],
            obf: [false; 2],
            reading: None,
            writing: None,
            outputs: [PortOutputs::default(); 3],
        };
        chip.reset();
        chip
    }
}

impl I8255 {
    /// Resets the chip, which puts both groups in mode 0 with every port as an input (Intel, p. 1-54).
    pub fn reset(&mut self) {
        self.reading = None;
        self.writing = None;
        self.set_mode(mode::RESET);
    }

    /// Follows the read and write cycles of the bus from an edge of the clock of the processor to the next: a read
    /// begins and ends with RD, and a write takes its data at the end of WR.
    pub fn follow_bus(&mut self, now: Access, previous: Access) {
        if previous.is_read && !now.is_read {
            self.end_read(previous.address);
        }
        if previous.is_write && !now.is_write {
            self.write(previous.address, previous.data);
        }
        if now.is_read && !previous.is_read {
            self.start_read(now.address);
        }
        if now.is_write && !previous.is_write {
            self.start_write(now.address);
        }
    }

    /// Begins a read cycle, on the falling edge of RD.
    pub fn start_read(&mut self, address: u8) {
        self.reading = Some(address & 0b11);
        self.update();
    }

    /// Returns the value that the chip drives on the data bus during a read cycle. Inputs are not latched in mode 0,
    /// so it follows them.
    pub fn read(&self, address: u8) -> Option<u8> {
        match address & 0b11 {
            0 => Some(self.read_port(Port::A)),
            1 => Some(self.read_port(Port::B)),
            2 => Some(self.read_port_c()),
            _ => None,
        }
    }

    /// Ends a read cycle, on the rising edge of RD, which resets IBF if it read the input latch of a port.
    pub fn end_read(&mut self, address: u8) {
        self.reading = None;
        let port = usize::from(address & 0b11);
        if port < 2 && self.group(port).is_some_and(|group| group.input.is_some()) {
            self.ibf[port] = false;
        }
        self.update();
    }

    /// Begins a write cycle, on the falling edge of WR.
    pub fn start_write(&mut self, address: u8) {
        self.writing = Some(address & 0b11);
        self.update();
    }

    /// Ends a write cycle, on the rising edge of WR, with the value on the data bus.
    pub fn write(&mut self, address: u8, value: u8) {
        self.writing = None;
        match address & 0b11 {
            port @ (0 | 1) => {
                let port = usize::from(port);
                self.latches[port] = value;
                // OBF is set by the rising edge of WR (Intel, p. 1-61).
                if self.group(port).is_some_and(|group| group.output.is_some()) {
                    self.obf[port] = true;
                }
            }
            2 => self.latches[2] = value,
            _ if value & mode::SET != 0 => self.set_mode(value),
            _ => {
                // Bit set/reset: bits 1 to 3 select a bit of port C, and bit 0 is its new value (Intel, p. 1-56).
                let bit = 1 << (value >> 1 & 0b111);
                self.latches[2] =
                    if value & 1 != 0 { self.latches[2] | bit } else { self.latches[2] & !bit };
            }
        }
        self.update();
    }

    /// Sets the levels that the peripherals drive on the pins of a port, with `1` for high. Those of the pins that the
    /// chip drives itself are ignored.
    pub fn set_inputs(&mut self, port: Port, levels: u8) {
        if self.pins[port as usize] != levels {
            self.pins[port as usize] = levels;
            self.update();
        }
    }

    /// Returns what the chip drives on the pins of a port.
    pub fn outputs(&self, port: Port) -> PortOutputs {
        self.outputs[port as usize]
    }

    /// Returns whether a group is in mode 1 or 2, where the state of the chip depends on its inputs. In mode 0, they
    /// only matter while they are read.
    pub fn has_handshake(&self) -> bool {
        self.groups().next().is_some()
    }

    /// Works out what the chip drives on the pins of a port from its state.
    fn drive(&self, port: Port) -> PortOutputs {
        let (levels, driven) = match port {
            Port::A | Port::B => {
                let index = port as usize;
                let is_driven = match self.group(index) {
                    // In mode 2, port A only drives its pins while ACK is low (Intel, p. 1-62).
                    Some(group) if group.input.is_some() && group.output.is_some() => {
                        !self.is_high(group.output.map_or(0, |handshake| handshake.strobe))
                    }
                    Some(group) => group.output.is_some(),
                    None => !self.is_input(index),
                };
                (self.latches[index], if is_driven { 0xFF } else { 0 })
            }
            Port::C => {
                let (handshake, levels) = self.handshake_outputs();
                (levels | self.latches[2] & !handshake, handshake | self.port_c_outputs())
            }
        };
        PortOutputs { levels: levels & driven, driven }
    }

    fn set_mode(&mut self, value: u8) {
        self.mode = value;
        self.latches = [0; 3];
        self.ibf = [false; 2];
        self.obf = [false; 2];
        self.update();
    }

    /// Returns whether port A (0) or B (1) is an input, which has no meaning for port A in mode 2.
    fn is_input(&self, port: usize) -> bool {
        self.mode & [mode::PORT_A_INPUT, mode::PORT_B_INPUT][port] != 0
    }

    /// Returns the handshake of the group of port A (0) or B (1), or nothing in mode 0.
    fn group(&self, port: usize) -> Option<Group> {
        let is_input = self.is_input(port);
        if port == 0 {
            let group_mode = self.mode & mode::GROUP_A;
            let is_bidirectional = group_mode > mode::GROUP_A_MODE_1;
            (group_mode != 0).then_some(Group {
                port,
                input: (is_bidirectional || is_input).then_some(Handshake { strobe: 4, flag: 5 }),
                output: (is_bidirectional || !is_input).then_some(Handshake { strobe: 6, flag: 7 }),
                intr: 3,
            })
        } else {
            let handshake = Handshake { strobe: 2, flag: 1 };
            (self.mode & mode::GROUP_B_MODE_1 != 0).then_some(Group {
                port,
                input: is_input.then_some(handshake),
                output: (!is_input).then_some(handshake),
                intr: 0,
            })
        }
    }

    fn groups(&self) -> impl Iterator<Item = Group> {
        [self.group(0), self.group(1)].into_iter().flatten()
    }

    fn is_high(&self, bit: u8) -> bool {
        self.pins[2] & 1 << bit != 0
    }

    fn is_inte(&self, handshake: Option<Handshake>) -> bool {
        handshake.is_some_and(|handshake| self.latches[2] & 1 << handshake.strobe != 0)
    }

    /// Returns the INTR output of a group.
    fn intr(&self, group: &Group) -> bool {
        let port = Some(group.port as u8);
        let is_input_full = group.input.is_some_and(|handshake| {
            self.ibf[group.port] && self.is_high(handshake.strobe) && self.reading != port
        });
        let is_output_empty = group.output.is_some_and(|handshake| {
            !self.obf[group.port] && self.is_high(handshake.strobe) && self.writing != port
        });
        is_input_full && self.is_inte(group.input) || is_output_empty && self.is_inte(group.output)
    }

    /// Returns the bits of port C that the handshakes drive, and their levels. OBF is active low.
    fn handshake_outputs(&self) -> (u8, u8) {
        self.groups().fold((0, 0), |(bits, levels), group| {
            let mut levels = levels;
            if let Some(handshake) = group.input {
                levels |= u8::from(self.ibf[group.port]) << handshake.flag;
            }
            if let Some(handshake) = group.output {
                levels |= u8::from(!self.obf[group.port]) << handshake.flag;
            }
            (bits | group.outputs(), levels | u8::from(self.intr(&group)) << group.intr)
        })
    }

    /// Returns the bits of port C that are outputs of mode 0, or left over by the handshakes as outputs.
    fn port_c_outputs(&self) -> u8 {
        let upper = if self.mode & mode::UPPER_C_INPUT != 0 { 0 } else { 0xF0 };
        let lower = if self.mode & mode::LOWER_C_INPUT != 0 { 0 } else { 0x0F };
        let handshakes =
            self.groups().fold(0, |bits, group| bits | group.outputs() | group.inputs());
        (upper | lower) & !handshakes
    }

    fn read_port(&self, port: Port) -> u8 {
        let index = port as usize;
        match self.group(index) {
            Some(group) if group.input.is_some() => self.input_latches[index],
            Some(_) => self.latches[index],
            None if self.is_input(index) => self.pins[index],
            None => self.latches[index],
        }
    }

    /// Returns the value of port C. The bits of the handshakes give their state, with those of the strobe inputs giving
    /// the INTE flip-flops instead (Intel, p. 1-65).
    fn read_port_c(&self) -> u8 {
        let (handshake, levels) = self.handshake_outputs();
        let inte = self.groups().fold(0, |bits, group| bits | group.inputs());
        let outputs = self.port_c_outputs();
        let inputs = !(handshake | inte | outputs);
        levels | self.latches[2] & (inte | outputs) | self.pins[2] & inputs
    }

    /// Updates the handshakes and the outputs after a change of the state or of the inputs of the chip. While STB is
    /// low, IBF is set and the input latch follows the pins of its port. While ACK is low, OBF is reset.
    fn update(&mut self) {
        for group in self.groups() {
            if group.input.is_some_and(|handshake| !self.is_high(handshake.strobe)) {
                self.ibf[group.port] = true;
                self.input_latches[group.port] = self.pins[group.port];
            }
            if group.output.is_some_and(|handshake| !self.is_high(handshake.strobe)) {
                self.obf[group.port] = false;
            }
        }
        self.outputs = [Port::A, Port::B, Port::C].map(|port| self.drive(port));
    }
}
