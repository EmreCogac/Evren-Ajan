//! Which programs the screen helper may read and operate.
//!
//! Policy only: nothing here looks at a window. The later tool finds the
//! program path and the elevation of the process that owns a window and asks
//! [`ScreenControl::check`] before every single read or action.
//!
//! # How a program is identified
//!
//! By the full path of its `.exe`, never by a window title or a bare file name.
//! Paths are compared as text, after being brought into one spelling, and every
//! spelling that could mean something else is refused:
//!
//! * only `X:\...`; `/` is read as `\`, and a `\\?\` prefix is dropped;
//! * network (`\\server\...`), device (`\\.\`, `\??\`) and relative paths are
//!   refused;
//! * `.`, `..`, doubled separators, trailing dots or spaces, `:` (data streams),
//!   device names such as `CON` and 8.3 short names (`PROGRA~1`) are refused;
//! * letter case is ignored for ASCII only. Other letters must match exactly, so
//!   a difference in them refuses instead of guessing how the file system folds
//!   them (`İ` and `ı` in particular).
//!
//! # Where a program must be installed
//!
//! Below `C:\Program Files` or `C:\Program Files (x86)`, where an ordinary user
//! cannot put or replace a file. Downloads, Temp, the desktop, `AppData` and
//! folders such as `C:\Tools` are refused: whoever can write there can swap the
//! chosen program for another one. The one exception is a path the
//! administrator lists in `screen_programs`; that is their decision. Everything
//! below the Windows folder is a system tool and always refused.
//!
//! # What the bans can and cannot detect
//!
//! Browsers, password managers, system tools, shells, remote desktop programs
//! and this program are refused on every call, whatever any list says. They are
//! recognised by file name, by the name of an installation folder and, for
//! browsers, by the engine libraries lying next to the program (so a renamed or
//! copied Chrome, Edge or Firefox is still seen). A browser that is renamed,
//! built on an engine not listed here and installed where the user chose it is
//! not detected; neither are web pages shown inside an ordinary program
//! (WebView, CEF, Electron). The version information inside the file is not
//! read. A mapped or `subst` drive looks like a local one, which matters only
//! for paths the administrator lists.

use std::{
    fmt, fs, io,
    path::{Path, PathBuf},
};

use serde::Deserialize;
use thiserror::Error;

use crate::{
    audit::{AuditError, AuditLog, Outcome},
    config::{PolicyConfig, SwitchState},
    settings::{
        SettingsError, UserSettings, lock_for_reading, lock_for_writing, read_contents,
        replace_file,
    },
};

const LIST_FILE: &str = "screen_programs.toml";
const MAX_LIST_BYTES: u64 = 64 * 1024;
const MAX_PROGRAMS: usize = 50;
const MAX_PATH_BYTES: usize = 520;
/// More entries than this in a program folder and it is not looked through.
const MAX_FOLDER_ENTRIES: usize = 20_000;

const PROTECTED_FOLDERS: [&str; 2] = ["program files", "program files (x86)"];

/// Why a program may not be used. The texts can be shown as they are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum Refusal {
    #[error("Ekran yardımcısı kapalı.")]
    Off,
    #[error(
        "Programın yeri net olarak anlaşılamadı. Bu bilgisayardaki tam yoluyla bir .exe dosyası seç."
    )]
    UnclearPath,
    #[error("Tarayıcılarda ekran yardımcısı hiçbir zaman çalışmaz.")]
    Browser,
    #[error("Parola yöneticilerinde ekran yardımcısı hiçbir zaman çalışmaz.")]
    PasswordManager,
    #[error(
        "Sistem ayarlarında, yönetim araçlarında ve komut pencerelerinde ekran yardımcısı hiçbir zaman çalışmaz."
    )]
    SystemTool,
    #[error("Uzak masaüstü programlarında ekran yardımcısı hiçbir zaman çalışmaz.")]
    RemoteDesktop,
    #[error("Ekran yardımcısı Evren Ajan'ın kendi penceresinde çalışmaz.")]
    OwnProgram,
    #[error("Bu program yönetici yetkisiyle çalışıyor. Ekran yardımcısı ona dokunmaz.")]
    Elevated,
    #[error("Programın yetki düzeyi anlaşılamadığı için ekran yardımcısı ona dokunmaz.")]
    UnknownElevation,
    #[error(
        "Bu program korumalı bir klasörde (Program Files) kurulu değil. Gerekiyorsa BT biriminden izin iste."
    )]
    UnprotectedFolder,
    #[error("Bu programa yöneticin izin vermiyor.")]
    NotAllowedByAdmin,
    #[error("Bu program izin verdiğin programlar arasında değil.")]
    NotOnList,
}

