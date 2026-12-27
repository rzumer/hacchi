//! Functions that read and write files, with error messages for the user.

use std::fmt::Display;
use std::fs::{Metadata, Permissions};
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

/// Returns the name of a file without the given extension if it has it, in lower or upper case. The extension can have
/// several parts, such as `scp.gz`.
pub fn strip_extension(path: &Path, extension: &str) -> Option<String> {
    let name = path.file_name()?.to_string_lossy();
    let (name, end) = name.split_at_checked(name.len().checked_sub(extension.len())?)?;
    let name = name.strip_suffix('.').filter(|name| !name.is_empty())?;
    end.eq_ignore_ascii_case(extension).then(|| name.to_string())
}

/// Returns whether the name of a file has the given extension, in lower or upper case.
pub fn has_extension(path: &Path, extension: &str) -> bool {
    strip_extension(path, extension).is_some()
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

/// Writes a file. The previous one stays whole if the program stops in the meantime, and the new one has its
/// permissions. Returns a message for the user if it fails.
pub fn write(path: &Path, contents: &[u8]) -> Result<(), String> {
    // A link stays one, and its target is written.
    let target = path.canonicalize().unwrap_or(path.into());
    let permissions = std::fs::metadata(&target).map(|metadata| metadata.permissions()).ok();
    // Unix lets a new file take the place of a read-only one, since this only changes the directory.
    if permissions.as_ref().is_some_and(Permissions::readonly) {
        return Err(format!("{} cannot be written: it is read-only.", path.display()));
    }
    let mut temporary = target.clone().into_os_string();
    temporary.push(".tmp");
    std::fs::write(&temporary, contents)
        .and_then(|()| {
            if let Some(permissions) = permissions {
                // Some file systems have no permissions that could be changed, but the contents can still be saved.
                let _ = std::fs::set_permissions(&temporary, permissions);
            }
            std::fs::rename(&temporary, &target)
        })
        .map_err(|error| {
            let _ = std::fs::remove_file(&temporary);
            format!("{} cannot be written: {error}.", path.display())
        })
}

/// Returns whether a file is read-only.
pub fn is_read_only(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|metadata| metadata.permissions().readonly())
}

/// Makes a file read-only, or lets its owner write it again. Returns a message for the user if it fails.
pub fn set_read_only(path: &Path, is_read_only: bool) -> Result<(), String> {
    let set = |metadata: Metadata| {
        let mut permissions = metadata.permissions();
        #[cfg(unix)]
        let mode = permissions.mode() | 0o200;
        permissions.set_readonly(is_read_only);
        // This has let all users write the file.
        #[cfg(unix)]
        if !is_read_only {
            permissions.set_mode(mode);
        }
        std::fs::set_permissions(path, permissions)
    };
    std::fs::metadata(path)
        .and_then(set)
        .map_err(|error| format!("{} cannot be changed: {error}.", path.display()))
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
        assert!(!has_extension(Path::new(".t88"), "t88"));
        let name = strip_extension(Path::new("folder/disk.d88.SCP.gz"), "scp.gz");
        assert_eq!(Some("disk.d88".to_string()), name);
        assert_eq!(None, strip_extension(Path::new("日本"), "scp.gz"));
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

    /// A read-only file is not written, and any other one keeps its permissions.
    #[test]
    fn permissions() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("file");
        std::fs::write(&path, [1]).unwrap();
        set_read_only(&path, true).unwrap();
        let error = format!("{} cannot be written: it is read-only.", path.display());
        assert_eq!(Err(error), write(&path, &[2]));
        assert_eq!([1], *std::fs::read(&path).unwrap());

        set_read_only(&path, false).unwrap();
        #[cfg(unix)]
        {
            std::fs::set_permissions(&path, Permissions::from_mode(0o600)).unwrap();
            for is_read_only in [true, false] {
                set_read_only(&path, is_read_only).unwrap();
            }
            assert_eq!(Ok(()), write(&path, &[2]));
            assert_eq!(0o600, std::fs::metadata(&path).unwrap().permissions().mode() & 0o777);
        }
        assert_eq!(Ok(()), write(&path, &[3]));
        assert_eq!([3], *std::fs::read(&path).unwrap());
    }
}
