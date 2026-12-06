//! Safe access to the administrator's extra root certificate file.
//!
//! Only a regular file on a local disk is ever opened. The path is vetted from
//! its text before any file system call, so a network share or a device name
//! cannot trigger traffic or a blocking open. The remaining checks use file
//! metadata and are repeated on the opened handle.
//!
//! Assumption: the administrator owns the file and its directory, and ordinary
//! users cannot write to either. That is what makes the check-then-open window
//! harmless; the metadata checks only stop a mistaken or hostile path setting.

use std::{
    fs::{self, File, Metadata},
    io::Read,
    path::Path,
};

#[cfg(windows)]
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};

#[cfg(unix)]
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};

#[cfg(windows)]
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
// Open a reparse point itself instead of following it; the metadata check then rejects it.
#[cfg(windows)]
const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;

const RESERVED_DEVICE_NAMES: [&str; 4] = ["CON", "PRN", "AUX", "NUL"];

/// Whether the configured text is acceptable on this platform. Nothing is touched on disk.
pub(crate) fn is_acceptable_path(path: &Path) -> bool {
    #[cfg(windows)]
    {
        path.to_str().is_some_and(is_plain_windows_disk_path)
    }
    #[cfg(not(windows))]
    {
        path.is_absolute()
    }
}

/// Accept only `X:\dir\file` style paths. UNC (`\\server\share`), device (`\\.\`,
/// `\\?\`) and drive-relative forms, dot segments, empty segments, alternate
/// data streams, reserved device names and trailing dots or spaces are refused.
#[cfg(any(windows, test))]
fn is_plain_windows_disk_path(path: &str) -> bool {
    let bytes = path.as_bytes();
    let drive = bytes.len() > 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/');
    drive && path[3..].split(['\\', '/']).all(is_plain_windows_segment)
}

#[cfg(any(windows, test))]
fn is_plain_windows_segment(segment: &str) -> bool {
    if segment.is_empty()
        || segment.ends_with(['.', ' '])
        || segment.contains(|c: char| c.is_control() || ":<>\"|?*".contains(c))
    {
        return false;
    }
    let stem = segment.split('.').next().unwrap_or_default();
    let numbered = |prefix: &str| {
        stem.len() == 4
            && stem[..3].eq_ignore_ascii_case(prefix)
            && matches!(stem.as_bytes()[3], b'1'..=b'9')
    };
    !(RESERVED_DEVICE_NAMES
        .iter()
        .any(|name| stem.eq_ignore_ascii_case(name))
        || numbered("COM")
        || numbered("LPT"))
}

/// Read at most `limit` bytes from a regular file. `None` for anything else
/// or for a file larger than `limit`.
pub(crate) fn read_regular_file(path: &Path, limit: u64) -> Option<Vec<u8>> {
    if !is_acceptable_path(path) {
        return None;
    }
    // Not following links: a symbolic link or reparse point is never a regular file.
    let before = fs::symlink_metadata(path).ok()?;
    if !is_plain_file(&before) || before.len() > limit {
        return None;
    }
    #[cfg(windows)]
    if !has_local_canonical_path(path) {
        return None;
    }

    let file = open_without_following(path).ok()?;
    let opened = file.metadata().ok()?;
    if !is_plain_file(&opened) || !same_file(&before, &opened) {
        return None;
    }

    let mut contents = Vec::new();
    file.take(limit + 1).read_to_end(&mut contents).ok()?;
    (contents.len() as u64 <= limit).then_some(contents)
}

fn is_plain_file(metadata: &Metadata) -> bool {
    #[cfg(windows)]
    if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return false;
    }
    metadata.file_type().is_file()
}

fn same_file(before: &Metadata, opened: &Metadata) -> bool {
    #[cfg(unix)]
    {
        before.dev() == opened.dev() && before.ino() == opened.ino()
    }
    #[cfg(not(unix))]
    {
        before.len() == opened.len()
    }
}

fn open_without_following(path: &Path) -> std::io::Result<File> {
    let mut options = fs::OpenOptions::new();
    options.read(true);
    // O_NONBLOCK keeps a swapped-in FIFO from blocking the open, O_NOFOLLOW refuses a link.
    #[cfg(unix)]
    options.custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW | libc::O_NOCTTY);
    #[cfg(windows)]
    options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    options.open(path)
}

