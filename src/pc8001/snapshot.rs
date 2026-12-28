//! Snapshots of the RAM in the N80 format, in which programs are distributed for emulators of the PC-8001.
//!
//! The format comes from N80, an emulator by H. Kanemoto, who describes it at
//! <https://web.archive.org/web/20130607080055/http://home1.catvmics.ne.jp:80/~kanemoto/n80/inside.html>. A program
//! that ran on a real PC-8001 saved the stack pointer at address FF3E, then sent the RAM from 8000 to FF3F to another
//! computer through the printer port. An emulator resumes with the RET instruction at FF3D. According to its source
//! code (N80R103.lzh, 1997, `EXTENDED/CONFIG.C`), N80 also loads files that go on with the rest of the RAM, which can
//! hold code that restores the other registers.
//!
//! The state of the other chips is missing, so N-BASIC must have set them up. According to the author, the display must
//! have the settings that it has after the machine is powered on, but some snapshots were taken with others, which are
//! found in the work area of N-BASIC.

use super::{
    Basic, Configuration, Mk2Configuration, Mk2SrBasic, Mk2SrConfiguration, Model, Pc8001, Ram,
    CPU_FREQUENCY,
};
use dez80::register::RegisterPairType;
use std::fmt;
use std::ops::RangeInclusive;

/// The address of the first byte of a snapshot.
const START: u16 = 0x8000;
/// The address of the RET instruction.
const ENTRY_POINT: u16 = 0xFF3D;
/// The address of the stack pointer.
const STACK_POINTER: u16 = 0xFF3E;
/// The address of the position of the cursor in the work area of N-BASIC.
const CURSOR: u16 = 0xEA63;
/// The address where the monitor of N-BASIC saves the position of the BASIC interpreter.
const INTERPRETER_POSITION: u16 = 0xFF34;

/// The addresses of the settings of the display in the work area of N-BASIC: whether it is in color, the numbers of
/// lines and columns, and the value of port 30.
const DISPLAY: [u16; 4] = [0xEA61, 0xEA62, 0xEA65, 0xEA66];

/// The sizes that a snapshot can have, in bytes: up to the stack pointer, where the format ends, or up to the end of
/// the RAM at most.
const SIZE: RangeInclusive<usize> = 0x7F40..=0x8000;

/// The reason for which a snapshot cannot be loaded.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SnapshotError {
    /// It does not have the size of a snapshot.
    Size,
    /// The machine does not have 32 KB of RAM. A snapshot always covers all of it, even from a machine with 16 KB.
    Ram,
    /// The machine does not start N-BASIC, because of its ROMs or because it is set to another BASIC.
    NBasic,
}

impl fmt::Display for SnapshotError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            SnapshotError::Size => {
                write!(f, "a snapshot has between {} and {} bytes", SIZE.start(), SIZE.end())
            }
            SnapshotError::Ram => f.write_str("it requires 32 KB of RAM"),
            SnapshotError::NBasic => f.write_str("N-BASIC does not start"),
        }
    }
}

impl std::error::Error for SnapshotError {}

impl Pc8001 {
    /// Loads a snapshot of the RAM in the N80 format, whose program runs from then on.
    ///
    /// The machine should have just been powered on. It first runs until N-BASIC has started, which takes 0.4 to 0.6
    /// seconds depending on the settings of the display, and about 4 more with an expansion unit, as N-BASIC waits for
    /// a disk unit. A disk unit should only be connected afterwards, since N-BASIC would start the program on its disk
    /// instead.
    pub fn load_snapshot(&mut self, snapshot: &[u8]) -> Result<(), SnapshotError> {
        /// The time that N-BASIC has to start before the snapshot is refused, in clock cycles.
        const TIMEOUT: u64 = 10 * CPU_FREQUENCY;

        if !SIZE.contains(&snapshot.len()) {
            return Err(SnapshotError::Size);
        }
        match self.model {
            Model::Pc8001(Configuration { ram: Ram::Kb16, .. }) => return Err(SnapshotError::Ram),
            Model::Pc8001(_)
            | Model::Pc8001Mk2(Mk2Configuration { basic: Basic::N, .. })
            | Model::Pc8001Mk2Sr(Mk2SrConfiguration { basic: Mk2SrBasic::N, .. }) => {}
            _ => return Err(SnapshotError::NBasic),
        }

        // N-BASIC selects interrupt mode 2 and enables interrupts (ROM 182C) once it has set up the other chips.
        let start = self.elapsed_cycles();
        while self.cpu.interrupt_mode != 2 || !self.cpu.iff1 {
            if self.elapsed_cycles() - start > TIMEOUT {
                return Err(SnapshotError::NBasic);
            }
            // N-BASIC is about to set up the display according to its work area.
            if self.cpu.registers[RegisterPairType::PC] == 0x0930 {
                for address in DISPLAY {
                    self.board
                        .circuits
                        .memory
                        .write(address, snapshot[usize::from(address - START)]);
                }
            }
            self.step();
        }

        for (address, byte) in (START..=u16::MAX).zip(snapshot) {
            self.board.circuits.memory.write(address, *byte);
        }
        let word = |address: u16| {
            u16::from_le_bytes([address, address.wrapping_add(1)].map(|a| self.peek(a)))
        };
        let stack_pointer = word(STACK_POINTER);
        // If an emulator took the snapshot at the prompt, N-BASIC was waiting for the vertical retrace (ROM 03D9, which
        // returns to 03B2), with the position of the cursor in HL, which X88000 restores as well. The program for a
        // real machine is called from the monitor instead, and returns to the BASIC interpreter, which has its position
        // in HL.
        let is_at_prompt = word(stack_pointer) == 0x03B2;
        let hl = word(if is_at_prompt { CURSOR } else { INTERPRETER_POSITION });
        let registers = &mut self.cpu.registers;
        registers[RegisterPairType::PC] = ENTRY_POINT;
        registers[RegisterPairType::SP] = stack_pointer;
        registers[RegisterPairType::HL] = hl;
        Ok(())
    }
}