#[derive(Debug, Error)]
pub enum ScreenError {
    #[error(transparent)]
    Refused(#[from] Refusal),
    /// The administrator decided; the text is the explanation of the switch.
    #[error("{0}")]
    Locked(&'static str),
    #[error("En fazla {MAX_PROGRAMS} program ekleyebilirsin. Önce birini çıkar.")]
    ListFull,
    #[error(transparent)]
    Save(#[from] SettingsError),
    #[error(transparent)]
    Audit(#[from] AuditError),
}

/// Whether the process that owns a window runs with administrator rights.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Elevation {
    Normal,
    Elevated,
    Unknown,
}

/// What the caller found out about the process that owns a window.
#[derive(Debug, Clone, Copy)]
pub struct ProgramFacts<'a> {
    /// The full path of the process image, taken from the process id.
    pub path: &'a Path,
    pub elevation: Elevation,
}

/// Permission for one read or action. Only [`ScreenControl::check`] makes one,
/// so a function that takes it cannot be called around the check. Ask again for
/// every read and action: the user may have changed their mind.
#[derive(PartialEq, Eq)]
pub struct Allowed {
    program: ProgramPath,
}

impl Allowed {
    pub fn path(&self) -> &str {
        &self.program.text
    }
}

impl fmt::Debug for Allowed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Allowed")
    }
}

/// A program path in the one spelling that is stored and compared.
#[derive(Debug, Clone)]
pub(crate) struct ProgramPath {
    text: String,
    /// `text` with ASCII letters in lower case.
    key: String,
}

impl PartialEq for ProgramPath {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key
    }
}

impl Eq for ProgramPath {}

impl ProgramPath {
    /// `None` for anything that is not one plain local `.exe` path.
    pub(crate) fn parse(path: &str) -> Option<Self> {
        if path.len() > MAX_PATH_BYTES {
            return None;
        }
        let path = path.replace('/', "\\");
        let path = path.strip_prefix(r"\\?\").unwrap_or(&path);
        let (drive, rest) = path.split_once(":\\")?;
        if drive.len() != 1 || !drive.bytes().all(|b| b.is_ascii_alphabetic()) {
            return None;
        }
        if !rest.split('\\').all(is_plain_name) {
            return None;
        }
        let text = format!("{}:\\{rest}", drive.to_ascii_uppercase());
        let key = text.to_ascii_lowercase();
        key.ends_with(".exe").then_some(Self { text, key })
    }

    /// The folders below the drive, and the file name, in lower case.
    fn parts(&self) -> (Vec<&str>, &str) {
        let mut folders: Vec<&str> = self.key.split('\\').skip(1).collect();
        let file = folders.pop().unwrap_or_default();
        (folders, file)
    }

    fn file_name(&self) -> &str {
        self.text.rsplit('\\').next().unwrap_or_default()
    }

    fn folder(&self) -> &str {
        self.text.rsplit_once('\\').map_or("", |(folder, _)| folder)
    }
}

/// One path component that can only be read one way.
fn is_plain_name(name: &str) -> bool {
    let forbidden = |c: char| {
        c.is_control()
            || matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
    };
    if name.is_empty() || name.ends_with(['.', ' ']) || name.starts_with(' ') {
        return false;
    }
    if name.contains(forbidden) {
        return false;
    }
    let stem = name.split('.').next().unwrap_or_default().trim_end();
    let upper = stem.to_ascii_uppercase();
    let numbered = |prefix: &str| {
        upper
            .strip_prefix(prefix)
            .is_some_and(|n| n.chars().count() == 1 && n.chars().all(|c| c.is_numeric()))
    };
    if matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL") || numbered("COM") || numbered("LPT")
    {
        return false;
    }
    !is_short_name(name)
}

/// An 8.3 alias such as `PROGRA~1` or `CHROME~1.EXE`. The same file has a long
/// name, which is the one to give.
fn is_short_name(name: &str) -> bool {
    let (stem, extension) = name.split_once('.').unwrap_or((name, ""));
    stem.len() <= 8
        && extension.len() <= 3
        && stem.rsplit_once('~').is_some_and(|(_, number)| {
            !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit())
        })
}

