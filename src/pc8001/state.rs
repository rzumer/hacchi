//! Saved states of the whole machine.

use super::board::Board;
use super::circuits::Pc8001Circuits;
use super::{Model, Pc8001};
use crate::cpu::Z80;
use flate2::{read::ZlibDecoder, write::ZlibEncoder, Compression};
use std::fmt;
use std::io::{Read, Write};

/// What saved states begin with: a name, and a number that changes with their format.
const STATE_HEADER: [u8; 8] = *b"hacchi\0\x01";

/// The reason for which a saved state cannot be restored.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum StateError {
    /// It is not a state of this version of the emulator, or it is incomplete.
    Format,
    /// It was saved with other ROMs than those of the machine.
    Roms,
    /// It was saved by a machine with another configuration, or only one of the two machines has a disk unit.
    Configuration,
}

impl fmt::Display for StateError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(match self {
            StateError::Format => "it is not a state of this version of the emulator",
            StateError::Roms => "it was saved with other ROM images",
            StateError::Configuration => "it was saved by a machine with another configuration",
        })
    }
}

impl std::error::Error for StateError {}

impl Pc8001 {
    /// Returns the state of the machine, which [`Self::load_state`] restores. It holds the RAM and everything that
    /// the components keep track of, along with the disks and the tape, but not the contents of the ROMs.
    pub fn save_state(&mut self) -> Vec<u8> {
        // The disk unit could not catch up once it is restored, as it does not have its firmware yet.
        self.board.circuits.disk_unit();
        let state = (self.board.circuits.rom_checksum(), self.model, &self.cpu, &self.board);
        let state = postcard::to_stdvec(&state).expect("the state of the machine can be written");
        // This makes a disk in a drive 2.5 to 40 times smaller.
        let mut encoder = ZlibEncoder::new(STATE_HEADER.to_vec(), Compression::fast());
        let result = encoder.write_all(&state).and_then(|()| encoder.finish());
        result.expect("memory can be written to")
    }

    /// Restores a state that was saved by a machine with the same ROMs and the same configuration, which then goes on
    /// from where that one was.
    /// The machine is left as it is if the state cannot be used.
    ///
    /// The format of states follows the inner workings of the emulator, so one that was saved by another version of
    /// it may be refused.
    pub fn load_state(&mut self, state: &[u8]) -> Result<(), StateError> {
        type State = (u64, Model, Z80, Board<Pc8001Circuits>);

        let compressed = state.strip_prefix(&STATE_HEADER).ok_or(StateError::Format)?;
        let mut contents = Vec::new();
        ZlibDecoder::new(compressed).read_to_end(&mut contents).map_err(|_| StateError::Format)?;
        let ((rom_checksum, model, cpu, mut board), rest): (State, &[u8]) =
            postcard::take_from_bytes(&contents).map_err(|_| StateError::Format)?;
        if !rest.is_empty() {
            return Err(StateError::Format);
        }
        // Machines with other hardware also have other ROMs, which would be a misleading reason.
        let own = &mut self.board.circuits;
        if model != self.model || board.circuits.disk_unit().is_some() != own.disk_unit().is_some()
        {
            return Err(StateError::Configuration);
        }
        if rom_checksum != own.rom_checksum() {
            return Err(StateError::Roms);
        }

        board.circuits.take_roms(own);
        board.video.characters = self.board.video.characters;
        self.cpu = cpu;
        self.board = board;
        Ok(())
    }
}

impl Pc8001Circuits {
    /// Returns a number that identifies the contents of the ROM sockets, so that a saved state is only restored with
    /// the ROMs that it was made with. It is an FNV-1a hash of the contents of each socket in turn. The character
    /// generator is left out, since only the picture depends on it.
    fn rom_checksum(&mut self) -> u64 {
        let mut checksum = 0xCBF2_9CE4_8422_2325u64;
        let mut add =
            |byte: u8| checksum = (checksum ^ u64::from(byte)).wrapping_mul(0x0100_0000_01B3);
        for rom in &self.memory.roms {
            match rom {
                Some(rom) => rom.iter().for_each(|byte| add(*byte)),
                None => add(0),
            }
        }
        // The PROMs of the expansion unit and the firmware of the disk unit are ROMs as well.
        if let Some(expansion) = &self.expansion {
            expansion.proms().iter().for_each(|byte| add(*byte));
        }
        if let Some(mk2) = &self.mk2 {
            mk2.expansion_rom.iter().chain(&mk2.kanji_rom.contents).for_each(|byte| add(*byte));
            mk2.sr.iter().flat_map(|sr| &sr.rom).for_each(|byte| add(*byte));
        }
        if let Some(unit) = self.disk_unit() {
            unit.rom().iter().for_each(|byte| add(*byte));
        }
        checksum
    }

    /// Takes the ROMs of the same circuits in another state.
    fn take_roms(&mut self, other: &mut Self) {
        self.memory.roms = std::mem::take(&mut other.memory.roms);
        if let (Some(expansion), Some(other)) = (&mut self.expansion, &other.expansion) {
            expansion.set_proms(other.proms());
        }
        if let (Some(mk2), Some(other)) = (&mut self.mk2, &mut other.mk2) {
            mk2.expansion_rom = std::mem::take(&mut other.expansion_rom);
            mk2.kanji_rom.contents = std::mem::take(&mut other.kanji_rom.contents);
            if let (Some(sr), Some(other)) = (&mut mk2.sr, &mut other.sr) {
                sr.rom = std::mem::take(&mut other.rom);
            }
        }
        if let (Some(unit), Some(other)) = (self.disk_unit(), other.disk_unit()) {
            unit.set_rom(other.rom());
        }
    }
}
