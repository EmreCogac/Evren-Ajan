//! Local, append-only audit log.
//!
//! Every record is one JSON object on its own line (JSON Lines) holding only
//! the time, the tool name, the target and how the action ended. There is
//! deliberately no field for file contents, tool arguments, tokens or other
//! payloads.
//!
//! Callers must treat an `Err` from [`AuditLog::append`] as a failure of the
//! action itself: an action that cannot be logged must not run.
//!
//! Pass a display-safe target such as a path or a host name. A URL is cut down
//! to `scheme://host[:port]` before it is stored, so credentials, paths, query
//! strings and fragments never reach the log.
//!
//! [`AuditLog::open`] only accepts a regular file on a local disk. It refuses
//! symbolic links, Windows reparse points (junctions, mount points, cloud
//! placeholders) and network or device paths, in the file itself and in every
//! folder above it. The checks run before the file is opened. They cannot stop
//! someone who can already change the folders on the path while the log is
//! being opened, so the log must live in a folder that only the current user
//! (and administrators) can write to, such as the application data folder.

use std::{
    fs::{self, File, Metadata, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Component, Path, PathBuf},
    sync::{Mutex, PoisonError},
    time::{SystemTime, UNIX_EPOCH},
};

use thiserror::Error;

/// Longest tool name accepted, in bytes.
const MAX_TOOL_BYTES: usize = 64;
/// Longest target kept, in bytes. Longer targets are cut at a character boundary.
const MAX_TARGET_BYTES: usize = 1024;
/// Latest second that still formats as a four digit year (9999-12-31T23:59:59Z).
const MAX_UNIX_SECS: u64 = 253_402_300_799;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum AuditError {
    #[error("Denetim kaydı için araç adı geçersiz.")]
    InvalidTool,
    #[error("Sistem saati okunamadı; denetim kaydı yazılamadı.")]
    Clock,
    #[error("Denetim kaydı yalnızca bu bilgisayardaki bir dosyaya yazılabilir.")]
    InvalidLocation,
    #[error("Denetim kaydı dosyasına erişim izni yok.")]
    PermissionDenied,
    #[error("Denetim kaydının klasörü bulunamadı.")]
    NotFound,
    #[error(
        "Denetim kaydı yazılamadı. Diskte yer kalmamış veya dosya başka bir işlem tarafından kullanılıyor olabilir."
    )]
    WriteFailed,
}

impl From<io::Error> for AuditError {
    // Only the error kind is kept so the OS message, which may name a path,
    // never reaches the user or the logs.
    fn from(error: io::Error) -> Self {
        match error.kind() {
            io::ErrorKind::PermissionDenied => Self::PermissionDenied,
            io::ErrorKind::NotFound => Self::NotFound,
            _ => Self::WriteFailed,
        }
    }
}

/// What happened to the action named in a record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// Written before anything happens; an action that cannot be logged must
    /// not run.
    Requested,
    Done,
    Failed,
    /// The user said no.
    Denied,
    /// Nobody answered the question.
    Unanswered,
    /// The program's own rules refused it.
    Refused,
}

impl Outcome {
    fn as_str(self) -> &'static str {
        match self {
            Self::Requested => "requested",
            Self::Done => "done",
            Self::Failed => "failed",
            Self::Denied => "denied",
            Self::Unanswered => "unanswered",
            Self::Refused => "refused",
        }
    }
}

/// One audit record: when, which tool, on what target and how it ended.
/// Nothing else.
#[derive(Clone, PartialEq, Eq)]
pub struct AuditEntry {
    unix_secs: u64,
    tool: String,
    target: String,
    truncated: bool,
    outcome: Option<Outcome>,
}

// Written by hand so the target, which may name a user's file, never shows up
// in `{:?}` output, panics or test failures.
impl std::fmt::Debug for AuditEntry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AuditEntry")
            .field("unix_secs", &self.unix_secs)
            .field("tool", &self.tool)
            .field("truncated", &self.truncated)
            .finish_non_exhaustive()
    }
}

impl AuditEntry {
    /// Stamp a record with the current time.
    pub fn new(tool: &str, target: &str) -> Result<Self, AuditError> {
        Self::at(SystemTime::now(), tool, target)
    }

