//! The message of a Node file system error, as the Node run prints it for a cache entry or a summary it could not
//! write: `<CODE>: <libuv message>, <syscall> '<path>'` (`rename '<from>' -> '<to>'` for a rename).
//!
//! An error number this table does not name keeps the system's own text (`<message>, <syscall> '<path>'`), which is
//! not Node's.

use std::io;
use std::path::Path;

/// libuv's name and message (`uv_err_name`, `uv_strerror`) of an error number.
#[cfg(unix)]
fn libuv_text(errno: i32) -> Option<(&'static str, &'static str)> {
    let text = match errno {
        libc::EACCES => ("EACCES", "permission denied"),
        libc::EBUSY => ("EBUSY", "resource busy or locked"),
        libc::EEXIST => ("EEXIST", "file already exists"),
        libc::EFBIG => ("EFBIG", "file too large"),
        libc::EINVAL => ("EINVAL", "invalid argument"),
        libc::EIO => ("EIO", "i/o error"),
        libc::EISDIR => ("EISDIR", "illegal operation on a directory"),
        libc::ELOOP => ("ELOOP", "too many symbolic links encountered"),
        libc::EMFILE => ("EMFILE", "too many open files"),
        libc::ENAMETOOLONG => ("ENAMETOOLONG", "name too long"),
        libc::ENFILE => ("ENFILE", "file table overflow"),
        libc::ENOENT => ("ENOENT", "no such file or directory"),
        libc::ENOSPC => ("ENOSPC", "no space left on device"),
        libc::ENOTDIR => ("ENOTDIR", "not a directory"),
        libc::ENOTEMPTY => ("ENOTEMPTY", "directory not empty"),
        libc::EPERM => ("EPERM", "operation not permitted"),
        libc::EROFS => ("EROFS", "read-only file system"),
        libc::EXDEV => ("EXDEV", "cross-device link not permitted"),
        _ => return None,
    };

    Some(text)
}

/// The system's own text is kept on Windows, where libuv maps the error numbers differently.
#[cfg(not(unix))]
fn libuv_text(_errno: i32) -> Option<(&'static str, &'static str)> {
    None
}

/// What `fs.writeFile` reports for an error of `std::fs::write`, which does not say whether opening or writing
/// failed: the errors only a write can give have no path (`write`), every other one comes from the open.
fn write_call(errno: Option<i32>, path: &Path) -> String {
    #[cfg(unix)]
    let write_only = matches!(errno, Some(libc::ENOSPC | libc::EIO | libc::EFBIG));
    #[cfg(not(unix))]
    let write_only = {
        let _ = errno;

        false
    };

    if write_only {
        "write".to_owned()
    } else {
        format!("open '{}'", path.display())
    }
}

/// The message of `error`, raised by `operation` (`mkdir`, `write`, `rename`) on `path`; a rename moved `from` there.
pub fn message(error: &io::Error, operation: &str, path: &Path, from: Option<&Path>) -> String {
    let errno = error.raw_os_error();
    let call = match (operation, from) {
        ("write", _) => write_call(errno, path),
        ("rename", Some(from)) => format!("rename '{}' -> '{}'", from.display(), path.display()),
        _ => format!("{operation} '{}'", path.display()),
    };

    match errno.and_then(libuv_text) {
        Some((code, text)) => format!("{code}: {text}, {call}"),
        None => format!("{error}, {call}"),
    }
}

/// The properties Node sets on such an error besides its message. `errno` is negative, as Node's is.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Fields {
    pub code: Option<&'static str>,
    pub errno: Option<i32>,
    pub syscall: String,
    pub path: Option<String>,
    pub dest: Option<String>,
}

/// The [`Fields`] of the error [`message`] describes. `code` and `errno` are set only for an error number
/// libuv's table names here; a rename's `path` is where it moved from and `dest` where to, as `fs.rename` reports.
pub fn fields(error: &io::Error, operation: &str, path: &Path, from: Option<&Path>) -> Fields {
    let errno = error.raw_os_error();
    let named = errno.and_then(|errno| libuv_text(errno).map(|(code, _)| (code, -errno)));
    let display = |path: &Path| path.display().to_string();
    let (syscall, path, dest) = match (operation, from) {
        ("write", _) => match write_call(errno, path).as_str() {
            "write" => ("write".to_owned(), None, None),
            _ => ("open".to_owned(), Some(display(path)), None),
        },
        ("rename", Some(from)) => ("rename".to_owned(), Some(display(from)), Some(display(path))),
        _ => (operation.to_owned(), Some(display(path)), None),
    };

    Fields { code: named.map(|(code, _)| code), errno: named.map(|(_, errno)| errno), syscall, path, dest }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn os(errno: i32) -> io::Error {
        io::Error::from_raw_os_error(errno)
    }

    /// What the Node CLI printed for a cache directory and a `.vis` it could not write to.
    #[test]
    fn errors_read_like_node_errors() {
        let path = Path::new("/w/node_modules/.cache/vis/.tmp-x");

        assert_eq!(
            message(&os(libc::EACCES), "mkdir", path, None),
            "EACCES: permission denied, mkdir '/w/node_modules/.cache/vis/.tmp-x'"
        );
        assert_eq!(
            message(&os(libc::EACCES), "write", Path::new("/w/.vis/last-summary.json"), None),
            "EACCES: permission denied, open '/w/.vis/last-summary.json'"
        );
        assert_eq!(
            message(&os(libc::EROFS), "write", path, None),
            "EROFS: read-only file system, open '/w/node_modules/.cache/vis/.tmp-x'"
        );
        assert_eq!(message(&os(libc::ENOSPC), "write", path, None), "ENOSPC: no space left on device, write");
        assert_eq!(
            message(&os(libc::ENOTEMPTY), "rename", Path::new("/c/h"), Some(Path::new("/c/.tmp-h"))),
            "ENOTEMPTY: directory not empty, rename '/c/.tmp-h' -> '/c/h'"
        );
        assert!(message(&io::Error::other("custom"), "mkdir", path, None).starts_with("custom, mkdir '"));
    }

    #[test]
    fn fields_are_the_properties_of_node_errors() {
        let path = Path::new("/c/h");

        assert_eq!(
            fields(&os(libc::ENOTEMPTY), "rename", path, Some(Path::new("/c/.tmp-h"))),
            Fields {
                code: Some("ENOTEMPTY"),
                errno: Some(-libc::ENOTEMPTY),
                syscall: "rename".into(),
                path: Some("/c/.tmp-h".into()),
                dest: Some("/c/h".into()),
            }
        );
        assert_eq!(
            fields(&os(libc::ENOSPC), "write", path, None),
            Fields {
                code: Some("ENOSPC"),
                errno: Some(-libc::ENOSPC),
                syscall: "write".into(),
                path: None,
                dest: None
            }
        );
        assert_eq!(
            fields(&os(libc::EACCES), "write", path, None),
            Fields {
                code: Some("EACCES"),
                errno: Some(-libc::EACCES),
                syscall: "open".into(),
                path: Some("/c/h".into()),
                dest: None
            }
        );
        assert_eq!(fields(&io::Error::other("custom"), "mkdir", path, None).code, None);
    }
}
