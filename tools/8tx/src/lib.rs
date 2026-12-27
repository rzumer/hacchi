//! The files of a folder, and the protocol that exchanges them with the PC-8001, which README.md describes.

use std::collections::VecDeque;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::PathBuf;

/// The control characters of XMODEM.
const SOH: u8 = 0x01;
const EOT: u8 = 0x04;
const ACK: u8 = 0x06;
const NAK: u8 = 0x15;
const CAN: u8 = 0x18;

/// The length of the data of a block, and that of the whole block, with its header and its checksum.
const DATA_LENGTH: usize = 128;
const BLOCK_LENGTH: usize = DATA_LENGTH + 4;

/// The length of the records of a file on the disks of the PC-8001.
const RECORD_LENGTH: usize = 256;

/// The length of the largest file that is transferred, which is the capacity of a double-sided disk: 2 sides of 40
/// tracks of 16 sectors.
const MAX_FILE_LENGTH: usize = 2 * 40 * 16 * RECORD_LENGTH;

/// The character that DISK BASIC writes after the last one of a sequential file.
const END_MARK: u8 = 0x1A;

/// The addresses where N-BASIC stores a program, with 32 KB and 16 KB of RAM. The links between its lines depend on
/// them.
const PROGRAM_ADDRESSES: [usize; 2] = [0x8021, 0xC021];

fn checksum(data: &[u8]) -> u8 {
    data.iter().fold(0, |sum, &byte| sum.wrapping_add(byte))
}

/// Returns an XMODEM block with up to 128 bytes of data, which are followed by zeros.
fn block(number: u8, data: &[u8]) -> Vec<u8> {
    let mut block = vec![SOH, number, !number];
    block.extend(data);
    block.resize(BLOCK_LENGTH - 1, 0);
    block.push(checksum(data));
    block
}

/// Returns text of the PC-8001, which has the characters of ASCII and half-width katakana, or `None` if it has others.
fn decode(text: &[u8]) -> Option<String> {
    let decode = |&code: &u8| match code {
        b' '..=b'~' => Some(char::from(code)),
        0xA1..=0xDF => char::from_u32('｡' as u32 + u32::from(code - 0xA1)),
        _ => None,
    };
    text.iter().map(decode).collect()
}

/// Returns the codes of the text on the PC-8001, or `None` if it lacks some of the characters.
fn encode(text: &str) -> Option<Vec<u8>> {
    let encode = |character| match character {
        ' '..='~' => Some(character as u8),
        '｡'..='ﾟ' => Some((character as u32 - '｡' as u32) as u8 + 0xA1),
        _ => None,
    };
    text.chars().map(encode).collect()
}

/// Returns the data of a file without the end mark and the zeros that fill its last record.
fn without_padding(data: &[u8]) -> &[u8] {
    let last_record = data.len().saturating_sub(RECORD_LENGTH);
    match data.iter().rposition(|&byte| byte != 0) {
        Some(end) if end >= last_record && data[end] == END_MARK => &data[..end],
        _ => data,
    }
}

/// Fills the last record of a file as DISK BASIC does, with an end mark and zeros. A file that already fills it is only
/// extended if its end looks like that, so that [`without_padding`] always returns the original data.
fn to_records(mut data: Vec<u8>) -> Vec<u8> {
    if data.len() % RECORD_LENGTH != 0 || without_padding(&data).len() != data.len() {
        data.push(END_MARK);
        data.resize(data.len().next_multiple_of(RECORD_LENGTH), 0);
    }
    data
}

/// Returns whether the data is a program that DISK BASIC saved in its binary format. Each line starts with the address
/// of the next one and ends with a zero, and a null address ends the program.
fn is_basic_program(data: &[u8]) -> bool {
    PROGRAM_ADDRESSES.iter().any(|program_address| {
        let mut start = 0;
        while let Some(&[low, high]) = data.get(start..start + 2) {
            let address = usize::from(u16::from_le_bytes([low, high]));
            if address == 0 {
                return start > 0;
            }
            // The address and the number of the line take 4 bytes.
            let next = address.saturating_sub(*program_address);
            if next <= start + 4 || data.get(next - 1) != Some(&0) {
                return false;
            }
            start = next;
        }
        false
    })
}