    /// Build a record for an explicit time.
    ///
    /// A URL in `target` is stored as `scheme://host[:port]` only.
    pub fn at(time: SystemTime, tool: &str, target: &str) -> Result<Self, AuditError> {
        if !is_valid_tool(tool) {
            return Err(AuditError::InvalidTool);
        }
        let unix_secs = time
            .duration_since(UNIX_EPOCH)
            .map_err(|_| AuditError::Clock)?
            .as_secs();
        if unix_secs > MAX_UNIX_SECS {
            return Err(AuditError::Clock);
        }
        let target = redact_url(target);
        let (target, truncated) = truncate_at_boundary(&target, MAX_TARGET_BYTES);
        Ok(Self {
            unix_secs,
            tool: tool.to_owned(),
            target: target.to_owned(),
            truncated,
            outcome: None,
        })
    }

    pub fn with_outcome(mut self, outcome: Outcome) -> Self {
        self.outcome = Some(outcome);
        self
    }

    /// The record as a single JSON line without the trailing newline.
    ///
    /// Control characters, line separators and bidirectional marks in the
    /// target are written as `\uXXXX` escapes, so a target can never end the
    /// line and start a forged record.
    pub fn to_json_line(&self) -> String {
        let mut line = String::with_capacity(self.target.len() + 96);
        line.push_str("{\"v\":1,\"ts\":\"");
        line.push_str(&format_utc(self.unix_secs));
        line.push_str("\",\"tool\":\"");
        line.push_str(&self.tool);
        line.push_str("\",\"target\":\"");
        push_escaped(&mut line, &self.target);
        line.push('"');
        if self.truncated {
            line.push_str(",\"truncated\":true");
        }
        if let Some(outcome) = self.outcome {
            line.push_str(",\"outcome\":\"");
            line.push_str(outcome.as_str());
            line.push('"');
        }
        line.push('}');
        line
    }
}

/// A local file that only ever grows.
///
/// Appends are serialized inside the process with a mutex and across
/// processes with an exclusive file lock, and each record is written with a
/// single write call.
pub struct AuditLog {
    file: Mutex<File>,
}

impl std::fmt::Debug for AuditLog {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AuditLog").finish_non_exhaustive()
    }
}

impl AuditLog {
    /// Open the log file, creating it if needed. The parent folder must exist.
    ///
    /// Fails with [`AuditError::InvalidLocation`] unless the path is a regular
    /// file (or does not exist yet) on a local disk with no symbolic link or
    /// reparse point anywhere on the way. Relative paths are resolved against
    /// the current folder and must not contain `..`.
    pub fn open(path: &Path) -> Result<Self, AuditError> {
        let path = checked_local_path(path)?;
        let file = open_log_file(&path)?;
        Ok(Self {
            file: Mutex::new(file),
        })
    }

    /// A log whose every write fails, over the existing file at `path`.
    #[cfg(feature = "test-util")]
    pub fn unwritable(path: &Path) -> Result<Self, AuditError> {
        Ok(Self {
            file: Mutex::new(File::open(path)?),
        })
    }

    /// Stamps and appends one record with its outcome.
    pub fn record(&self, tool: &str, target: &str, outcome: Outcome) -> Result<(), AuditError> {
        self.append(&AuditEntry::new(tool, target)?.with_outcome(outcome))
    }

    /// Append one record. On `Ok` the record has been written and flushed to disk.
    pub fn append(&self, entry: &AuditEntry) -> Result<(), AuditError> {
        let mut file = self.file.lock().unwrap_or_else(PoisonError::into_inner);
        file.lock()?;
        let result = write_record(&mut file, entry);
        // The lock is released when the handle closes; a failed unlock must not
        // turn a written record into an error the caller might retry.
        let _ = file.unlock();
        result.map_err(AuditError::from)
    }
}

/// The tool name under which accepting the EVREN terms is recorded.
pub const ACCEPT_TERMS_TOOL: &str = "accept_terms";

/// The audit target for accepting one version of the terms.
pub fn terms_target(version: u64) -> String {
    format!("sürüm {version}")
}