struct Ban {
    refusal: Refusal,
    /// File names without `.exe`.
    programs: &'static [&'static str],
    /// Beginnings of file names, for programs that ship several variants.
    program_prefixes: &'static [&'static str],
    /// Exact folder names anywhere on the way.
    folders: &'static [&'static str],
    /// Beginnings of folder names, which covers store package folders.
    folder_prefixes: &'static [&'static str],
}

impl Ban {
    fn covers(&self, folders: &[&str], stem: &str) -> bool {
        self.programs.contains(&stem)
            || self.program_prefixes.iter().any(|p| stem.starts_with(p))
            || folders.iter().any(|folder| {
                self.folders.contains(folder)
                    || self.folder_prefixes.iter().any(|p| folder.starts_with(p))
            })
    }
}

/// All in ASCII lower case.
const BANS: &[Ban] = &[
    Ban {
        refusal: Refusal::OwnProgram,
        programs: &[],
        program_prefixes: &["evren-ajan", "evren ajan", "evren-app"],
        folders: &[],
        folder_prefixes: &["evren-ajan", "evren ajan"],
    },
    Ban {
        refusal: Refusal::Browser,
        programs: &[
            "arc",
            "basilisk",
            "browser",
            "centbrowser",
            "chrome",
            "chrome_proxy",
            "chromium",
            "dragon",
            "duckduckgo",
            "epic",
            "falkon",
            "floorp",
            "iexplore",
            "iridium",
            "konqueror",
            "librewolf",
            "maxthon",
            "midori",
            "msedge",
            "msedge_proxy",
            "msedgewebview2",
            "mullvadbrowser",
            "opera",
            "palemoon",
            "safari",
            "seamonkey",
            "sidekick",
            "slimjet",
            "thorium",
            "vivaldi",
            "waterfox",
            "whale",
            "yandex",
            "zen",
        ],
        program_prefixes: &["firefox", "brave", "chrome_pwa"],
        folders: &[
            "chrome",
            "chrome beta",
            "chrome dev",
            "chrome sxs",
            "chromium",
            "edge",
            "edge beta",
            "edge dev",
            "edgecore",
            "edgewebview",
            "internet explorer",
            "opera",
            "opera gx",
            "tor browser",
            "vivaldi",
            "yandexbrowser",
        ],
        folder_prefixes: &[
            "mozilla firefox",
            "mozilla.firefox",
            "bravesoftware",
            "brave-browser",
            "microsoft.microsoftedge",
        ],
    },
    Ban {
        refusal: Refusal::PasswordManager,
        programs: &[
            "authy desktop",
            "enpass",
            "keeper",
            "keeperpasswordmanager",
            "nordpass",
            "protonpass",
            "proton pass",
            "pwsafe",
            "roboform",
            "winauth",
        ],
        program_prefixes: &["1password", "bitwarden", "keepass", "lastpass", "dashlane"],
        folders: &[
            "enpass",
            "keeper security",
            "nordpass",
            "password safe",
            "siber systems",
        ],
        folder_prefixes: &[
            "1password",
            "agilebits",
            "bitwarden",
            "keepass",
            "lastpass",
            "dashlane",
        ],
    },
    Ban {
        refusal: Refusal::SystemTool,
        programs: &[
            "alacritty",
            "bash",
            "clink",
            "cmd",
            "cmder",
            "code",
            "code - insiders",
            "codium",
            "conemu",
            "conemu64",
            "conhost",
            "consent",
            "control",
            "credentialuibroker",
            "cscript",
            "cursor",
            "devenv",
            "explorer",
            "git-bash",
            "git-cmd",
            "hyper",
            "idea64",
            "kitty",
            "logonui",
            "mintty",
            "mmc",
            "msconfig",
            "mshta",
            "msiexec",
            "node",
            "openconsole",
            "perfmon",
            "processhacker",
            "pycharm64",
            "regedit",
            "regedt32",
            "resmon",
            "rundll32",
            "sh",
            "systeminformer",
            "systemsettings",
            "tabby",
            "taskmgr",
            "terminus",
            "wezterm",
            "wezterm-gui",
            "windowsterminal",
            "windsurf",
            "wscript",
            "wsl",
            "wt",
            "zsh",
        ],
        program_prefixes: &[
            "powershell",
            "pwsh",
            "python",
            "procexp",
            "procmon",
            "ubuntu",
        ],
        folders: &["git", "powershell", "windows kits", "sysinternals"],
        folder_prefixes: &["microsoft.windowsterminal", "microsoft.powershell"],
    },
    Ban {
        refusal: Refusal::RemoteDesktop,
        programs: &[
            "aa_v3",
            "msra",
            "msrdc",
            "msrdcw",
            "mstsc",
            "parsecd",
            "putty",
            "quickassist",
            "remoting_desktop",
            "remoting_host",
            "strwinclt",
            "tvnviewer",
            "tvnserver",
            "uvnc_launcher",
            "vmconnect",
            "vmware",
            "vmware-vmx",
            "virtualbox",
            "virtualboxvm",
            "vncviewer",
            "vncserver",
            "wfica32",
            "winvnc",
            "mobaxterm",
            "winscp",
        ],
        program_prefixes: &[
            "anydesk",
            "teamviewer",
            "rustdesk",
            "ultraviewer",
            "logmein",
            "splashtop",
            "supremo",
            "ammyy",
            "screenconnect",
            "zohoassist",
            "parsec",
        ],
        folders: &["ultravnc", "tigervnc", "tightvnc", "realvnc"],
        folder_prefixes: &[
            "anydesk",
            "teamviewer",
            "rustdesk",
            "screenconnect",
            "microsoft.remotedesktop",
            "microsoftcorporationii.quickassist",
        ],
    },
];