/// The path must already be the real location: no link, junction, short name or
/// mapped network drive anywhere along it. The canonical form of a network
/// location is `\\?\UNC\...`, which never matches a plain `X:\` path.
#[cfg(windows)]
fn has_local_canonical_path(path: &Path) -> bool {
    let (Ok(canonical), Some(configured)) = (fs::canonicalize(path), path.to_str()) else {
        return false;
    };
    let Some(canonical) = canonical.to_str().and_then(|c| c.strip_prefix(r"\\?\")) else {
        return false;
    };
    canonical.eq_ignore_ascii_case(&configured.replace('/', "\\"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_windows_disk_paths_are_accepted() {
        for path in [
            r"C:\ProgramData\evren-ajan\ca.pem",
            "c:/ProgramData/evren-ajan/ca.pem",
            r"D:\a",
            r"C:\dir.with.dots\corp ca.crt",
            r"C:\communicate\console.pem",
        ] {
            assert!(is_plain_windows_disk_path(path), "{path}");
        }
    }

    #[test]
    fn network_device_and_unusual_windows_paths_are_refused() {
        for path in [
            r"\\server\share\ca.pem",
            "//server/share/ca.pem",
            r"\\127.0.0.1\c$\ca.pem",
            r"\\.\COM1",
            r"\\.\pipe\evren",
            r"\\?\C:\ca.pem",
            r"\\?\UNC\server\share\ca.pem",
            r"\??\C:\ca.pem",
            r"C:ca.pem",
            r"C:",
            r"C:\",
            r"\ca.pem",
            r"ca.pem",
            r"C:\dir\..\ca.pem",
            r"C:\.\ca.pem",
            r"C:\dir\\ca.pem",
            r"C:\dir\",
            r"C:\dir\ca.pem:stream",
            r"C:\dir\ca.pem.",
            r"C:\dir\ca.pem ",
            r"C:\dir\ca?.pem",
            r"C:\CON",
            r"C:\dir\nul.pem",
            r"C:\dir\Aux",
            r"C:\dir\COM1",
            r"C:\dir\lpt9.txt",
            "C:\\dir\\ca\u{0}.pem",
        ] {
            assert!(!is_plain_windows_disk_path(path), "{path}");
        }
    }

    #[test]
    fn missing_and_non_regular_files_are_not_read() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"));
        assert!(read_regular_file(dir, 1024).is_none());
        assert!(read_regular_file(&dir.join("no-such-file.pem"), 1024).is_none());
        assert!(read_regular_file(&dir.join("Cargo.toml"), 1).is_none());
        assert!(read_regular_file(Path::new("relative.pem"), 1024).is_none());
    }

    #[cfg(windows)]
    #[test]
    fn windows_network_and_device_paths_are_refused_before_any_file_access() {
        for path in [
            r"\\127.0.0.1\share\ca.pem",
            r"\\.\pipe\evren",
            r"\\?\C:\Windows\win.ini",
            r"C:\CON",
        ] {
            assert!(read_regular_file(Path::new(path), 1024).is_none(), "{path}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn windows_junctions_and_short_names_are_refused() {
        use std::process::Command;

        let real = fs::canonicalize(std::env::temp_dir()).unwrap();
        let real = Path::new(real.to_str().unwrap().trim_start_matches(r"\\?\")).to_owned();
        let base = real.join(format!("evren-ca-junction-{}", std::process::id()));
        let target = base.join("target");
        let link = base.join("link");
        fs::create_dir_all(&target).unwrap();
        fs::write(target.join("ca.pem"), b"data").unwrap();
        assert_eq!(
            read_regular_file(&target.join("ca.pem"), 16).unwrap(),
            b"data"
        );

        let made = Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&link)
            .arg(&target)
            .output()
            .is_ok_and(|out| out.status.success());
        if made {
            assert!(read_regular_file(&link.join("ca.pem"), 16).is_none());
        }
        let _ = Command::new("cmd")
            .args(["/C", "rmdir"])
            .arg(&link)
            .output();
        let _ = fs::remove_dir_all(&base);
    }

    #[cfg(unix)]
    #[test]
    fn unix_links_and_fifos_are_not_opened() {
        use std::{os::unix::fs::symlink, process::Command};

        let base = std::env::temp_dir().join(format!("evren-ca-unix-{}", std::process::id()));
        fs::create_dir_all(&base).unwrap();
        let regular = base.join("ca.pem");
        fs::write(&regular, b"data").unwrap();
        assert_eq!(read_regular_file(&regular, 16).unwrap(), b"data");

        let link = base.join("link.pem");
        symlink(&regular, &link).unwrap();
        assert!(read_regular_file(&link, 16).is_none());

        let fifo = base.join("fifo.pem");
        if Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .is_ok_and(|status| status.success())
        {
            // A writer-less FIFO would block a plain open forever.
            assert!(read_regular_file(&fifo, 16).is_none());
        }
        assert!(read_regular_file(Path::new("/dev/null"), 16).is_none());
        let _ = fs::remove_dir_all(&base);
    }
}
