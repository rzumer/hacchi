//! Functions that read and write files, with error messages for the user.

use std::fmt::Display;
use std::path::Path;

/// Returns whether the name of a file has the given extension, in lower or upper case.
pub fn has_extension(path: &Path, extension: &str) -> bool {
    path.extension().is_some_and(|other| other.eq_ignore_ascii_case(extension))
}

/// Returns a message for the user that tells why a file cannot be used.
pub fn unusable(path: &Path, error: impl Display) -> String {
    format!("{} cannot be used: {error}.", path.display())
}

/// Reads a file, whose contents the given function interprets. Returns a message for the user if either fails.
pub fn read<T>(
    path: &Path,
    interpret: impl FnOnce(&[u8]) -> Result<T, String>,
) -> Result<T, String> {
    std::fs::read(path)
        .map_err(|error| error.to_string())
        .and_then(|contents| interpret(&contents))
        .map_err(|error| unusable(path, error))
}

/// Writes a file. The previous one stays whole if the program stops in the meantime. Returns a message for the user if
/// it fails.
pub fn write(path: &Path, contents: &[u8]) -> Result<(), String> {
    // A link stays one, and its target is written.
    let target = path.canonicalize().unwrap_or(path.into());
    let mut temporary = target.clone().into_os_string();
    temporary.push(".tmp");
    std::fs::write(&temporary, contents)
        .and_then(|()| std::fs::rename(&temporary, &target))
        .map_err(|error| {
            let _ = std::fs::remove_file(&temporary);
            format!("{} cannot be written: {error}.", path.display())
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

    /// Errors name the file, whether they come from the host or from the contents.
    #[test]
    fn errors() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("file");
        let name = path.display();
        let length = |contents: &[u8]| Ok(contents.len());
        assert!(read(&path, length).unwrap_err().starts_with(&format!("{name} cannot be used: ")));

        assert_eq!(Ok(()), write(&path, &[1, 2, 3]));
        assert_eq!(Ok(3), read(&path, length));
        let refused = read(&path, |_| Err::<(), _>("it is empty".to_string()));
        assert_eq!(Err(format!("{name} cannot be used: it is empty.")), refused);

        // A file cannot take the place of a directory, and nothing is left of the attempt.
        let taken = directory.path().join("directory");
        std::fs::create_dir(&taken).unwrap();
        let error = write(&taken, &[]).unwrap_err();
        assert!(error.starts_with(&format!("{} cannot be written: ", taken.display())), "{error}");
        assert_eq!(2, directory.path().read_dir().unwrap().count());
    }
}