/// Returns a name of up to 6 characters and an extension of up to 3 for a file on a disk of the PC-8001.
fn disk_name(name: &str) -> String {
    let (stem, extension) = name.rsplit_once('.').unwrap_or((name, ""));
    let stem: String = stem.chars().filter(|&character| character != '.').take(6).collect();
    let extension: String = extension.chars().take(3).collect();
    if extension.is_empty() {
        stem
    } else {
        format!("{stem}.{extension}")
    }
}

/// Returns whether Windows can store a file with the given name in the folder. The names of its devices are reserved,
/// whatever their extension.
fn is_valid_name(name: &str) -> bool {
    let device = name.split('.').next().unwrap_or_default().trim_end().to_ascii_uppercase();
    let is_numbered_device = (device.starts_with("COM") || device.starts_with("LPT"))
        && device.len() == 4
        && device.ends_with(|character: char| character.is_ascii_digit());
    !name.is_empty()
        && !name.contains(['<', '>', ':', '"', '/', '\\', '|', '?', '*'])
        && !name.ends_with(['.', ' '])
        && !["CON", "PRN", "AUX", "NUL"].contains(&device.as_str())
        && !is_numbered_device
}

/// A server for the files of a folder, for the duration of a connection.
pub struct Server {
    folder: PathBuf,
    /// The names of the files in the last list that was sent. A request can refer to a file by its number in the list.
    listed_names: Vec<String>,
    /// The bytes of the block that is being received.
    input: Vec<u8>,
    /// Whether the last block had no error, and only control characters have followed it.
    is_synchronized: bool,
    /// What remains to be sent: blocks, then EOT. The first one is removed when the PC-8001 acknowledges it.
    output: VecDeque<Vec<u8>>,
    /// The file that is being received.
    upload: Option<Upload>,
}

struct Upload {
    path: PathBuf,
    is_replacement: bool,
    data: Vec<u8>,
}

/// The answer to a request, and the data to send after it, if any.
type Answer = (Vec<u8>, Option<Vec<u8>>);

impl Server {
    pub fn new(folder: PathBuf) -> Self {
        Self {
            folder,
            listed_names: Vec::new(),
            input: Vec::new(),
            is_synchronized: false,
            output: VecDeque::new(),
            upload: None,
        }
    }

    /// Takes a byte from the PC-8001, and returns the bytes to send back.
    pub fn receive(&mut self, byte: u8) -> Vec<u8> {
        if self.input.is_empty() && byte != SOH {
            return self.receive_control_character(byte);
        }
        self.input.push(byte);
        if self.input.len() < BLOCK_LENGTH {
            return Vec::new();
        }
        let block = std::mem::take(&mut self.input);
        let (number, data) = (block[1], &block[3..BLOCK_LENGTH - 1]);
        self.is_synchronized = block[2] == !number && block[BLOCK_LENGTH - 1] == checksum(data);
        if !self.is_synchronized {
            return vec![NAK];
        }
        vec![self.receive_block(number, data)]
    }

    fn receive_control_character(&mut self, character: u8) -> Vec<u8> {
        match character {
            NAK => {}
            ACK => {
                self.output.pop_front();
            }
            // If the last block was wrong, this is a byte of data from the rest of it.
            EOT if self.is_synchronized => return self.end_upload().into_iter().collect(),
            CAN => {
                self.output.clear();
                self.upload = None;
            }
            _ => {
                self.is_synchronized = false;
                return Vec::new();
            }
        }
        self.output.front().cloned().unwrap_or_default()
    }