/// Libraries a browser engine ships next to its program.
const ENGINE_FILES: [&str; 4] = ["chrome.dll", "msedge.dll", "xul.dll", "opera_browser.dll"];

/// The names in a program's folder and in the version folders below it (where
/// Chromium keeps its libraries). `None` if that cannot be read.
fn list_folder(folder: &str) -> Option<Vec<String>> {
    let mut names = Vec::new();
    let mut folders = vec![(PathBuf::from(folder), true)];
    while let Some((folder, look_below)) = folders.pop() {
        for entry in fs::read_dir(folder).ok()? {
            let entry = entry.ok()?;
            let name = entry.file_name().to_string_lossy().into_owned();
            let version = name.starts_with(|c: char| c.is_ascii_digit());
            if look_below && version && entry.file_type().ok()?.is_dir() {
                folders.push((entry.path(), false));
            }
            names.push(name);
            if names.len() > MAX_FOLDER_ENTRIES {
                return None;
            }
        }
    }
    Some(names)
}

/// The screen helper's switch and list of programs, under the machine policy.
///
/// The saved choices are read again on every call, so turning the helper off or
/// removing a program takes effect at once, also from another window.
#[derive(Clone)]
pub struct ScreenControl {
    policy: PolicyConfig,
    data_dir: PathBuf,
    own_program: Option<ProgramPath>,
    list_folder: fn(&str) -> Option<Vec<String>>,
}