/// Make the path absolute and reject everything but a plain local location,
/// using only `symlink_metadata` so no link is followed.
fn checked_local_path(path: &Path) -> Result<PathBuf, AuditError> {
    if path.as_os_str().is_empty()
        || path
            .components()
            .any(|component| matches!(component, Component::ParentDir))
    {
        return Err(AuditError::InvalidLocation);
    }
    let path = std::path::absolute(path)?;
    // A root has no file name. On Windows a `:` in the name would select an
    // alternate data stream instead of the file.
    let Some(name) = path.file_name() else {
        return Err(AuditError::InvalidLocation);
    };
    if is_network_or_device_path(&path) || (cfg!(windows) && name.to_string_lossy().contains(':')) {
        return Err(AuditError::InvalidLocation);
    }
    let parent = path.parent().ok_or(AuditError::InvalidLocation)?;
    let ancestors: Vec<_> = parent.ancestors().collect();
    for folder in ancestors.into_iter().rev() {
        let metadata = fs::symlink_metadata(folder)?;
        if !metadata.is_dir() || is_redirect(&metadata) {
            return Err(AuditError::InvalidLocation);
        }
    }
    // A mapped network drive looks local; its real path is a UNC path.
    #[cfg(windows)]
    if is_network_or_device_path(&fs::canonicalize(parent)?) {
        return Err(AuditError::InvalidLocation);
    }
    Ok(path)
}

fn open_log_file(path: &Path) -> Result<File, AuditError> {
    // Two rounds: a log created by another process between the check and the
    // create is then checked like any existing one.
    for _ in 0..2 {
        match fs::symlink_metadata(path) {
            Ok(before) => {
                if !before.is_file() || is_redirect(&before) {
                    return Err(AuditError::InvalidLocation);
                }
                let file = log_options().open(path)?;
                return verify_opened(file, Some(&before));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                // `create_new` never follows a link that appears at the path.
                match log_options().create_new(true).open(path) {
                    Ok(file) => return verify_opened(file, None),
                    Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                    Err(error) => return Err(error.into()),
                }
            }
            Err(error) => return Err(error.into()),
        }
    }
    Err(AuditError::WriteFailed)
}