    /// Takes a block of the file that is being received, or a request, and returns the character that answers it.
    fn receive_block(&mut self, number: u8, data: &[u8]) -> u8 {
        if let Some(Upload { data: received, .. }) = &mut self.upload {
            let last_number = (received.len() / DATA_LENGTH) as u8;
            if number == last_number.wrapping_add(1) && received.len() < MAX_FILE_LENGTH {
                received.extend(data);
                return ACK;
            }
            // The PC-8001 sends a block again if it did not receive the answer to it. Before the first block of data,
            // this is the request.
            if number == last_number {
                return ACK;
            }
            self.upload = None;
            return CAN;
        }
        if number != 0 {
            return CAN;
        }

        let request = data.split(|&byte| byte == 0).next().unwrap_or_default();
        let (answer, data) =
            self.answer(request).unwrap_or_else(|error| (format!("-{error}").into_bytes(), None));
        let end = data.is_some().then(|| vec![EOT]);
        self.output = std::iter::once(&answer[..])
            .chain(data.as_deref().unwrap_or_default().chunks(DATA_LENGTH))
            .zip((0..=u8::MAX).cycle())
            .map(|(data, number)| block(number, data))
            .chain(end)
            .collect();
        ACK
    }

    /// Returns the answer to a request, or an error for the PC-8001 to display.
    fn answer(&mut self, request: &[u8]) -> Result<Answer, &'static str> {
        let (command, name) = request.split_first().ok_or("Empty request")?;
        let name = decode(name).ok_or("The PC cannot use this name")?;
        match command {
            b'L' => self.list(),
            b'G' => self.send(&name),
            b'P' => self.start_upload(&name, false),
            b'R' => self.start_upload(&name, true),
            _ => Err("Unknown request"),
        }
    }

    /// Returns the names and the lengths of the files of the folder, except those whose names have characters that the
    /// PC-8001 lacks.
    fn files(&self) -> Result<Vec<(String, u64)>, &'static str> {
        let entries = fs::read_dir(&self.folder).map_err(|error| {
            println!("Cannot read {}: {error}.", self.folder.display());
            "The PC cannot read the folder"
        })?;
        let mut files = Vec::new();
        for path in entries.flatten().map(|entry| entry.path()) {
            let Some(metadata) = path.metadata().ok().filter(|metadata| metadata.is_file()) else {
                continue;
            };
            match path.file_name().and_then(|name| name.to_str()) {
                Some(name) if encode(name).is_some() => {
                    files.push((name.to_string(), metadata.len()));
                }
                _ => println!("Left out {}: the PC-8001 cannot display its name.", path.display()),
            }
        }
        files.sort();
        Ok(files)
    }

    fn list(&mut self) -> Result<Answer, &'static str> {
        let files = self.files()?;
        let mut text = Vec::new();
        for ((name, length), number) in files.iter().zip(1..) {
            text.extend(encode(&format!("{number:3} {name:<24} {length:>8}")).unwrap());
            text.extend(b"\r\n");
        }
        if files.is_empty() {
            text.extend(b"The folder is empty\r\n");
        }
        self.listed_names = files.into_iter().map(|(name, _)| name).collect();
        Ok((b"+".to_vec(), Some(text)))
    }

    /// Sends the file with the given name, or else with the given number in the last list.
    fn send(&mut self, name: &str) -> Result<Answer, &'static str> {
        let files = self.files()?;
        let index = name.parse::<usize>().ok().and_then(|number| number.checked_sub(1));
        let listed_name = index.and_then(|index| self.listed_names.get(index));
        let (name, length) = files
            .iter()
            .find(|(file, _)| file == name)
            .or_else(|| files.iter().find(|(file, _)| file.eq_ignore_ascii_case(name)))
            .or_else(|| files.iter().find(|(file, _)| Some(file) == listed_name))
            .ok_or("The PC does not have this file")?;
        if *length > MAX_FILE_LENGTH as u64 {
            return Err("The file is larger than a disk");
        }
        let data = fs::read(self.folder.join(name)).map_err(|error| {
            println!("Cannot read {name}: {error}.");
            "The PC cannot read the file"
        })?;
        println!("Sending {name} ({length} bytes).");
        let kind = if is_basic_program(&data) { '*' } else { '+' };
        let records = to_records(data);
        let answer = format!("{kind}{},{}", records.len() / RECORD_LENGTH, disk_name(name));
        Ok((encode(&answer).unwrap(), Some(records)))
    }

    /// Starts to receive a file, or returns `?` if there is one that the PC-8001 did not ask to replace.
    fn start_upload(&mut self, name: &str, is_replacement: bool) -> Result<Answer, &'static str> {
        let path = self.folder.join(name);
        if !is_valid_name(name) || path.is_dir() {
            return Err("The PC cannot use this name");
        }
        if path.exists() && !is_replacement {
            return Ok((b"?".to_vec(), None));
        }
        self.upload = Some(Upload { path, is_replacement, data: Vec::new() });
        Ok((b"+".to_vec(), None))
    }

    /// Writes the file that was received, and returns the character that answers the end of the transfer.
    fn end_upload(&mut self) -> Option<u8> {
        let Upload { path, is_replacement, data } = self.upload.take()?;
        let data = without_padding(&data);
        // The data goes to another file first, so that an error does not damage the one that it replaces.
        let write = || -> io::Result<()> {
            // Use the permissions of an ordinary file, since the PC keeps it after the transfer.
            let mut temporary =
                tempfile::Builder::new().make_in(&self.folder, |name| File::create_new(name))?;
            temporary.write_all(data)?;
            if is_replacement {
                // Check that the old file is writable. Its canonical path keeps the case of the name and follows links.
                File::options().write(true).open(&path)?;
                temporary.persist(path.canonicalize()?)?;
            } else {
                // Another program may have taken the name since the request.
                temporary.persist_noclobber(&path)?;
            }
            Ok(())
        };
        match write() {
            Ok(()) => {
                println!("Received {} ({} bytes).", path.display(), data.len());
                Some(ACK)
            }
            Err(error) => {
                println!("Cannot write {}: {error}.", path.display());
                Some(CAN)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::{tempdir, TempDir};

    /// Returns a server for a folder with the given files.
    fn server(files: &[(&str, &[u8])]) -> (Server, TempDir) {
        let folder = tempdir().unwrap();
        for (name, data) in files {
            fs::write(folder.path().join(name), data).unwrap();
        }
        (Server::new(folder.path().to_path_buf()), folder)
    }

    fn until_nul(data: &[u8]) -> &[u8] {
        data.split(|&byte| byte == 0).next().unwrap()
    }

    fn send(server: &mut Server, bytes: &[u8]) -> Vec<u8> {
        bytes.iter().flat_map(|&byte| server.receive(byte)).collect()
    }

    /// Returns the text in a block.
    fn text(block: &[u8]) -> String {
        String::from_utf8(until_nul(&block[3..]).to_vec()).unwrap()
    }

    /// Sends a request, and returns the answer.
    fn request(server: &mut Server, request: &str) -> String {
        assert_eq!(vec![ACK], send(server, &block(0, request.as_bytes())));
        let answer = send(server, &[NAK]);
        assert_eq!([SOH, 0, 0xFF], answer[..3]);
        text(&answer)
    }

    /// Receives the data that follows the answer to a request.
    fn download(server: &mut Server) -> Vec<u8> {
        let mut data = Vec::new();
        for number in 1..=u8::MAX {
            let block = send(server, &[ACK]);
            if block == [EOT] {
                assert!(send(server, &[ACK]).is_empty());
                return data;
            }
            assert_eq!([SOH, number, !number], block[..3]);
            data.extend(&block[3..BLOCK_LENGTH - 1]);
        }
        panic!("the data is too long")
    }

    /// Sends the blocks of a file and the end of the transfer, and returns the character that answers it.
    fn upload(server: &mut Server, data: &[u8]) -> Vec<u8> {
        for (data, number) in data.chunks(DATA_LENGTH).zip((0..=u8::MAX).cycle().skip(1)) {
            assert_eq!(vec![ACK], send(server, &block(number, data)));
        }
        send(server, &[EOT])
    }

    /// The program `10 PRINT` and `20 END`.
    const PROGRAM: [u8; 14] = [0x27, 0x80, 10, 0, 0x91, 0, 0x2D, 0x80, 20, 0, 0x81, 0, 0, 0];

    #[test]
    fn list() {
        let (mut server, folder) =
            server(&[("b.txt", b"12345"), ("a", b""), ("ｹﾞｰﾑ", b"1"), ("é", b"")]);
        fs::create_dir(folder.path().join("folder")).unwrap();
        assert_eq!(vec![ACK], send(&mut server, &block(0, b"L")));
        assert_eq!("+", text(&send(&mut server, &[NAK])));
        let list = download(&mut server);
        let mut expected = b"  1 a                               0\r\n".to_vec();
        expected.extend(b"  2 b.txt                           5\r\n");
        expected.extend(b"  3 \xB9\xDE\xB0\xD1                            1\r\n");
        assert_eq!(expected, until_nul(&list));
    }

    #[test]
    fn list_of_an_empty_folder() {
        let (mut server, _folder) = server(&[]);
        assert_eq!("+", request(&mut server, "L"));
        assert_eq!(b"The folder is empty\r\n", until_nul(&download(&mut server)));
    }

    /// A file can be requested by its name, whatever its case, or by its number in the last list. A name that is also a
    /// number comes first.
    #[test]
    fn send_file() {
        let (mut server, _folder) =
            server(&[("1", b"one"), ("a long name.text", b"long"), ("Z", &PROGRAM)]);
        assert_eq!("+1,1", request(&mut server, "G1"));
        assert_eq!(b"one\x1A", until_nul(&download(&mut server)));
        assert_eq!("*1,Z", request(&mut server, "Gz"));
        assert_eq!(PROGRAM, download(&mut server)[..PROGRAM.len()]);

        assert_eq!("-The PC does not have this file", request(&mut server, "G2"));
        assert_eq!("+", request(&mut server, "L"));
        assert_eq!("+1,a long.tex", request(&mut server, "G3"));
        assert_eq!("-The PC does not have this file", request(&mut server, "G4"));
    }

    /// Where names can only differ in case, as on Linux, a file with the exact name comes first.
    #[test]
    #[cfg(target_os = "linux")]
    fn send_exact_name() {
        let (mut server, _folder) = server(&[("FILE", b"upper"), ("file", b"lower")]);
        for (name, sent_name) in [("file", "file"), ("FILE", "FILE"), ("File", "FILE")] {
            assert_eq!(format!("+1,{sent_name}"), request(&mut server, &format!("G{name}")));
        }
    }

    /// A file is received as it was sent, whatever its length and its last bytes.
    #[test]
    fn round_trip() {
        let long: Vec<u8> = (0..70_000_u32).map(|value| (value % 251) as u8).collect();
        let files = [
            (vec![], 0),
            (vec![END_MARK], 1),
            (vec![1; 255], 1),
            (vec![1; 256], 1),
            (vec![1; 257], 2),
            ([vec![1; 254], vec![END_MARK, 0]].concat(), 2),
            ([vec![1; 256], vec![END_MARK, 0]].concat(), 2),
            (long, 274),
        ];
        for (data, records) in files {
            let (mut server, folder) = server(&[("file", &data)]);
            assert_eq!(format!("+{records},file"), request(&mut server, "Gfile"));
            let received: Vec<u8> = std::mem::take(&mut server.output)
                .iter()
                .skip(1)
                .filter(|block| block.len() == BLOCK_LENGTH)
                .flat_map(|block| block[3..BLOCK_LENGTH - 1].to_vec())
                .collect();
            assert_eq!(records * RECORD_LENGTH, received.len());
            assert_eq!("+", request(&mut server, "Pcopy"));
            assert_eq!(vec![ACK], upload(&mut server, &received));
            assert_eq!(data, fs::read(folder.path().join("copy")).unwrap());
        }
    }

    #[test]
    fn replace_file() {
        let (mut server, folder) = server(&[("file", b"old")]);
        assert_eq!("?", request(&mut server, "Pfile"));
        // Without another request, the blocks are refused.
        assert_eq!(vec![CAN], send(&mut server, &block(1, b"new")));
        assert_eq!("+", request(&mut server, "Rfile"));
        // The old file remains until the end of the transfer.
        assert_eq!(vec![ACK], send(&mut server, &block(1, b"new\x1A")));
        assert_eq!(b"old"[..], fs::read(folder.path().join("file")).unwrap());
        assert_eq!(vec![ACK], send(&mut server, &[EOT]));
        assert_eq!(b"new"[..], fs::read(folder.path().join("file")).unwrap());
        assert_eq!(1, folder.path().read_dir().unwrap().count());
    }

    /// The name that 8Transfer used for temporary files belongs to the user.
    #[test]
    fn temporary_name() {
        let (mut server, folder) = server(&[]);
        assert_eq!("+", request(&mut server, "P8tx.tmp"));
        assert_eq!(vec![ACK], upload(&mut server, b"first\x1A"));
        assert_eq!(b"first"[..], fs::read(folder.path().join("8tx.tmp")).unwrap());
        assert_eq!("+", request(&mut server, "R8tx.tmp"));
        assert_eq!(vec![ACK], upload(&mut server, b"second\x1A"));
        assert_eq!(b"second"[..], fs::read(folder.path().join("8tx.tmp")).unwrap());
        assert_eq!(1, folder.path().read_dir().unwrap().count());
    }

    #[test]
    fn other_files_are_untouched() {
        let (mut server, folder) = server(&[("8tx.tmp", b"keep")]);
        for command in ["Pfile", "Rfile"] {
            assert_eq!("+", request(&mut server, command));
            assert_eq!(vec![ACK], upload(&mut server, b"new\x1A"));
            assert_eq!(b"new"[..], fs::read(folder.path().join("file")).unwrap());
            assert_eq!(b"keep"[..], fs::read(folder.path().join("8tx.tmp")).unwrap());
            assert_eq!(2, folder.path().read_dir().unwrap().count());
        }
    }

    /// Another program takes the name after the request, but before the end of the transfer.
    #[test]
    fn name_taken() {
        let (mut server, folder) = server(&[]);
        assert_eq!("+", request(&mut server, "Pfile"));
        fs::write(folder.path().join("file"), b"other").unwrap();
        assert_eq!(vec![CAN], upload(&mut server, b"new"));
        assert_eq!(b"other"[..], fs::read(folder.path().join("file")).unwrap());
        assert_eq!(1, folder.path().read_dir().unwrap().count());
    }

    /// The old file stays as it is if the new one cannot be written.
    #[test]
    fn write_error() {
        let (mut server, folder) = server(&[("file", b"old")]);
        assert_eq!("+", request(&mut server, "Rfile"));
        // Make the temporary file impossible to create, leaving the destination writable.
        server.folder.push("file");
        assert_eq!(vec![CAN], upload(&mut server, b"new"));
        assert_eq!(b"old"[..], fs::read(folder.path().join("file")).unwrap());
        assert_eq!(1, folder.path().read_dir().unwrap().count());
    }

    /// Files are only written in the folder, under names that Windows allows.
    #[test]
    fn refused_names() {
        let (mut server, folder) = server(&[]);
        fs::create_dir(folder.path().join("folder")).unwrap();
        for name in [
            "", ".", "..", "../a", "..\\a", "/a", "c:a", "a:b", "a*", "a.", "a ", "nul",
            "Com1.txt", "folder", "\x01",
        ] {
            for command in ["P", "R"] {
                assert_eq!(
                    "-The PC cannot use this name",
                    request(&mut server, &format!("{command}{name}"))
                );
            }
            assert!(request(&mut server, &format!("G{name}")).starts_with('-'));
        }
        assert_eq!("+", request(&mut server, "Pcommon.txt"));
    }

    /// Blocks with errors are refused, and requests and blocks of data whose answer was lost are taken once.
    #[test]
    fn retransmission() {
        let (mut server, folder) = server(&[]);
        for _ in 0..2 {
            assert_eq!("+", request(&mut server, "Pfile"));
        }
        let first = block(1, &[1; DATA_LENGTH]);
        for index in 1..BLOCK_LENGTH {
            let mut wrong = first.clone();
            wrong[index] ^= 0x10;
            assert_eq!(vec![NAK], send(&mut server, &wrong));
        }
        assert_eq!(vec![ACK, ACK], send(&mut server, &[&first[..], &first].concat()));
        assert_eq!(vec![ACK], send(&mut server, &block(2, &[2; DATA_LENGTH])));
        assert_eq!(vec![ACK], send(&mut server, &[EOT]));
        let data = [[1; DATA_LENGTH], [2; DATA_LENGTH]].concat();
        assert_eq!(data, fs::read(folder.path().join("file")).unwrap());

        assert_eq!("+1,file", request(&mut server, "Gfile"));
        let block = send(&mut server, &[ACK]);
        assert_eq!(block, send(&mut server, &[NAK]));
        assert_ne!(block, send(&mut server, &[ACK]));
    }

    /// The data of a block that lacks a byte cannot end the file.
    #[test]
    fn missing_byte() {
        let (mut server, folder) = server(&[("file", b"old")]);
        assert_eq!("+", request(&mut server, "Rfile"));
        assert_eq!(vec![ACK], send(&mut server, &block(1, &[1; DATA_LENGTH])));
        let block = block(2, &[EOT, END_MARK]);
        assert!(send(&mut server, &block[1..]).is_empty());
        // Without its last byte, the block takes the first one of the next block, the rest of which is ignored.
        let blocks = [&block[..BLOCK_LENGTH - 1], &block].concat();
        assert_eq!(vec![NAK], send(&mut server, &blocks));
        assert_eq!(b"old"[..], fs::read(folder.path().join("file")).unwrap());
        assert_eq!(vec![ACK, ACK], send(&mut server, &[&block[..], &[EOT]].concat()));
        assert_eq!(DATA_LENGTH + 1, fs::read(folder.path().join("file")).unwrap().len());
    }

    /// A cancelled transfer leaves no file, and a request can follow it.
    #[test]
    fn cancel() {
        let (mut server, folder) = server(&[("file", b"data")]);
        assert_eq!("+", request(&mut server, "Pcopy"));
        assert_eq!(vec![ACK], send(&mut server, &block(1, b"data")));
        assert!(send(&mut server, &[CAN, EOT]).is_empty());
        assert!(!folder.path().join("copy").exists());
        assert_eq!("+1,file", request(&mut server, "Gfile"));
        assert!(send(&mut server, &[CAN, ACK, NAK]).is_empty());
    }

    #[test]
    fn basic_programs() {
        assert!(is_basic_program(&PROGRAM));
        let mut program_with_16_kb = PROGRAM;
        program_with_16_kb[1] = 0xC0;
        assert!(!is_basic_program(&program_with_16_kb));
        program_with_16_kb[7] = 0xC0;
        assert!(is_basic_program(&program_with_16_kb));
        assert!(is_basic_program(&[&PROGRAM[..], &[0; 242]].concat()));
        assert!(!is_basic_program(&PROGRAM[..12]));
        assert!(!is_basic_program(b"10 PRINT\r\n20 END\r\n"));
        assert!(!is_basic_program(&[0; 256]));
        assert!(!is_basic_program(&[]));
    }
}