impl ScreenControl {
    /// `data_dir` is the folder of [`crate::settings::data_dir`].
    pub fn new(policy: PolicyConfig, data_dir: PathBuf) -> Self {
        let own_program = std::env::current_exe()
            .ok()
            .and_then(|path| ProgramPath::parse(path.to_str()?));
        Self {
            policy,
            data_dir,
            own_program,
            list_folder,
        }
    }

    /// Program folders that are not on this computer, for tests of other crates.
    #[cfg(feature = "test-util")]
    pub fn with_folder_listing(mut self, list: fn(&str) -> Option<Vec<String>>) -> Self {
        self.list_folder = list;
        self
    }

    pub fn state(&self) -> SwitchState {
        self.policy
            .screen(UserSettings::load(&self.data_dir).screen)
    }

    /// Turn the helper on or off, as the user chose just now. Turning it on is
    /// not done unless it can be written to the audit log; turning it off is
    /// done first and logged after.
    pub fn set_enabled(&self, on: bool, audit: &AuditLog) -> Result<SwitchState, ScreenError> {
        let state = self.state();
        if state.locked {
            return Err(ScreenError::Locked(state.explanation));
        }
        let tool = if on { "screen_on" } else { "screen_off" };
        self.logged(audit, tool, "ekran yardımcısı", on, || {
            UserSettings::update(&self.data_dir, |settings| settings.screen = Some(on))?;
            Ok(())
        })?;
        Ok(self.state())
    }

    /// The programs the user chose. Some may be refused by now; [`Self::check`]
    /// decides.
    pub fn programs(&self) -> Vec<String> {
        self.load_list()
            .into_iter()
            .map(|program| program.text)
            .collect()
    }

    /// Add a program the user picked. Banned programs never get on the list.
    pub fn add(&self, path: &Path, audit: &AuditLog) -> Result<(), ScreenError> {
        let state = self.policy.screen(None);
        if state.locked {
            return Err(ScreenError::Locked(state.explanation));
        }
        let program = self.vet(path, Elevation::Normal)?;
        self.logged(audit, "screen_add", program.file_name(), true, || {
            self.change_list(|list| {
                if !list.contains(&program) {
                    if list.len() >= MAX_PROGRAMS {
                        return Err(ScreenError::ListFull);
                    }
                    list.push(program.clone());
                }
                Ok(())
            })
        })
    }

    /// Take a program off the list. This is possible even while locked.
    pub fn remove(&self, path: &Path, audit: &AuditLog) -> Result<(), ScreenError> {
        let program = path
            .to_str()
            .and_then(ProgramPath::parse)
            .ok_or(Refusal::UnclearPath)?;
        if !self.load_list().contains(&program) {
            return Ok(());
        }
        self.logged(audit, "screen_remove", program.file_name(), false, || {
            self.change_list(|list| {
                list.retain(|listed| *listed != program);
                Ok(())
            })
        })
    }

    /// Whether this process may be read or operated right now.
    pub fn check(&self, facts: &ProgramFacts<'_>) -> Result<Allowed, Refusal> {
        if !self.state().enabled {
            return Err(Refusal::Off);
        }
        let program = self.vet(facts.path, facts.elevation)?;
        if !self.load_list().contains(&program) {
            return Err(Refusal::NotOnList);
        }
        Ok(Allowed { program })
    }

    /// Why this process may not be put on the list, `None` if it may. The
    /// switch and the list play no part in the answer.
    pub fn refusal(&self, facts: &ProgramFacts<'_>) -> Option<Refusal> {
        self.vet(facts.path, facts.elevation).err()
    }

