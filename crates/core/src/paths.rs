//! Workspace-confined path resolution for file tools.
//!
//! Tools receive model-controlled strings. [`Workspace::resolve`] turns such a
//! string into a path under the workspace root or refuses it. Absolute paths
//! are rejected here, so callers do not need a separate check.
//!
//! # Rules
//!
//! Lexical rules apply on every host, so a path is judged the same way on
//! Windows and Linux and a workspace can move between them:
//!
//! - Only paths relative to the workspace are accepted. Anything rooted
//!   (`/x`, `\x`), UNC (`\\server\share`), device or verbatim (`\\.\`,
//!   `\\?\`) or drive-based (`C:\x`, `C:x`) is refused.
//! - `/` and `\` both separate components; empty and `.` components are
//!   dropped. Every `..` is refused, even when the result would stay inside.
//! - Names with control or bidirectional-override characters, or any of
//!   `< > : " | ? *` are refused. The colon rule covers NTFS alternate data
//!   streams. Names ending in a dot or space are refused because Windows
//!   would silently strip them.
//! - Windows device names (`CON`, `NUL`, `COM1`, `LPT¹`, ...) are refused with
//!   any extension.
//!
//! The root is then walked from the top, one component at a time, with
//! `symlink_metadata`, so links are never followed. A symbolic link, junction
//! or other reparse point in any component, including the last one, is
//! refused outright instead of being resolved. A path to something that does
//! not exist yet is accepted only when asked for ([`Existence::MayBeNew`]);
//! the part that exists is still verified and the rest is checked by the
//! lexical rules alone. Nothing is created or modified.
//!
//! # Limits
//!
//! The result is a check-time answer. Another process that can change the
//! workspace between [`Workspace::resolve`] and the file operation could swap
//! a directory for a link in that window (TOCTOU). Std offers no portable way
//! to open "relative to a verified directory without following links", so
//! this module narrows the window but does not close it: resolve immediately
//! before opening, and treat a workspace that hostile local processes can
//! write to as outside the threat model. Hard links cannot be told apart from
//! ordinary files and are not detected. Reparse points that are not links
//! (for example OneDrive placeholders) are refused too, because they cannot be
//! told apart from links without unsafe code.

use std::{
    fs, io,
    path::{Component, Path, PathBuf},
};

use thiserror::Error;

const MAX_INPUT_BYTES: usize = 4096;
const MAX_NAME_BYTES: usize = 255;

/// Why a path was refused. Messages never repeat the path that was given.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum PathError {
    #[error("Dosya yolu boş olamaz.")]
    Empty,
    #[error("Dosya yolu veya içindeki bir ad çok uzun.")]
    TooLong,
    #[error(
        "Yalnızca çalışma klasörüne göre yazılmış yollar kullanılabilir; tam yol, sürücü harfi \
         ve ağ yolları kabul edilmez."
    )]
    Absolute,
    #[error("Yol çalışma klasörünün dışına çıkabilir; '..' kullanılamaz.")]
    ParentTraversal,
    #[error(
        "Yolda kullanılamayan bir karakter var ya da bir ad nokta veya boşlukla bitiyor. \
         Denetim karakterleri ile < > : \" | ? * kullanılamaz."
    )]
    InvalidCharacters,
    #[error("Yoldaki bir ad Windows'un ayırdığı aygıt adlarından biri (CON, NUL, COM1 gibi).")]
    ReservedName,
    #[error(
        "Yol bir kısayol, sembolik bağlantı veya bağlantı noktası içeriyor. Güvenlik için \
         bunlara izin verilmiyor."
    )]
    LinkNotAllowed,
    #[error("Yol çalışma klasörünün dışına çıkıyor.")]
    OutsideWorkspace,
    #[error("Dosya veya klasör bulunamadı.")]
    NotFound,
    #[error("Yolun ortasındaki bir öğe klasör değil.")]
    NotADirectory,
    #[error("Bu öğe normal bir dosya veya klasör değil.")]
    SpecialFile,
    #[error("Yol denetlenemedi. Erişim iznini veya bağlantıyı kontrol et.")]
    Io(io::ErrorKind),
    #[error("Çalışma klasörü kullanılamıyor. Var olan, sürücü kökü olmayan bir klasör seç.")]
    InvalidRoot,
}

