//! Functions that read and write files.

use crate::error::{Error, FileError};
use std::path::Path;

/// Returns whether the name of a file has the given extension, in lower or upper case.
pub fn has_extension(path: &Path, extension: &str) -> bool {
    path.extension().is_some_and(|other| other.eq_ignore_ascii_case(extension))
}

/// Reads a file, whose contents the given function interprets.
pub fn read<T>(
    path: &Path,
    interpret: impl FnOnce(&[u8]) -> Result<T, FileError>,
) -> Result<T, Error> {
    std::fs::read(path)
        .map_err(FileError::Io)
        .and_then(|contents| interpret(&contents))
        .map_err(|error| Error::File(path.into(), error))
}

/// Writes a file. The previous one stays whole if the program stops in the meantime.
pub fn write(path: &Path, contents: &[u8]) -> Result<(), Error> {
    // A link stays one, and its target is written.
    let target = path.canonicalize().unwrap_or(path.into());
    let mut temporary = target.clone().into_os_string();
    temporary.push(".tmp");
    std::fs::write(&temporary, contents)
        .and_then(|()| std::fs::rename(&temporary, &target))
        .map_err(|error| {
            let _ = std::fs::remove_file(&temporary);
            Error::Write(path.into(), error)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extensions() {
        assert!(has_extension(Path::new("tape.t88"), "t88"));
        assert!(has_extension(Path::new("tape.t88.CMT"), "cmt"));
        assert!(!has_extension(Path::new("tape.t88.CMT"), "t88"));
        assert!(!has_extension(Path::new("t88"), "t88"));
    }

    /// Errors have the path of the file, whether they come from the host or from the contents.
    #[test]
    fn errors() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("file");
        let length = |contents: &[u8]| Ok(contents.len());
        let missing = read(&path, length);
        assert!(matches!(missing, Err(Error::File(name, FileError::Io(_))) if name == path));

        write(&path, &[1, 2, 3]).unwrap();
        assert_eq!(3, read(&path, length).unwrap());
        let refused = read(&path, |_| Err::<(), _>(FileError::EmptySound));
        assert!(matches!(refused, Err(Error::File(name, FileError::EmptySound)) if name == path));

        // A file cannot take the place of a directory, and nothing is left of the attempt.
        let taken = directory.path().join("directory");
        std::fs::create_dir(&taken).unwrap();
        assert!(matches!(write(&taken, &[]), Err(Error::Write(name, _)) if name == taken));
        assert_eq!(2, directory.path().read_dir().unwrap().count());
    }
}