    /// Everything that holds regardless of the user's list.
    fn vet(&self, path: &Path, elevation: Elevation) -> Result<ProgramPath, Refusal> {
        let program = path
            .to_str()
            .and_then(ProgramPath::parse)
            .ok_or(Refusal::UnclearPath)?;
        let (folders, file) = program.parts();
        let stem = file.strip_suffix(".exe").unwrap_or(file);

        let own_folder = self
            .own_program
            .as_ref()
            .is_some_and(|own| own.folder().eq_ignore_ascii_case(program.folder()));
        if own_folder {
            return Err(Refusal::OwnProgram);
        }
        if let Some(ban) = BANS.iter().find(|ban| ban.covers(&folders, stem)) {
            return Err(ban.refusal);
        }
        if folders.first() == Some(&"windows") {
            return Err(Refusal::SystemTool);
        }
        match elevation {
            Elevation::Normal => {}
            Elevation::Elevated => return Err(Refusal::Elevated),
            Elevation::Unknown => return Err(Refusal::UnknownElevation),
        }
        match self.policy.screen_programs() {
            Some(permitted) if !permitted.contains(&program) => {
                return Err(Refusal::NotAllowedByAdmin);
            }
            Some(_) => {}
            None => {
                let protected = program.key.starts_with("c:\\")
                    && folders.len() > 1
                    && PROTECTED_FOLDERS.contains(&folders[0]);
                if !protected {
                    return Err(Refusal::UnprotectedFolder);
                }
            }
        }
        // Last, because it reads the disk.
        let names = (self.list_folder)(program.folder()).ok_or(Refusal::UnclearPath)?;
        let engine = names
            .iter()
            .any(|name| ENGINE_FILES.iter().any(|e| name.eq_ignore_ascii_case(e)));
        if engine {
            return Err(Refusal::Browser);
        }
        Ok(program)
    }

    /// `before` writes the request to the log first, so that a change that
    /// widens what the helper may do never happens unrecorded.
    fn logged(
        &self,
        audit: &AuditLog,
        tool: &str,
        target: &str,
        before: bool,
        change: impl FnOnce() -> Result<(), ScreenError>,
    ) -> Result<(), ScreenError> {
        if before {
            audit.record(tool, target, Outcome::Requested)?;
        }
        let result = change();
        let outcome = if result.is_ok() {
            Outcome::Done
        } else {
            Outcome::Failed
        };
        let recorded = audit.record(tool, target, outcome);
        result?;
        Ok(recorded?)
    }

    fn load_list(&self) -> Vec<ProgramPath> {
        if !self.data_dir.is_absolute() {
            return Vec::new();
        }
        let _locked = lock_for_reading(&self.data_dir);
        read_list(&self.data_dir)
    }

    fn change_list(
        &self,
        change: impl FnOnce(&mut Vec<ProgramPath>) -> Result<(), ScreenError>,
    ) -> Result<(), ScreenError> {
        if !self.data_dir.is_absolute() {
            return Err(SettingsError::from(io::Error::from(io::ErrorKind::InvalidInput)).into());
        }
        let _locked = lock_for_writing(&self.data_dir).map_err(SettingsError::from)?;
        let mut list = read_list(&self.data_dir);
        change(&mut list)?;
        // A validated path holds no quote and no control character, so doubling
        // the backslashes is all a TOML string needs.
        let entries: String = list
            .iter()
            .map(|program| format!("  \"{}\",\n", program.text.replace('\\', "\\\\")))
            .collect();
        let contents = format!("programs = [\n{entries}]\n");
        replace_file(&self.data_dir, LIST_FILE, &contents).map_err(SettingsError::from)?;
        Ok(())
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProgramList {
    programs: Vec<String>,
}

/// A missing, damaged or untrusted file is an empty list, and so is one with a
/// single entry that is not a plain program path.
fn read_list(data_dir: &Path) -> Vec<ProgramPath> {
    read_contents(&data_dir.join(LIST_FILE), MAX_LIST_BYTES)
        .and_then(|contents| {
            toml::from_str::<ProgramList>(contents.trim_start_matches('\u{feff}')).ok()
        })
        .filter(|list| list.programs.len() <= MAX_PROGRAMS)
        .and_then(|list| {
            list.programs
                .iter()
                .map(|path| ProgramPath::parse(path))
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests;
