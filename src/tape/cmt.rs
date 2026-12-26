//! CMT images, which only hold the bytes of the files of a tape, one after the other.

use super::{Area, InputCircuit, Tape};

impl Tape {
    /// Reads a CMT image, which is the sequence of the bytes of the files of a tape, and rebuilds the tape around them.
    ///
    /// The tones in between are those that N-BASIC 1.1 records on a PC-8001, with the same durations. They depend on
    /// the kind of file, which Enri describes (<http://cmpslv3.stars.ne.jp/Pc80/Pcsio.htm>):
    /// - A program saved by `CSAVE` begins with ten D3h and a name of 6 characters. It is preceded by 2.41 s of
    ///   1200 Hz, then 0.40 s of 2400 Hz. The rest follows after 0.15 s, which leaves N-BASIC the time to display the
    ///   name, and ends with a run of at least ten zeros.
    /// - Memory saved by the `W` command of the monitor is a series of blocks that begin with 3Ah, the last of which
    ///   is empty. It is preceded by 3.6 s of 2400 Hz.
    ///
    /// Either one is followed by 1.2 s of 2400 Hz. Bytes that are not part of such a file are recorded like those of
    /// the monitor, up to the next program. This includes the files of `PRINT #-1`, which begin with six 9Ch. N-BASIC
    /// puts the tones of a program before each of them, while they follow each other without any here.
    ///
    /// Returns `None` if the tape would last for more than 90 minutes, which hold less than 300 KB. As nothing
    /// identifies a CMT image, this is most likely another kind of file.
    pub fn from_cmt(image: &[u8]) -> Option<Self> {
        // The durations of the tones, in ticks.
        const PROGRAM_LEADER: [Area; 2] = [Area::Space(11568), Area::Mark(1937)];
        const PROGRAM_PAUSE: Area = Area::Mark(739);
        const PROGRAM_TRAILER: Area = Area::Mark(5966);
        const MEMORY_LEADER: Area = Area::Mark(17400);
        const MEMORY_TRAILER: Area = Area::Mark(5597);
        const PROGRAM_HEADER: [u8; 10] = [0xD3; 10];
        const PROGRAM_NAME_LENGTH: usize = 6;
        const PROGRAM_END: [u8; 10] = [0; 10];

        let mut areas = vec![];
        let mut rest = image;
        while !rest.is_empty() {
            let length = if rest.starts_with(&PROGRAM_HEADER) {
                let (header, body) =
                    rest.split_at(rest.len().min(PROGRAM_HEADER.len() + PROGRAM_NAME_LENGTH));
                // The program ends with the zeros that follow its last line, however many there are.
                let end = body.windows(PROGRAM_END.len()).position(|bytes| bytes == PROGRAM_END);
                let body_length = end.map_or(body.len(), |end| {
                    end + body[end..].iter().take_while(|byte| **byte == 0).count()
                });
                areas.extend(PROGRAM_LEADER);
                areas.push(Area::Data(header.to_vec()));
                areas.push(PROGRAM_PAUSE);
                areas.push(Area::Data(body[..body_length].to_vec()));
                areas.push(PROGRAM_TRAILER);
                header.len() + body_length
            } else {
                // The blocks of the monitor if they are well formed, and whatever precedes the next program otherwise.
                let next_program =
                    || rest.windows(PROGRAM_HEADER.len()).position(|bytes| bytes == PROGRAM_HEADER);
                let length = Self::memory_length(rest).or_else(next_program).unwrap_or(rest.len());
                areas.push(MEMORY_LEADER);
                areas.push(Area::Data(rest[..length].to_vec()));
                areas.push(MEMORY_TRAILER);
                length
            };
            rest = &rest[length..];
        }

        let ticks: u64 = areas.iter().map(Area::ticks).sum();
        let is_valid = ticks / u64::from(Self::TICK_RATE) <= Self::MAX_DURATION.into();
        is_valid.then(|| Self::from_areas(&areas))
    }

    /// Writes the tape as a CMT image, which is made of the bytes that a computer with the given circuit receives,
    /// without the tones and silences in between. Their rate is lost, as those of a CMT image are read at 600 baud.
    /// Fewer than 8 bytes in a row at 1200 baud are not recognized, and data at 300 baud, which the PC-8001 can also
    /// record, gives wrong bytes.
    pub fn to_cmt(&self, circuit: InputCircuit) -> Vec<u8> {
        let data = self.areas(circuit).into_iter().filter_map(|area| match area {
            Area::Data(bytes) | Area::FastData(bytes) => Some(bytes),
            _ => None,
        });
        data.flatten().collect()
    }

    /// Returns the length of a file saved by the `W` command of the monitor, if `bytes` begins with one. Such a file is
    /// made of 3Ah, an address and a checksum, then of blocks made of 3Ah, a length, data and a checksum, up to a
    /// block without data.
    fn memory_length(bytes: &[u8]) -> Option<usize> {
        const BLOCK: u8 = 0x3A;

        let mut length = 4;
        if bytes.first() != Some(&BLOCK) {
            return None;
        }
        loop {
            if *bytes.get(length)? != BLOCK {
                return None;
            }
            let data_length = usize::from(*bytes.get(length + 1)?);
            length += 3 + data_length;
            if data_length == 0 {
                return (length <= bytes.len()).then_some(length);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The files of a CMT image are recorded with the tones that N-BASIC puts around them, and the tape gives the same
    /// image back.
    #[test]
    fn cmt() {
        let program =
            [&[0xD3; 10][..], b"name\0\0", &[0x2B, 0xC0, 0x0A, 0x00, 0x91, 0x00], &[0; 11]]
                .concat();
        // The address C000h, a block of 2 bytes, and an empty block.
        let memory = [0x3A, 0xC0, 0x00, 0x40, 0x3A, 0x02, 0x12, 0x34, 0xB8, 0x3A, 0x00, 0x00];
        let other = b"other bytes";
        let image = [&program[..], &memory, other, &program].concat();

        let tape = Tape::from_cmt(&image).unwrap();
        assert_eq!(image, tape.to_cmt(InputCircuit::PC8001));
        let data: Vec<_> = tape
            .areas(InputCircuit::PC8001)
            .into_iter()
            .filter(|area| matches!(area, Area::Data(_)))
            .collect();
        let expected =
            [&program[..16], &program[16..], &memory, other, &program[..16], &program[16..]];
        assert_eq!(expected.map(|bytes| Area::Data(bytes.to_vec())).to_vec(), data);

        // Only a program begins with the lower tone.
        let spaces = tape
            .areas(InputCircuit::PC8001)
            .into_iter()
            .filter(|area| matches!(area, Area::Space(_)))
            .count();
        assert_eq!(2, spaces);
    }
}