fn log_options() -> OpenOptions {
    let mut options = OpenOptions::new();
    options.read(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // Open a reparse point itself instead of following it.
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    options
}

/// Check the handle that was actually opened, which narrows the gap between
/// the earlier check and the open: a link, device or pipe swapped in
/// meanwhile is rejected here (on Unix by comparing with the checked file).
fn verify_opened(file: File, checked: Option<&Metadata>) -> Result<File, AuditError> {
    let opened = file.metadata()?;
    if !opened.is_file()
        || is_redirect(&opened)
        || checked.is_some_and(|checked| !is_same_file(checked, &opened))
    {
        return Err(AuditError::InvalidLocation);
    }
    Ok(file)
}

#[cfg(windows)]
fn is_redirect(metadata: &Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    metadata.file_type().is_symlink()
        || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

#[cfg(not(windows))]
fn is_redirect(metadata: &Metadata) -> bool {
    metadata.file_type().is_symlink()
}

#[cfg(unix)]
fn is_same_file(a: &Metadata, b: &Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    a.dev() == b.dev() && a.ino() == b.ino()
}

#[cfg(not(unix))]
fn is_same_file(_a: &Metadata, _b: &Metadata) -> bool {
    true
}

fn write_record(file: &mut File, entry: &AuditEntry) -> io::Result<()> {
    let mut buffer = Vec::with_capacity(entry.target.len() + 112);
    // A crash can leave a half-written last line; start on a fresh line so the
    // damage stays confined to that one line.
    if file.metadata()?.len() > 0 {
        let mut last = [0u8; 1];
        file.seek(SeekFrom::End(-1))?;
        file.read_exact(&mut last)?;
        if last[0] != b'\n' {
            buffer.push(b'\n');
        }
    }
    buffer.extend_from_slice(entry.to_json_line().as_bytes());
    buffer.push(b'\n');
    file.write_all(&buffer)?;
    file.sync_data()
}

/// Cut a URL down to `scheme://host[:port]`: the user name, password, path,
/// query and fragment are dropped, as is any text around the URL. A target
/// without `://` is returned unchanged.
fn redact_url(target: &str) -> String {
    let Some(at) = target.find("://") else {
        return target.to_owned();
    };
    let scheme_start = target[..at]
        .rfind(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.')))
        .map_or(0, |i| i + 1);
    let Ok(url) = reqwest::Url::parse(&target[scheme_start..]) else {
        return "[hedef gizlendi]".to_owned();
    };
    if let Some(host) = url.host_str() {
        let mut origin = format!("{}://{host}", url.scheme());
        if let Some(port) = url.port() {
            origin.push_str(&format!(":{port}"));
        }
        origin
    } else if url.scheme() == "file" {
        "file://".to_owned()
    } else {
        "[hedef gizlendi]".to_owned()
    }
}

fn is_valid_tool(tool: &str) -> bool {
    !tool.is_empty()
        && tool.len() <= MAX_TOOL_BYTES
        && tool
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

fn truncate_at_boundary(text: &str, max_bytes: usize) -> (&str, bool) {
    if text.len() <= max_bytes {
        return (text, false);
    }
    let mut end = max_bytes;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    (&text[..end], true)
}

/// Characters that could break a line, spoof its display or hide text.
fn needs_escape(c: char) -> bool {
    c == '"'
        || c == '\\'
        || c.is_control()
        || matches!(
            c,
            '\u{200B}'..='\u{200F}'
                | '\u{2028}'..='\u{202E}'
                | '\u{2060}'..='\u{2069}'
                | '\u{FEFF}'
        )
}

fn push_escaped(out: &mut String, text: &str) {
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if needs_escape(c) => {
                // Every escaped character is in the Basic Multilingual Plane.
                out.push_str(&format!("\\u{:04x}", u32::from(c)));
            }
            c => out.push(c),
        }
    }
}

#[cfg(windows)]
fn is_network_or_device_path(path: &Path) -> bool {
    use std::path::{Component, Prefix};

    matches!(
        path.components().next(),
        Some(Component::Prefix(prefix))
            if matches!(
                prefix.kind(),
                Prefix::UNC(..) | Prefix::VerbatimUNC(..) | Prefix::DeviceNS(_) | Prefix::Verbatim(_)
            )
    )
}

#[cfg(not(windows))]
fn is_network_or_device_path(_path: &Path) -> bool {
    false
}

/// Format seconds since the Unix epoch as `YYYY-MM-DDTHH:MM:SSZ` (UTC).
fn format_utc(unix_secs: u64) -> String {
    let days = (unix_secs / 86_400) as i64;
    let rest = unix_secs % 86_400;
    // Civil-from-days conversion for the proleptic Gregorian calendar.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rest / 3_600,
        rest % 3_600 / 60,
        rest % 60
    )
}

#[cfg(test)]
mod tests {
    use std::{
        collections::HashSet,
        fs,
        path::PathBuf,
        process::Command,
        sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        },
        thread,
        time::Duration,
    };

    use super::*;

    static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos());
            let dir = std::env::temp_dir().join(format!(
                "evren-audit-test-{}-{}-{nanos}",
                std::process::id(),
                NEXT_DIR.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn log_path(&self) -> PathBuf {
            self.0.join("audit.jsonl")
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn at(secs: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(secs)
    }

    /// A line is well formed when it has exactly the expected shape and no raw
    /// control or separator characters.
    fn assert_well_formed(line: &str) {
        assert!(line.starts_with("{\"v\":1,\"ts\":\""), "{line}");
        assert!(
            line.ends_with("\"}") || line.ends_with("\",\"truncated\":true}"),
            "{line}"
        );
        assert!(!line.chars().any(needs_escape_raw), "{line}");
    }

    fn needs_escape_raw(c: char) -> bool {
        c.is_control() || matches!(c, '\u{2028}' | '\u{2029}')
    }

    #[test]
    fn formats_known_utc_instants() {
        assert_eq!(format_utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(format_utc(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(format_utc(1_700_000_000), "2023-11-14T22:13:20Z");
        assert_eq!(format_utc(4_102_444_799), "2099-12-31T23:59:59Z");
        assert_eq!(format_utc(MAX_UNIX_SECS), "9999-12-31T23:59:59Z");
    }

    #[test]
    fn record_holds_only_time_tool_and_target() {
        let entry = AuditEntry::at(at(1_700_000_000), "read_file", "belgeler/ornek.txt").unwrap();
        assert_eq!(
            entry.to_json_line(),
            r#"{"v":1,"ts":"2023-11-14T22:13:20Z","tool":"read_file","target":"belgeler/ornek.txt"}"#
        );
    }

    #[test]
    fn keeps_turkish_characters_and_escapes_quotes() {
        let entry = AuditEntry::at(at(0), "read_file", "Öğretmen\\şiir \"ığ\"çü.txt").unwrap();
        assert_eq!(
            entry.to_json_line(),
            r#"{"v":1,"ts":"1970-01-01T00:00:00Z","tool":"read_file","target":"Öğretmen\\şiir \"ığ\"çü.txt"}"#
        );
    }

    #[test]
    fn control_characters_are_escaped_not_written() {
        let target = "a\r\nb\nc\rd\0e\x1b[31mf\x7fg\u{85}h\u{2028}i\u{2029}j\u{202e}k\u{feff}l\tm";
        let line = AuditEntry::at(at(0), "write_file", target)
            .unwrap()
            .to_json_line();
        assert_well_formed(&line);
        assert!(!line.contains('\n') && !line.contains('\r'));
        for escape in [
            "\\u000d\\u000a",
            "\\u0000",
            "\\u001b",
            "\\u007f",
            "\\u0085",
            "\\u2028",
            "\\u2029",
            "\\u202e",
            "\\ufeff",
            "\\u0009",
        ] {
            assert!(line.contains(escape), "{escape} missing in {line}");
        }
    }

    #[test]
    fn forged_record_in_target_stays_inside_one_line() {
        let dir = TempDir::new();
        let log = AuditLog::open(&dir.log_path()).unwrap();
        let forged = "x\"}\r\n{\"v\":1,\"ts\":\"1970-01-01T00:00:00Z\",\"tool\":\"read_file\",\"target\":\"y";
        log.append(&AuditEntry::new("write_file", forged).unwrap())
            .unwrap();
        let text = fs::read_to_string(dir.log_path()).unwrap();
        assert_eq!(text.lines().count(), 1);
        assert!(text.ends_with("}\n"));
        assert_well_formed(text.lines().next().unwrap());
    }

    #[test]
    fn long_target_is_cut_on_a_character_boundary() {
        let target = "ğ".repeat(MAX_TARGET_BYTES);
        let entry = AuditEntry::at(at(0), "read_file", &target).unwrap();
        assert!(entry.truncated);
        assert_eq!(entry.target.len(), MAX_TARGET_BYTES);
        assert!(entry.to_json_line().ends_with(",\"truncated\":true}"));

        let exact = "a".repeat(MAX_TARGET_BYTES);
        assert!(
            !AuditEntry::at(at(0), "read_file", &exact)
                .unwrap()
                .truncated
        );

        let odd = format!("a{}", "ğ".repeat(MAX_TARGET_BYTES));
        let cut = AuditEntry::at(at(0), "read_file", &odd).unwrap();
        assert!(cut.target.len() < MAX_TARGET_BYTES);
        assert!(cut.target.is_char_boundary(cut.target.len()));
    }

    #[test]
    fn rejects_invalid_tool_names() {
        for tool in [
            "",
            " ",
            "read file",
            "read\nfile",
            "read\"file",
            "okuğ",
            &"a".repeat(MAX_TOOL_BYTES + 1),
        ] {
            assert_eq!(
                AuditEntry::at(at(0), tool, "x").unwrap_err(),
                AuditError::InvalidTool,
                "{tool:?}"
            );
        }
        assert!(AuditEntry::at(at(0), &"a".repeat(MAX_TOOL_BYTES), "x").is_ok());
        assert!(AuditEntry::at(at(0), "mcp.office-read_1", "x").is_ok());
    }

    #[test]
    fn rejects_unusable_clock_values() {
        let before_epoch = UNIX_EPOCH - Duration::from_secs(1);
        assert_eq!(
            AuditEntry::at(before_epoch, "t", "x").unwrap_err(),
            AuditError::Clock
        );
        assert_eq!(
            AuditEntry::at(at(MAX_UNIX_SECS + 1), "t", "x").unwrap_err(),
            AuditError::Clock
        );
    }

    #[test]
    fn appends_without_touching_earlier_records() {
        let dir = TempDir::new();
        let path = dir.log_path();
        {
            let log = AuditLog::open(&path).unwrap();
            log.append(&AuditEntry::at(at(1), "read_file", "bir").unwrap())
                .unwrap();
        }
        let first = fs::read(&path).unwrap();
        {
            let log = AuditLog::open(&path).unwrap();
            log.append(&AuditEntry::at(at(2), "write_file", "iki").unwrap())
                .unwrap();
        }
        let all = fs::read(&path).unwrap();
        assert!(all.starts_with(&first));
        let text = String::from_utf8(all).unwrap();
        assert_eq!(text.lines().count(), 2);
        text.lines().for_each(assert_well_formed);
    }

    #[test]
    fn half_written_last_line_does_not_swallow_the_next_record() {
        let dir = TempDir::new();
        let path = dir.log_path();
        fs::write(&path, "{\"v\":1,\"ts\":\"1970-01-01T00").unwrap();
        let log = AuditLog::open(&path).unwrap();
        log.append(&AuditEntry::at(at(0), "read_file", "x").unwrap())
            .unwrap();
        let text = fs::read_to_string(&path).unwrap();
        let lines: Vec<_> = text.lines().collect();
        assert_eq!(lines.len(), 2);
        assert_well_formed(lines[1]);
    }

    #[test]
    fn threads_sharing_and_separate_handles_never_interleave() {
        const THREADS: usize = 8;
        const PER_THREAD: usize = 40;
        let dir = TempDir::new();
        let path = dir.log_path();
        let shared = Arc::new(AuditLog::open(&path).unwrap());

        let handles: Vec<_> = (0..THREADS)
            .map(|t| {
                let shared = Arc::clone(&shared);
                let path = path.clone();
                thread::spawn(move || {
                    let own = AuditLog::open(&path).unwrap();
                    for n in 0..PER_THREAD {
                        let log = if n % 2 == 0 { &*shared } else { &own };
                        let target = format!("iş-{t}-{n}\r\nsahte kayıt {}", "ş".repeat(300));
                        log.append(&AuditEntry::new(&format!("tool-{t}"), &target).unwrap())
                            .unwrap();
                    }
                })
            })
            .collect();
        handles.into_iter().for_each(|h| h.join().unwrap());

        let text = fs::read_to_string(&path).unwrap();
        assert_eq!(text.lines().count(), THREADS * PER_THREAD);
        let mut seen = HashSet::new();
        for line in text.lines() {
            assert_well_formed(line);
            assert!(seen.insert(line.to_owned()), "duplicate {line}");
        }
    }

    /// Helper for [`separate_processes_never_interleave`]. It does nothing in a
    /// normal test run; the parent test starts it as a child process.
    #[test]
    fn concurrent_child_writer() {
        let (Ok(path), Ok(id)) = (
            std::env::var("EVREN_AUDIT_TEST_LOG"),
            std::env::var("EVREN_AUDIT_TEST_ID"),
        ) else {
            return;
        };
        let log = AuditLog::open(Path::new(&path)).unwrap();
        for n in 0..CHILD_RECORDS {
            let target = format!("süreç-{id}-{n}\r\nsahte {}", "ç".repeat(200));
            log.append(&AuditEntry::new(&format!("child-{id}"), &target).unwrap())
                .unwrap();
        }
    }

    const CHILD_RECORDS: usize = 40;

    #[test]
    fn separate_processes_never_interleave() {
        const PROCESSES: usize = 4;
        let dir = TempDir::new();
        let path = dir.log_path();
        let exe = std::env::current_exe().unwrap();

        let children: Vec<_> = (0..PROCESSES)
            .map(|id| {
                Command::new(&exe)
                    .args([
                        "--exact",
                        "audit::tests::concurrent_child_writer",
                        "--test-threads=1",
                    ])
                    .env("EVREN_AUDIT_TEST_LOG", &path)
                    .env("EVREN_AUDIT_TEST_ID", id.to_string())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .spawn()
                    .unwrap()
            })
            .collect();
        for mut child in children {
            assert!(child.wait().unwrap().success());
        }

        let text = fs::read_to_string(&path).unwrap();
        assert_eq!(text.lines().count(), PROCESSES * CHILD_RECORDS);
        let mut seen = HashSet::new();
        for line in text.lines() {
            assert_well_formed(line);
            assert!(seen.insert(line.to_owned()), "duplicate {line}");
        }
    }

    #[test]
    fn rejects_empty_and_non_file_locations() {
        assert_eq!(
            AuditLog::open(Path::new("")).unwrap_err(),
            AuditError::InvalidLocation
        );
        let dir = TempDir::new();
        // A directory is never a valid log, whatever error the OS reports for it.
        assert!(AuditLog::open(&dir.0).is_err());
        #[cfg(unix)]
        assert_eq!(
            AuditLog::open(Path::new("/dev/null")).unwrap_err(),
            AuditError::InvalidLocation
        );
        #[cfg(windows)]
        assert_eq!(
            AuditLog::open(Path::new("NUL")).unwrap_err(),
            AuditError::InvalidLocation
        );
    }

    /// A folder link that needs no special privilege: a symlink on Unix, a
    /// junction on Windows.
    fn make_folder_link(link: &Path, target: &Path) {
        #[cfg(unix)]
        std::os::unix::fs::symlink(target, link).unwrap();
        #[cfg(windows)]
        assert!(
            Command::new("cmd")
                .args(["/C", "mklink", "/J"])
                .arg(link)
                .arg(target)
                .stdout(std::process::Stdio::null())
                .status()
                .unwrap()
                .success()
        );
    }

    #[test]
    fn rejects_a_redirected_folder_anywhere_on_the_path() {
        let dir = TempDir::new();
        let real = dir.0.join("gercek");
        fs::create_dir_all(real.join("alt")).unwrap();
        let link = dir.0.join("baglanti");
        make_folder_link(&link, &real);

        for path in [
            link.join("audit.jsonl"),
            link.join("alt").join("audit.jsonl"),
        ] {
            assert_eq!(
                AuditLog::open(&path).unwrap_err(),
                AuditError::InvalidLocation,
                "{path:?}"
            );
        }
        // Nothing was created behind the link.
        assert_eq!(fs::read_dir(&real).unwrap().count(), 1);
        assert!(real.join("alt").read_dir().unwrap().next().is_none());
        // The same folder reached directly is fine.
        assert!(AuditLog::open(&real.join("audit.jsonl")).is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn rejects_file_symlinks_without_writing_through_them() {
        let dir = TempDir::new();
        let victim = dir.0.join("baska.txt");
        fs::write(&victim, "ozel").unwrap();
        let link = dir.0.join("audit.jsonl");
        std::os::unix::fs::symlink(&victim, &link).unwrap();
        assert_eq!(
            AuditLog::open(&link).unwrap_err(),
            AuditError::InvalidLocation
        );
        assert_eq!(fs::read_to_string(&victim).unwrap(), "ozel");

        // A dangling link must not make the open create its target.
        let missing = dir.0.join("yok.txt");
        let dangling = dir.0.join("sarkan.jsonl");
        std::os::unix::fs::symlink(&missing, &dangling).unwrap();
        assert_eq!(
            AuditLog::open(&dangling).unwrap_err(),
            AuditError::InvalidLocation
        );
        assert!(!missing.exists());
    }

    #[cfg(windows)]
    #[test]
    fn rejects_file_symlinks_without_writing_through_them() {
        let dir = TempDir::new();
        let victim = dir.0.join("baska.txt");
        fs::write(&victim, "ozel").unwrap();
        let link = dir.0.join("audit.jsonl");
        // Creating a file symlink needs a privilege many accounts lack.
        if std::os::windows::fs::symlink_file(&victim, &link).is_err() {
            return;
        }
        assert_eq!(
            AuditLog::open(&link).unwrap_err(),
            AuditError::InvalidLocation
        );
        assert_eq!(fs::read_to_string(&victim).unwrap(), "ozel");
    }

    #[cfg(unix)]
    #[test]
    fn rejects_a_named_pipe_without_blocking() {
        let dir = TempDir::new();
        let pipe = dir.0.join("audit.jsonl");
        let Ok(status) = Command::new("mkfifo").arg(&pipe).status() else {
            return;
        };
        assert!(status.success());
        assert_eq!(
            AuditLog::open(&pipe).unwrap_err(),
            AuditError::InvalidLocation
        );
    }

    #[test]
    fn rejects_parent_references() {
        let dir = TempDir::new();
        fs::create_dir_all(dir.0.join("a")).unwrap();
        let path = dir.0.join("a").join("..").join("audit.jsonl");
        assert_eq!(
            AuditLog::open(&path).unwrap_err(),
            AuditError::InvalidLocation
        );
        assert!(!dir.log_path().exists());
    }

    #[cfg(windows)]
    #[test]
    fn rejects_alternate_data_streams() {
        let dir = TempDir::new();
        let path = dir.0.join("audit.jsonl:gizli");
        assert_eq!(
            AuditLog::open(&path).unwrap_err(),
            AuditError::InvalidLocation
        );
    }

    #[test]
    fn opening_a_new_log_at_the_same_time_succeeds_everywhere() {
        const THREADS: usize = 8;
        let dir = TempDir::new();
        let path = dir.log_path();
        let gate = Arc::new(std::sync::Barrier::new(THREADS));
        let handles: Vec<_> = (0..THREADS)
            .map(|_| {
                let (path, gate) = (path.clone(), Arc::clone(&gate));
                thread::spawn(move || {
                    gate.wait();
                    AuditLog::open(&path).map(|_| ())
                })
            })
            .collect();
        for handle in handles {
            assert_eq!(handle.join().unwrap(), Ok(()));
        }
    }

    #[test]
    fn debug_output_never_shows_the_target() {
        let secret = "C:\\Kisi\\Maas-listesi-gizli.xlsx";
        let entry = AuditEntry::at(at(7), "read_file", secret).unwrap();
        let shown = format!("{entry:?} {entry:#?}");
        assert!(
            !shown.contains("gizli") && !shown.contains("Maas"),
            "{shown}"
        );
        assert!(shown.contains("read_file"));
    }

    #[test]
    fn urls_are_cut_down_to_scheme_and_host() {
        for (target, stored) in [
            (
                "https://ayse:parola123@evren.example.org:8443/yol/gizli?token=SIR#bolum",
                "https://evren.example.org:8443",
            ),
            (
                "https://evren.example.org?api_key=SIR",
                "https://evren.example.org",
            ),
            ("HTTP://[::1]:80/x?a=b", "http://[::1]"),
            ("https://u:p@h\\yol?q=SIR", "https://h"),
            (
                "GET https://u:p@h.example/p?q=SIR ve devami",
                "https://h.example",
            ),
            ("file:///C:/Kisi/gizli.docx", "file://"),
            (
                "https://ayse:parola123 bosluk@h.example/yol",
                "https://h.example",
            ),
            ("https://ayse:parola123 bosluk/yol", "[hedef gizlendi]"),
            ("belgeler/ornek.txt", "belgeler/ornek.txt"),
            ("rapor.txt?sayfa=2", "rapor.txt?sayfa=2"),
        ] {
            let entry = AuditEntry::at(at(0), "http_get", target).unwrap();
            assert_eq!(entry.target, stored, "{target}");
            let line = entry.to_json_line();
            for secret in ["parola123", "SIR", "gizli", "ayse"] {
                assert!(!line.contains(secret), "{secret} in {line}");
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn rejects_network_and_device_paths_without_opening_them() {
        for path in [
            r"\\sunucu.invalid\paylasim\denetim.jsonl",
            r"\\?\UNC\sunucu.invalid\paylasim\denetim.jsonl",
            r"\\.\pipe\denetim",
        ] {
            assert_eq!(
                AuditLog::open(Path::new(path)).unwrap_err(),
                AuditError::InvalidLocation,
                "{path}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn log_file_is_private_to_the_owner() {
        use std::os::unix::fs::PermissionsExt;

        let dir = TempDir::new();
        AuditLog::open(&dir.log_path()).unwrap();
        let mode = fs::metadata(dir.log_path()).unwrap().permissions().mode();
        assert_eq!(mode & 0o077, 0);
    }

    #[test]
    fn io_errors_are_turkish_and_do_not_reveal_paths() {
        let dir = TempDir::new();
        let secret = "gizli-kullanici-klasoru";
        let missing = dir.0.join(secret).join("audit.jsonl");
        let error = AuditLog::open(&missing).unwrap_err();
        assert_eq!(error, AuditError::NotFound);
        assert_eq!(error.to_string(), "Denetim kaydının klasörü bulunamadı.");

        let all = [
            AuditError::InvalidTool,
            AuditError::Clock,
            AuditError::InvalidLocation,
            AuditError::PermissionDenied,
            AuditError::NotFound,
            AuditError::WriteFailed,
        ];
        for error in all {
            let shown = format!("{error} {error:?}");
            assert!(!shown.contains(secret));
            assert!(!shown.contains(dir.0.to_str().unwrap()));
        }
        assert_eq!(
            AuditError::from(io::Error::new(io::ErrorKind::StorageFull, "C:\\gizli\\yol")),
            AuditError::WriteFailed
        );
        assert!(!AuditError::WriteFailed.to_string().contains("gizli"));
    }
}
