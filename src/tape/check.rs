//! What a computer receives from a tape, which tells how well a recording was converted.

use super::cmt::memory_blocks;
use super::{Area, InputCircuit, Tape};

/// The data that a computer receives from a tape.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Check {
    /// The number of bytes of the files.
    pub bytes: usize,
    /// The number of places in the files where bytes without a stop bit are lost, or that of wrong checksums in a file
    /// of the monitor if there are more. BASIC programs do not have any checksum, so a wrong bit in them is not found.
    pub errors: usize,
}

impl Check {
    /// Returns the index of the best version of a tape: the first one whose number of bytes, less 20 for each error, is
    /// within 4 of the highest. Noise around the files can add a few bytes.
    pub fn best(checks: impl IntoIterator<Item = Self, IntoIter: Clone>) -> Option<usize> {
        let scores = checks.into_iter().map(|check| check.bytes.saturating_sub(20 * check.errors));
        let best = scores.clone().max()?;
        scores.into_iter().position(|score| score + 4 >= best)
    }
}

impl Tape {
    /// Checks the data that a computer with the given circuit receives from the tape.
    pub fn check(&self, circuit: InputCircuit) -> Check {
        /// The shortest pause between two files, in ticks of a 1. That of N-BASIC after the name of a program lasts
        /// 0.15 s, and the others are longer.
        const MIN_PAUSE: u64 = Tape::TICK_RATE as u64 / 10;
        /// The length of the shortest file, which is the name of a program. Noise can look like a few bytes.
        const MIN_LENGTH: usize = 16;

        // The bytes of each file, and the number of places where some are lost.
        let mut files = vec![(Vec::new(), 0)];
        // How long a 1 was received since the last byte, and whether anything else was.
        let (mut pause, mut is_interrupted) = (0, false);
        for area in self.areas(circuit) {
            match area {
                Area::Mark(ticks) => pause += u64::from(ticks),
                // The PC-8001 does not receive data at 1200 baud.
                Area::FastData(_) if circuit == InputCircuit::PC8001 => is_interrupted = true,
                Area::Data(bytes) | Area::FastData(bytes) => {
                    if pause >= MIN_PAUSE {
                        files.push((Vec::new(), 0));
                    }
                    let (file, losses) = files.last_mut().expect("there is always a file");
                    // The 0 of a start bit, or silence, was received without a byte that ends with a stop bit.
                    *losses += usize::from(is_interrupted && !file.is_empty());
                    file.extend(bytes);
                    (pause, is_interrupted) = (0, false);
                }
                _ => is_interrupted = true,
            }
        }
        // Noise has more than one interruption every 4 bytes.
        files.retain(|(file, losses)| file.len() + losses >= MIN_LENGTH && file.len() > 4 * losses);
        let errors = files.iter().map(|(file, losses)| count_wrong_blocks(file).max(*losses));
        Check { bytes: files.iter().map(|(file, _)| file.len()).sum(), errors: errors.sum() }
    }
}