/// Whether the final target of a resolution has to exist already.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Existence {
    /// Reading, listing or changing an entry that is already there.
    MustExist,
    /// Creating a file or folder; the target may be absent, and so may its
    /// parent folders.
    MayBeNew,
}

/// A path that passed every check at the time it was resolved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedPath {
    absolute: PathBuf,
    relative: String,
    exists: bool,
}

impl ResolvedPath {
    /// The location to hand to the file operation.
    pub fn absolute(&self) -> &Path {
        &self.absolute
    }

    /// The workspace-relative form with `/` separators, `.` for the root.
    /// Use this for approval prompts and audit targets.
    pub fn relative(&self) -> &str {
        &self.relative
    }

    /// Whether the target existed when it was resolved.
    pub fn exists(&self) -> bool {
        self.exists
    }

    pub fn into_path_buf(self) -> PathBuf {
        self.absolute
    }
}

/// A local folder that file tools are confined to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Workspace {
    root: PathBuf,
}

impl Workspace {
    /// Opens `root`, which the user picked. It is canonicalized once, so a
    /// link used as the root itself is resolved here and nowhere else. A
    /// filesystem root is refused because it would make the boundary
    /// meaningless.
    pub fn open(root: impl AsRef<Path>) -> Result<Self, PathError> {
        let root = fs::canonicalize(root.as_ref()).map_err(|_| PathError::InvalidRoot)?;
        if !root.is_dir() || root.parent().is_none() {
            return Err(PathError::InvalidRoot);
        }
        Ok(Self { root })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Resolves a workspace-relative `input` without following links.
    pub fn resolve(&self, input: &str, existence: Existence) -> Result<ResolvedPath, PathError> {
        let names = parse_relative(input)?;

        let mut current = self.root.clone();
        let mut deepest_existing = self.root.clone();
        let mut exists = true;
        for (index, name) in names.iter().enumerate() {
            current.push(name);
            match fs::symlink_metadata(&current) {
                Ok(metadata) => {
                    if is_link(&metadata) {
                        return Err(PathError::LinkNotAllowed);
                    }
                    if index + 1 < names.len() {
                        if !metadata.is_dir() {
                            return Err(PathError::NotADirectory);
                        }
                    } else if !metadata.is_dir() && !metadata.is_file() {
                        return Err(PathError::SpecialFile);
                    }
                    deepest_existing.clone_from(&current);
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    if existence == Existence::MustExist {
                        return Err(PathError::NotFound);
                    }
                    exists = false;
                    current.extend(&names[index + 1..]);
                    break;
                }
                Err(error) => return Err(PathError::Io(error.kind())),
            }
        }

        self.ensure_within(&deepest_existing)?;

        let relative = if names.is_empty() {
            ".".to_owned()
        } else {
            names.join("/")
        };
        Ok(ResolvedPath {
            absolute: current,
            relative,
            exists,
        })
    }

    /// Last line of defense: whatever the walk accepted must still
    /// canonicalize to somewhere under the root.
    fn ensure_within(&self, existing: &Path) -> Result<(), PathError> {
        let canonical = fs::canonicalize(existing).map_err(|error| PathError::Io(error.kind()))?;
        if canonical.starts_with(&self.root) {
            Ok(())
        } else {
            Err(PathError::OutsideWorkspace)
        }
    }
}

/// Splits and validates `input` using only its text. Never touches the disk.
fn parse_relative(input: &str) -> Result<Vec<&str>, PathError> {
    if input.is_empty() {
        return Err(PathError::Empty);
    }
    if input.len() > MAX_INPUT_BYTES {
        return Err(PathError::TooLong);
    }
    if input.starts_with(['/', '\\']) {
        return Err(PathError::Absolute);
    }

    let mut names = Vec::new();
    for (index, name) in input.split(['/', '\\']).enumerate() {
        if name.is_empty() || name == "." {
            continue;
        }
        if index == 0 && has_drive_prefix(name) {
            return Err(PathError::Absolute);
        }
        if name == ".." {
            return Err(PathError::ParentTraversal);
        }
        validate_name(name)?;
        names.push(name);
    }
    Ok(names)
}

fn has_drive_prefix(name: &str) -> bool {
    let mut chars = name.chars();
    matches!((chars.next(), chars.next()), (Some(letter), Some(':')) if letter.is_ascii_alphabetic())
}

fn validate_name(name: &str) -> Result<(), PathError> {
    if name.len() > MAX_NAME_BYTES {
        return Err(PathError::TooLong);
    }
    if name.chars().any(is_forbidden_char) || name.ends_with(['.', ' ']) {
        return Err(PathError::InvalidCharacters);
    }
    if is_reserved_device_name(name) {
        return Err(PathError::ReservedName);
    }
    // The host must agree that this is a single plain name; joining it onto
    // the root then cannot replace or leave the root.
    let mut components = Path::new(name).components();
    match (components.next(), components.next()) {
        (Some(Component::Normal(_)), None) => Ok(()),
        _ => Err(PathError::InvalidCharacters),
    }
}

fn is_forbidden_char(c: char) -> bool {
    c.is_control()
        || matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*')
        // Bidirectional overrides and isolates can make a name read as another
        // one in approval prompts.
        || matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

/// Windows treats `NUL.txt` and `nul .tar.gz` as the NUL device, so only the
/// part before the first dot counts. Full Unicode uppercasing may refuse a
/// few more exotic spellings than Windows would; that is the safe direction.
fn is_reserved_device_name(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end_matches(' ');
    let upper: String = stem.chars().flat_map(char::to_uppercase).collect();
    if matches!(
        upper.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) {
        return true;
    }
    upper
        .strip_prefix("COM")
        .or_else(|| upper.strip_prefix("LPT"))
        .is_some_and(|number| {
            let mut chars = number.chars();
            matches!(
                (chars.next(), chars.next()),
                (Some('0'..='9' | '¹' | '²' | '³'), None)
            )
        })
}

fn is_link(metadata: &fs::Metadata) -> bool {
    if metadata.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // Junctions and every other reparse point, whatever their tag.
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use std::{
        process,
        sync::atomic::{AtomicU32, Ordering},
    };

    use super::*;

    /// A scratch directory holding `ws/` (the workspace) and `outside/`.
    struct Scratch {
        base: PathBuf,
        links: Vec<PathBuf>,
    }

    impl Scratch {
        fn new() -> Self {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let base = std::env::temp_dir().join(format!(
                "evren-paths-test-{}-{}",
                process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(base.join("ws")).unwrap();
            fs::create_dir_all(base.join("outside")).unwrap();
            fs::write(base.join("outside").join("secret.txt"), "secret").unwrap();
            Self {
                base,
                links: Vec::new(),
            }
        }

        fn ws_path(&self, relative: &str) -> PathBuf {
            self.base.join("ws").join(relative)
        }

        fn outside(&self) -> PathBuf {
            self.base.join("outside")
        }

        fn workspace(&self) -> Workspace {
            Workspace::open(self.base.join("ws")).unwrap()
        }

        fn file(&self, relative: &str) {
            let path = self.ws_path(relative);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "content").unwrap();
        }

        fn dir(&self, relative: &str) {
            fs::create_dir_all(self.ws_path(relative)).unwrap();
        }

        fn track_link(&mut self, link: PathBuf) {
            self.links.push(link);
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            // Remove links first so the recursive delete can never reach
            // through one.
            for link in &self.links {
                let _ = fs::remove_dir(link).or_else(|_| fs::remove_file(link));
            }
            let _ = fs::remove_dir_all(&self.base);
        }
    }

    fn resolve(scratch: &Scratch, input: &str) -> Result<ResolvedPath, PathError> {
        scratch.workspace().resolve(input, Existence::MustExist)
    }

    fn resolve_new(scratch: &Scratch, input: &str) -> Result<ResolvedPath, PathError> {
        scratch.workspace().resolve(input, Existence::MayBeNew)
    }

    #[test]
    fn rejects_rooted_drive_unc_device_and_verbatim_paths_on_every_host() {
        for input in [
            "/etc/passwd",
            "\\windows\\system32",
            "//server/share/file",
            "\\\\server\\share\\file",
            "\\\\?\\C:\\Windows",
            "\\\\.\\COM1",
            "\\\\?\\UNC\\server\\share",
            "//?/C:/Windows",
            "C:\\Windows\\win.ini",
            "C:/Windows",
            "c:",
            "C:file.txt",
            "z:\\",
        ] {
            assert_eq!(parse_relative(input), Err(PathError::Absolute), "{input}");
        }
    }

    #[test]
    fn rejects_parent_segments_even_when_they_would_stay_inside() {
        for input in [
            "..",
            "../x",
            "..\\x",
            "a/../b",
            "a\\..\\..\\b",
            "./..",
            "a/b/..",
            "docs/../../outside",
        ] {
            assert_eq!(
                parse_relative(input),
                Err(PathError::ParentTraversal),
                "{input}"
            );
        }
    }

    #[test]
    fn rejects_streams_wildcards_controls_and_trailing_dot_or_space() {
        for input in [
            "a.txt:stream",
            "a.txt::$DATA",
            "dir/a.txt:hidden:$DATA",
            "a/C:file",
            "x*.txt",
            "what?.txt",
            "a<b",
            "a>b",
            "a\"b",
            "a|b",
            "a\0b",
            "a\nb",
            "a\tb",
            "a\u{7f}b",
            "a\u{85}b",
            "name.",
            "name ",
            "dir/name./x",
            "dir/ name /x",
            "...",
            ". .",
            " ",
            "a\u{202e}txt.exe",
            "\u{2066}a",
        ] {
            assert_eq!(
                parse_relative(input),
                Err(PathError::InvalidCharacters),
                "{input:?}"
            );
        }
    }

    #[test]
    fn rejects_windows_device_names_with_any_extension_and_case() {
        for input in [
            "CON",
            "con",
            "Prn",
            "AUX",
            "nul",
            "NUL.txt",
            "dir/nul.tar.gz",
            "nul .txt",
            "COM1",
            "com9.log",
            "COM0",
            "LPT1",
            "lpt3.txt",
            "COM\u{b9}",
            "LPT\u{b2}.txt",
            "COM\u{b3}",
            "CONIN$",
            "conout$",
            "a\\aux\\b",
        ] {
            assert_eq!(
                parse_relative(input),
                Err(PathError::ReservedName),
                "{input:?}"
            );
        }
    }

    #[test]
    fn accepts_names_that_only_resemble_device_names() {
        for input in [
            "console.txt",
            "COM10",
            "COM",
            "LPT",
            "COMX",
            "nulled",
            "auxiliary/x",
            "CON-tract.docx",
            "com.example",
        ] {
            assert!(parse_relative(input).is_ok(), "{input}");
        }
    }

    #[test]
    fn rejects_empty_and_oversized_input() {
        assert_eq!(parse_relative(""), Err(PathError::Empty));
        assert_eq!(
            parse_relative(&"a/".repeat(MAX_INPUT_BYTES)),
            Err(PathError::TooLong)
        );
        assert_eq!(
            parse_relative(&"a".repeat(MAX_NAME_BYTES + 1)),
            Err(PathError::TooLong)
        );
        assert!(parse_relative(&"a".repeat(MAX_NAME_BYTES)).is_ok());
    }

    #[test]
    fn normalizes_separators_and_dot_segments() {
        assert_eq!(parse_relative("./docs//a.txt").unwrap(), ["docs", "a.txt"]);
        assert_eq!(parse_relative(".\\docs\\a.txt").unwrap(), ["docs", "a.txt"]);
        assert_eq!(parse_relative("a\\b/c").unwrap(), ["a", "b", "c"]);
        assert_eq!(parse_relative("docs/").unwrap(), ["docs"]);
        assert!(parse_relative(".").unwrap().is_empty());
        assert!(parse_relative("./").unwrap().is_empty());
    }

    #[test]
    fn handles_unicode_names_without_panicking() {
        for input in [
            "çalışma/Öğrenci Listesi.xlsx",
            "İstanbul/ığdır ŞĞÜ.docx",
            "日本語/ファイル.txt",
            "📄 not.txt",
            "e\u{301}/x",
            "\u{fe0f}",
            "ＮＵＬ.txt",
            "a\u{ff0e}\u{ff0e}/b",
            "a\u{ff3c}b",
            "a\u{ff0f}b",
            "\u{200b}x",
        ] {
            assert!(parse_relative(input).is_ok(), "{input:?}");
        }
        // Full-width look-alikes are ordinary names, not separators or dots.
        assert_eq!(parse_relative("a\u{ff3c}b").unwrap(), ["a\u{ff3c}b"]);
        assert_eq!(
            parse_relative("\u{ff0e}\u{ff0e}").unwrap(),
            ["\u{ff0e}\u{ff0e}"]
        );
    }

    #[test]
    fn every_scalar_value_is_classified_without_panic_and_accepted_names_are_plain() {
        for code in 0..=0x10_FFFFu32 {
            let Some(c) = char::from_u32(code) else {
                continue;
            };
            for input in [format!("a{c}b"), format!("{c}"), format!("{c}.{c}/{c}")] {
                let Ok(names) = parse_relative(&input) else {
                    continue;
                };
                for name in names {
                    let mut parts = Path::new(name).components();
                    assert!(
                        matches!(
                            (parts.next(), parts.next()),
                            (Some(Component::Normal(_)), None)
                        ),
                        "{input:?}"
                    );
                    assert!(!name.contains(['/', '\\', ':']), "{input:?}");
                    assert!(!name.ends_with(['.', ' ']), "{input:?}");
                    assert!(!name.chars().any(char::is_control), "{input:?}");
                    assert_ne!(name, "..");
                }
            }
        }
    }

    #[test]
    fn resolves_existing_files_and_folders_inside_the_workspace() {
        let scratch = Scratch::new();
        scratch.file("docs/rapor.docx");
        scratch.file("çalışma/Öğrenci Listesi.xlsx");

        let file = resolve(&scratch, "docs/rapor.docx").unwrap();
        assert_eq!(file.relative(), "docs/rapor.docx");
        assert!(file.exists());
        assert!(file.absolute().starts_with(scratch.workspace().root()));
        assert!(
            file.absolute()
                .ends_with(Path::new("docs").join("rapor.docx"))
        );

        assert_eq!(resolve(&scratch, ".\\docs\\\\rapor.docx").unwrap(), file);
        assert_eq!(resolve(&scratch, "docs").unwrap().relative(), "docs");
        assert_eq!(
            resolve(&scratch, "çalışma/Öğrenci Listesi.xlsx")
                .unwrap()
                .relative(),
            "çalışma/Öğrenci Listesi.xlsx"
        );

        let root = resolve(&scratch, ".").unwrap();
        assert_eq!(root.relative(), ".");
        assert_eq!(root.absolute(), scratch.workspace().root());
    }

    #[test]
    fn missing_targets_depend_on_the_requested_existence() {
        let scratch = Scratch::new();
        scratch.dir("docs");

        assert_eq!(resolve(&scratch, "docs/yok.txt"), Err(PathError::NotFound));
        assert_eq!(resolve(&scratch, "yok/yok.txt"), Err(PathError::NotFound));

        let new_file = resolve_new(&scratch, "docs/yeni.txt").unwrap();
        assert!(!new_file.exists());
        assert_eq!(new_file.relative(), "docs/yeni.txt");
        assert_eq!(
            new_file.absolute(),
            scratch.workspace().root().join("docs").join("yeni.txt")
        );

        let nested = resolve_new(&scratch, "yeni/klasör/dosya.txt").unwrap();
        assert!(!nested.exists());
        assert_eq!(nested.relative(), "yeni/klasör/dosya.txt");

        let existing = resolve_new(&scratch, "docs").unwrap();
        assert!(existing.exists());
    }

    #[test]
    fn resolving_never_creates_anything() {
        let scratch = Scratch::new();
        resolve_new(&scratch, "a/b/c.txt").unwrap();
        assert_eq!(fs::read_dir(scratch.base.join("ws")).unwrap().count(), 0);
    }

    #[test]
    fn a_file_in_the_middle_of_the_path_is_not_a_folder() {
        let scratch = Scratch::new();
        scratch.file("a.txt");
        assert_eq!(resolve(&scratch, "a.txt/b"), Err(PathError::NotADirectory));
        assert_eq!(
            resolve_new(&scratch, "a.txt/b/c"),
            Err(PathError::NotADirectory)
        );
    }

    #[test]
    fn escapes_are_rejected_before_the_disk_is_consulted() {
        let scratch = Scratch::new();
        scratch.file("a/b.txt");
        let outside = format!("../outside/{}", "secret.txt");
        for input in [
            outside.as_str(),
            "a/../a/b.txt",
            "/etc/passwd",
            "C:\\Windows\\win.ini",
            "\\\\server\\share",
            "a/b.txt:stream",
        ] {
            assert!(resolve(&scratch, input).is_err(), "{input}");
            assert!(resolve_new(&scratch, input).is_err(), "{input}");
        }
        // An absolute path to a real file inside the workspace is refused too.
        let inside = scratch.ws_path("a/b.txt");
        assert_eq!(
            resolve(&scratch, inside.to_str().unwrap()),
            Err(PathError::Absolute)
        );
    }

    #[test]
    fn ensure_within_rejects_paths_that_canonicalize_elsewhere() {
        let scratch = Scratch::new();
        let workspace = scratch.workspace();
        assert_eq!(workspace.ensure_within(workspace.root()), Ok(()));
        assert_eq!(
            workspace.ensure_within(&scratch.outside()),
            Err(PathError::OutsideWorkspace)
        );
        assert_eq!(
            workspace.ensure_within(&scratch.outside().join("secret.txt")),
            Err(PathError::OutsideWorkspace)
        );
        assert_eq!(
            workspace.ensure_within(&scratch.ws_path("yok")),
            Err(PathError::Io(io::ErrorKind::NotFound))
        );
    }

    #[test]
    fn open_requires_an_existing_folder_that_is_not_a_filesystem_root() {
        let scratch = Scratch::new();
        assert_eq!(
            Workspace::open(scratch.ws_path("yok")),
            Err(PathError::InvalidRoot)
        );
        scratch.file("dosya.txt");
        assert_eq!(
            Workspace::open(scratch.ws_path("dosya.txt")),
            Err(PathError::InvalidRoot)
        );
        let drive_root = std::env::temp_dir()
            .ancestors()
            .last()
            .unwrap()
            .to_path_buf();
        assert_eq!(Workspace::open(drive_root), Err(PathError::InvalidRoot));

        let opened = Workspace::open(scratch.base.join("ws").join(".")).unwrap();
        assert_eq!(opened.root(), scratch.workspace().root());
    }

    #[test]
    fn error_messages_are_turkish_and_do_not_echo_input() {
        let secret = "gizli-ad";
        for error in [
            PathError::Empty,
            PathError::TooLong,
            PathError::Absolute,
            PathError::ParentTraversal,
            PathError::InvalidCharacters,
            PathError::ReservedName,
            PathError::LinkNotAllowed,
            PathError::OutsideWorkspace,
            PathError::NotFound,
            PathError::NotADirectory,
            PathError::SpecialFile,
            PathError::Io(io::ErrorKind::PermissionDenied),
            PathError::InvalidRoot,
        ] {
            let message = error.to_string();
            assert!(!message.is_empty());
            assert!(!message.contains(secret));
        }
        assert_eq!(
            PathError::ParentTraversal.to_string(),
            "Yol çalışma klasörünün dışına çıkabilir; '..' kullanılamaz."
        );
    }

    #[cfg(unix)]
    mod unix {
        use std::os::unix::fs::symlink;

        use super::*;

        #[test]
        fn symlinked_folder_pointing_outside_is_refused_in_the_middle_of_a_path() {
            let mut scratch = Scratch::new();
            let link = scratch.ws_path("link");
            symlink(scratch.outside(), &link).unwrap();
            scratch.track_link(link);

            assert_eq!(
                resolve(&scratch, "link/secret.txt"),
                Err(PathError::LinkNotAllowed)
            );
            assert_eq!(
                resolve_new(&scratch, "link/new.txt"),
                Err(PathError::LinkNotAllowed)
            );
            assert_eq!(resolve(&scratch, "link"), Err(PathError::LinkNotAllowed));
        }

        #[test]
        fn symlinked_file_is_refused_for_reading_and_for_overwriting() {
            let mut scratch = Scratch::new();
            let link = scratch.ws_path("kisayol.txt");
            symlink(scratch.outside().join("secret.txt"), &link).unwrap();
            scratch.track_link(link);

            assert_eq!(
                resolve(&scratch, "kisayol.txt"),
                Err(PathError::LinkNotAllowed)
            );
            assert_eq!(
                resolve_new(&scratch, "kisayol.txt"),
                Err(PathError::LinkNotAllowed)
            );
        }

        #[test]
        fn dangling_symlink_cannot_be_used_to_create_a_file_outside() {
            let mut scratch = Scratch::new();
            let link = scratch.ws_path("yeni.txt");
            symlink(scratch.outside().join("olusacak.txt"), &link).unwrap();
            scratch.track_link(link);

            assert_eq!(
                resolve_new(&scratch, "yeni.txt"),
                Err(PathError::LinkNotAllowed)
            );
        }

        #[test]
        fn symlink_staying_inside_the_workspace_is_still_refused() {
            let mut scratch = Scratch::new();
            scratch.file("gercek/a.txt");
            let link = scratch.ws_path("takma");
            symlink(scratch.ws_path("gercek"), &link).unwrap();
            scratch.track_link(link);

            assert_eq!(
                resolve(&scratch, "takma/a.txt"),
                Err(PathError::LinkNotAllowed)
            );
            assert!(resolve(&scratch, "gercek/a.txt").is_ok());
        }

        #[test]
        fn nested_link_below_a_real_folder_is_found() {
            let mut scratch = Scratch::new();
            scratch.dir("a/b");
            let link = scratch.ws_path("a/b/c");
            symlink(scratch.outside(), &link).unwrap();
            scratch.track_link(link);

            assert_eq!(
                resolve(&scratch, "a/b/c/secret.txt"),
                Err(PathError::LinkNotAllowed)
            );
            assert!(resolve(&scratch, "a/b").is_ok());
        }

        #[test]
        fn symlink_loops_are_refused_without_following() {
            let mut scratch = Scratch::new();
            let first = scratch.ws_path("a");
            let second = scratch.ws_path("b");
            symlink(&second, &first).unwrap();
            symlink(&first, &second).unwrap();
            scratch.track_link(first);
            scratch.track_link(second);

            assert_eq!(resolve(&scratch, "a/x"), Err(PathError::LinkNotAllowed));
            assert_eq!(resolve_new(&scratch, "b"), Err(PathError::LinkNotAllowed));
        }

        #[test]
        fn backslash_is_a_separator_not_a_file_name_character() {
            let scratch = Scratch::new();
            scratch.file("a\\b.txt");
            // Created above as one file named `a\b.txt`; the resolver reads the
            // input as folder `a` and file `b.txt`, which does not exist.
            assert_eq!(resolve(&scratch, "a\\b.txt"), Err(PathError::NotFound));
        }

        #[test]
        fn fifo_is_not_a_regular_file() {
            let scratch = Scratch::new();
            let made = process::Command::new("mkfifo")
                .arg(scratch.ws_path("boru"))
                .status();
            if !matches!(made, Ok(status) if status.success()) {
                eprintln!("mkfifo unavailable; skipping");
                return;
            }
            assert_eq!(resolve(&scratch, "boru"), Err(PathError::SpecialFile));
        }
    }

    #[cfg(windows)]
    mod windows {
        use super::*;

        fn make_junction(link: &Path, target: &Path) {
            // `mklink` reads a `/` in a path as the start of a switch.
            let backslashed = |path: &Path| path.to_string_lossy().replace('/', "\\");
            let status = process::Command::new("cmd")
                .arg("/C")
                .arg("mklink")
                .arg("/J")
                .arg(backslashed(link))
                .arg(backslashed(target))
                .stdout(process::Stdio::null())
                .status()
                .unwrap();
            assert!(status.success(), "mklink /J failed");
        }

        #[test]
        fn junction_pointing_outside_is_refused_in_the_middle_of_a_path() {
            let mut scratch = Scratch::new();
            let link = scratch.ws_path("baglanti");
            make_junction(&link, &scratch.outside());
            scratch.track_link(link);

            assert_eq!(
                resolve(&scratch, "baglanti/secret.txt"),
                Err(PathError::LinkNotAllowed)
            );
            assert_eq!(
                resolve(&scratch, "baglanti\\secret.txt"),
                Err(PathError::LinkNotAllowed)
            );
            assert_eq!(
                resolve_new(&scratch, "baglanti/yeni.txt"),
                Err(PathError::LinkNotAllowed)
            );
            assert_eq!(
                resolve(&scratch, "baglanti"),
                Err(PathError::LinkNotAllowed)
            );
        }

        #[test]
        fn junction_staying_inside_the_workspace_is_still_refused() {
            let mut scratch = Scratch::new();
            scratch.file("gercek/a.txt");
            let link = scratch.ws_path("takma");
            make_junction(&link, &scratch.ws_path("gercek"));
            scratch.track_link(link);

            assert_eq!(
                resolve(&scratch, "takma/a.txt"),
                Err(PathError::LinkNotAllowed)
            );
        }

        #[test]
        fn nested_junction_below_a_real_folder_is_found() {
            let mut scratch = Scratch::new();
            scratch.dir("a/b");
            let link = scratch.ws_path("a/b/c");
            make_junction(&link, &scratch.outside());
            scratch.track_link(link);

            assert_eq!(
                resolve(&scratch, "a/b/c/secret.txt"),
                Err(PathError::LinkNotAllowed)
            );
        }

        #[test]
        fn symlinks_are_refused_when_the_account_may_create_them() {
            use std::os::windows::fs::{symlink_dir, symlink_file};

            let mut scratch = Scratch::new();
            let dir_link = scratch.ws_path("klasor-kisayolu");
            if symlink_dir(scratch.outside(), &dir_link).is_ok() {
                scratch.track_link(dir_link);
                assert_eq!(
                    resolve(&scratch, "klasor-kisayolu/secret.txt"),
                    Err(PathError::LinkNotAllowed)
                );
            } else {
                eprintln!("symbolic links not permitted for this account; skipping");
            }
            let file_link = scratch.ws_path("dosya-kisayolu.txt");
            if symlink_file(scratch.outside().join("secret.txt"), &file_link).is_ok() {
                scratch.track_link(file_link);
                assert_eq!(
                    resolve(&scratch, "dosya-kisayolu.txt"),
                    Err(PathError::LinkNotAllowed)
                );
            }
        }

        #[test]
        fn windows_spellings_of_the_workspace_root_are_not_inputs() {
            let scratch = Scratch::new();
            let root = scratch.workspace().root().to_path_buf();
            let plain = root.to_string_lossy().replace("\\\\?\\", "");
            for input in [root.to_string_lossy().into_owned(), plain] {
                assert_eq!(
                    resolve(&scratch, &input),
                    Err(PathError::Absolute),
                    "{input}"
                );
            }
        }
    }
}