/// Returns the number of blocks with a wrong checksum in a file of the monitor, or 0 for another file. If the blocks
/// cannot be found up to the last one, because a byte is lost or a length is wrong, this is 1.
fn count_wrong_blocks(bytes: &[u8]) -> usize {
    // The bytes of a block after its mark add up to 0 with its checksum.
    let is_wrong =
        |block: &&[u8]| block[1..].iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)) != 0;
    if !matches!(bytes, [0x3A, _, _, _, 0x3A, ..]) {
        return 0;
    }
    match memory_blocks(bytes) {
        // The monitor does not read the checksum of the last block, which is empty (N-BASIC 1.1, 5F76h).
        Some(blocks) => blocks[..blocks.len() - 1].iter().filter(|block| is_wrong(block)).count(),
        // BASIC programs can begin with the same bytes, but not with a valid checksum.
        None => usize::from(!is_wrong(&&bytes[..4])),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use test_case::test_case;

    /// A byte is lost if a 0 or silence splits the data. The pauses between files, and the tones around them, are not
    /// errors.
    #[test_case(InputCircuit::PC8001)]
    #[test_case(InputCircuit::PC8001_MK2)]
    fn lost_bytes(circuit: InputCircuit) {
        let data = |length: usize| Area::Data([0x00, 0x55, 0xFF].repeat(length / 3));
        let ends = [Area::Space(100), Area::Mark(100)];
        let check = |length, gap: &[Area]| {
            let areas = [&ends, &[data(length)][..], gap, &[data(18)], &ends].concat();
            Tape::from_areas(&areas).check(circuit)
        };
        for (gap, errors) in [
            (vec![Area::Mark(100)], 0),
            (vec![Area::Space(88)], 1),
            (vec![Area::Blank(100)], 1),
            (vec![Area::Blank(2000)], 1),
            (vec![Area::Mark(100), Area::Space(88), Area::Mark(100)], 1),
            (vec![Area::Mark(1000), Area::Blank(1000), Area::Space(400), Area::Mark(100)], 0),
        ] {
            assert_eq!(errors, check(18, &gap).errors, "{gap:?}");
        }
        // The file goes on after a loss, even near its beginning.
        assert_eq!(1, check(6, &[Area::Space(88)]).errors);
        // Bytes that are too few for a file.
        let pause = [Area::Mark(1000)];
        assert_eq!(Check { bytes: 18, errors: 0 }, check(6, &pause));

        // Noise that looks like single bytes, and a tape without any signal.
        let noise = vec![vec![Area::Data(vec![0xFF]), Area::Blank(100)]; 30].concat();
        assert_eq!(Check::default(), Tape::from_areas(&noise).check(circuit));
        assert_eq!(Check::default(), Tape::default().check(circuit));
    }

    /// Only the PC-8001mkII receives data at 1200 baud.
    #[test]
    fn fast_data() {
        let tape = Tape::from_areas(&[Area::Mark(100), Area::FastData(vec![0x55; 20])]);
        assert_eq!(Check::default(), tape.check(InputCircuit::PC8001));
        assert_eq!(Check { bytes: 20, errors: 0 }, tape.check(InputCircuit::PC8001_MK2));
    }

    /// The checksums of the blocks of the monitor are checked, except for that of the last one. A file whose blocks
    /// cannot be found has one error.
    #[test]
    fn checksums() {
        // The address C000h, two blocks, and an empty block.
        let memory = [
            0x3A, 0xC0, 0x00, 0x40, 0x3A, 0x02, 0x12, 0x34, 0xB8, 0x3A, 0x01, 0x05, 0xFA, 0x3A,
            0x00, 0x00,
        ];
        // The program begins with 3Ah, as the monitor does.
        let program = b"\x3A\x80\x0A\x00\x3Aprogram";
        let program = [&[0xD3; 10][..], b"name\0\0", program, &[0; 11]].concat();
        for (changes, errors) in [
            (vec![], 0),
            (vec![1], 1),
            (vec![6], 1),
            (vec![7, 12], 2),
            (vec![6, 9], 1),
            (vec![15], 0),
        ] {
            let mut memory = memory;
            for &index in &changes {
                memory[index] ^= 0x01;
            }
            let tape = Tape::from_cmt(&[&program[..], &memory, &program].concat()).unwrap();
            let bytes = 2 * program.len() + memory.len();
            assert_eq!(Check { bytes, errors }, tape.check(InputCircuit::PC8001), "{changes:?}");
        }
    }

    /// The version with the most bytes is the best, unless it has more errors. Silence is not better than a worn tape.
    #[test]
    fn best() {
        let best = |checks: &[(usize, usize)]| {
            Check::best(checks.iter().map(|&(bytes, errors)| Check { bytes, errors }))
        };
        assert_eq!(None, best(&[]));
        assert_eq!(Some(1), best(&[(0, 0), (7369, 1), (2200, 0)]));
        assert_eq!(Some(1), best(&[(7369, 1), (7368, 0), (7370, 0)]));
        assert_eq!(Some(0), best(&[(2900, 200), (0, 0)]));
    }
}
