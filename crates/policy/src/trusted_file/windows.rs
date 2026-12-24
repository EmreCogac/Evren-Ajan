//! Windows trust rules: SYSTEM, Administrators or TrustedInstaller own every
//! level, and no other account holds an access control entry that allows it to
//! modify, replace or delete the level (or, for the administrator directory and
//! the file, to add or change content).
//!
//! Every level is opened without following a reparse point, so a symbolic link
//! or junction is seen as what it is and refused. Access control lists are read
//! through the `windows-permissions` crate; this crate contains no `unsafe`.
//!
//! The levels are pinned: each handle stays open, without delete sharing, until
//! the file has been read. A held directory cannot be renamed, deleted or
//! replaced by a link, and neither can anything above it, so what was checked
//! is what is read. That is why an ancestor such as `C:\ProgramData` may keep
//! its stock entry that lets users write attributes and add entries: it cannot
//! lose the administrator directory while the handles are held, and a
//! directory that has entries cannot be turned into a reparse point. Where the
//! level is the administrator directory or the file itself, write access to
//! data, attributes or extended attributes is refused outright, because
//! `FSCTL_SET_REPARSE_POINT` needs write data or write attributes access.
//!
//! The check is a conservative scan of the allow entries: deny entries are not
//! used to excuse an allow entry, so a list it cannot prove safe is refused.
//! Effective access (group nesting, deny entries, ownership rights) is not
//! computed.

use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    panic::{self, AssertUnwindSafe},
    path::{Path, PathBuf},
};

use windows_permissions::{
    SecurityDescriptor,
    constants::{AccessRights, AceFlags, AceType, SeObjectType, SecurityInformation},
    wrappers::GetSecurityInfo,
};

use super::{Role, TrustError};

const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
// Open a reparse point itself instead of following it; the attribute check then refuses it.
const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
// Required to open a directory handle.
const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
const READ_CONTROL: u32 = 0x0002_0000;
const FILE_READ_ATTRIBUTES: u32 = 0x80;
const FILE_SHARE_READ: u32 = 1;
const FILE_SHARE_WRITE: u32 = 2;

// File and directory access bits. Bit 0x2 and 0x4 mean "write data" and
// "append data" on a file, "add file" and "add subdirectory" on a directory.
const ADD_OR_WRITE: u32 = 0x2 | 0x4;
// Write extended attributes and write attributes. Together with write data they
// are what setting a reparse point (link or junction) requires.
const WRITE_METADATA: u32 = 0x10 | 0x100;
const DELETE_CHILD: u32 = 0x40;
const DELETE: u32 = 0x0001_0000;
const WRITE_DAC: u32 = 0x0004_0000;
const WRITE_OWNER: u32 = 0x0008_0000;
const GENERIC_ALL: u32 = 0x1000_0000;
const GENERIC_WRITE: u32 = 0x4000_0000;

const REPLACE_OR_REMOVE: u32 = DELETE | WRITE_DAC | WRITE_OWNER | GENERIC_ALL | GENERIC_WRITE;

const RESERVED_DEVICE_NAMES: [&str; 6] = ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"];

const SYSTEM_SID: &str = "S-1-5-18";
const ADMINISTRATORS_SID: &str = "S-1-5-32-544";
const TRUSTED_INSTALLER_SID: &str =
    "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464";

#[derive(Clone)]
pub(super) struct Rules {
    trusted: Vec<String>,
}

impl Rules {
    pub(super) fn machine() -> Self {
        Self {
            trusted: [SYSTEM_SID, ADMINISTRATORS_SID, TRUSTED_INSTALLER_SID]
                .map(str::to_owned)
                .to_vec(),
        }
    }

    fn trusts(&self, sid: &windows_permissions::Sid) -> bool {
        self.trusted.contains(&sid.to_string())
    }
}

/// What a level is, which decides which access entries matter.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// A directory above the administrator directory.
    Ancestor,
    /// The administrator directory and anything below it.
    AdminDirectory,
    File,
}

impl Kind {
    /// Access bits that let an untrusted account change what this level
    /// contains or replace the level itself.
    fn forbidden(self) -> u32 {
        match self {
            Self::Ancestor => DELETE_CHILD | REPLACE_OR_REMOVE,
            Self::AdminDirectory => {
                ADD_OR_WRITE | WRITE_METADATA | DELETE_CHILD | REPLACE_OR_REMOVE
            }
            Self::File => ADD_OR_WRITE | WRITE_METADATA | REPLACE_OR_REMOVE,
        }
    }
}

/// The drive root and the segments of a plain local disk path, such as
/// `C:\ProgramData\evren-ajan\policy.toml`.
///
/// UNC (`\\server\share`), device (`\\.\`, `\\?\`) and drive-relative forms,
/// dot segments, empty segments, alternate data streams, reserved device names
/// and trailing dots or spaces are refused. Only the text is examined.
pub(super) fn split(path: &Path) -> Option<(PathBuf, Vec<String>)> {
    let text = path.to_str()?;
    if !is_plain_disk_path(text) {
        return None;
    }
    let drive = text.chars().next()?.to_ascii_uppercase();
    let segments = text[3..].split(['\\', '/']).map(str::to_owned).collect();
    Some((PathBuf::from(format!("{drive}:\\")), segments))
}

pub(super) fn same_name(left: &str, right: &str) -> bool {
    left.eq_ignore_ascii_case(right)
}

fn is_plain_disk_path(path: &str) -> bool {
    let bytes = path.as_bytes();
    let drive = bytes.len() > 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/');
    drive && path[3..].split(['\\', '/']).all(is_plain_segment)
}

fn is_plain_segment(segment: &str) -> bool {
    if segment.is_empty()
        || segment.ends_with(['.', ' '])
        || segment.contains(|c: char| c.is_control() || ":<>\"|?*".contains(c))
    {
        return false;
    }
    // Windows ignores trailing spaces before the extension, so `CON .txt` is the console.
    let stem = segment
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end_matches(' ');
    !is_device_name(stem)
}

fn is_device_name(stem: &str) -> bool {
    if RESERVED_DEVICE_NAMES
        .iter()
        .any(|name| stem.eq_ignore_ascii_case(name))
    {
        return true;
    }
    // COM0..COM9, LPT0..LPT9 and the superscript digit forms COM¹ COM² COM³.
    // Compare as characters, never by byte offset: a name may hold any Unicode.
    let mut characters = stem.chars();
    let prefix: String = characters.by_ref().take(3).collect();
    let (Some(last), None) = (characters.next(), characters.next()) else {
        return false;
    };
    (prefix.eq_ignore_ascii_case("COM") || prefix.eq_ignore_ascii_case("LPT"))
        && (last.is_ascii_digit() || matches!(last, '¹' | '²' | '³'))
}

/// The handles of a checked chain, held open so that nothing on the way can be
/// renamed, deleted or replaced while the file is read.
struct Pinned {
    _directories: Vec<File>,
    file: File,
    length: u64,
}

/// Check every level top-down and keep each handle open. Directory handles
/// share read and write but not delete, and the file handle shares read only.
fn pin_chain(rules: &Rules, levels: &[(PathBuf, Role)]) -> Result<Pinned, TrustError> {
    let Some(((file_path, _), directories)) = levels.split_last() else {
        return Err(TrustError::Untrusted);
    };
    let mut pinned = Vec::with_capacity(directories.len());
    for (path, role) in directories {
        let kind = match role {
            Role::Ancestor => Kind::Ancestor,
            Role::Admin => Kind::AdminDirectory,
        };
        let handle = open_level(path, false)?;
        check_level(rules, path, &handle, kind)?;
        pinned.push(handle);
    }

    let file = open_level(file_path, true)?;
    let length = check_level(rules, file_path, &file, Kind::File)?.len();
    Ok(Pinned {
        _directories: pinned,
        file,
        length,
    })
}

/// Check every level top-down, then read the file from the handle that was checked.
pub(super) fn read_chain(
    rules: &Rules,
    levels: &[(PathBuf, Role)],
    limit: u64,
) -> Result<Vec<u8>, TrustError> {
    let mut pinned = pin_chain(rules, levels)?;
    if pinned.length > limit {
        return Err(TrustError::Unreadable);
    }
    let mut contents = Vec::new();
    (&mut pinned.file)
        .take(limit + 1)
        .read_to_end(&mut contents)
        .map_err(classify)?;
    if contents.len() as u64 > limit {
        return Err(TrustError::Unreadable);
    }
    Ok(contents)
}

fn open_level(path: &Path, file: bool) -> Result<File, TrustError> {
    let mut options = OpenOptions::new();
    if file {
        // Deny other writers and deleters while the file is read.
        options.read(true).share_mode(FILE_SHARE_READ);
    } else {
        // Delete sharing is left out on purpose: it is what pins the directory.
        options
            .access_mode(READ_CONTROL | FILE_READ_ATTRIBUTES)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE);
    }
    options
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)
        .map_err(classify)
}

fn check_level(
    rules: &Rules,
    path: &Path,
    handle: &File,
    kind: Kind,
) -> Result<fs::Metadata, TrustError> {
    let expect_file = kind == Kind::File;
    let metadata = handle.metadata().map_err(classify)?;
    let attributes = metadata.file_attributes();
    if attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 || !has_local_canonical_path(path) {
        return Err(TrustError::Untrusted);
    }
    let is_directory = attributes & FILE_ATTRIBUTE_DIRECTORY != 0;
    // Access control is judged first, so a foreign object is never reported as merely odd.
    check_access(rules, handle, kind)?;
    if is_directory == expect_file {
        return Err(TrustError::Unreadable);
    }
    Ok(metadata)
}

fn check_access(rules: &Rules, handle: &File, kind: Kind) -> Result<(), TrustError> {
    let descriptor = GetSecurityInfo(
        handle,
        SeObjectType::SE_FILE_OBJECT,
        SecurityInformation::Owner | SecurityInformation::Dacl,
    )
    .map_err(|_| TrustError::Unreadable)?;
    // The crate panics on an access entry type it does not know. Treat that as untrusted.
    let trusted = panic::catch_unwind(AssertUnwindSafe(|| {
        descriptor_is_trusted(&descriptor, kind, rules)
    }));
    if trusted.unwrap_or(false) {
        Ok(())
    } else {
        Err(TrustError::Untrusted)
    }
}

fn descriptor_is_trusted(descriptor: &SecurityDescriptor, kind: Kind, rules: &Rules) -> bool {
    if !descriptor.owner().is_some_and(|owner| rules.trusts(owner)) {
        return false;
    }
    // A missing list grants everyone full access.
    let Some(acl) = descriptor.dacl() else {
        return false;
    };
    let forbidden = kind.forbidden();
    (0..).map_while(|index| acl.get_ace(index)).all(|ace| {
        let allows = matches!(
            ace.ace_type(),
            AceType::ACCESS_ALLOWED_ACE_TYPE
                | AceType::ACCESS_ALLOWED_CALLBACK_ACE_TYPE
                | AceType::ACCESS_ALLOWED_OBJECT_ACE_TYPE
                | AceType::ACCESS_ALLOWED_CALLBACK_OBJECT_ACE_TYPE
        );
        // An inherit-only entry applies to children, not to this object.
        if !allows || ace.flags().contains(AceFlags::InheritOnly) {
            return true;
        }
        let grants: AccessRights = ace.mask();
        grants.bits() & forbidden == 0 || ace.sid().is_some_and(|sid| rules.trusts(sid))
    })
}

fn classify(error: io::Error) -> TrustError {
    match error.kind() {
        io::ErrorKind::NotFound => TrustError::Missing,
        _ => TrustError::Unreadable,
    }
}

/// The path must already be the real location: no link, junction, short name
/// or mapped network drive on the way. The canonical form of a network
/// location is `\\?\UNC\...`, which never matches a plain `X:\` path.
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
pub(super) mod tests {
    use super::*;
    use crate::trusted_file::{Trust, tests::Fixture};
    use std::process::Command;
    use windows_permissions::{LocalBox, Sid};

    pub(crate) fn prepare_dir(_path: &Path) {}

    pub(crate) fn prepare_file(_path: &Path) {}

    /// Whoever already owns or may use the fixture's parent stands in for an
    /// administrator: its owner and every account its list names, which can be
    /// several for a user profile. The case under test is what is added on top.
    pub(crate) fn rules_for(base: &Path) -> Rules {
        let handle = open_level(base, false).unwrap();
        let descriptor = GetSecurityInfo(
            &handle,
            SeObjectType::SE_FILE_OBJECT,
            SecurityInformation::Owner | SecurityInformation::Dacl,
        )
        .unwrap();
        let mut rules = Rules::machine();
        rules.trusted.push(descriptor.owner().unwrap().to_string());
        let acl = descriptor.dacl().unwrap();
        rules.trusted.extend(
            (0..)
                .map_while(|index| acl.get_ace(index))
                .filter_map(|ace| ace.sid().map(|sid| sid.to_string())),
        );
        rules
    }

    /// The built-in administrator accounts only, unless the fixture's owner is
    /// one of them (an elevated test run), when the case cannot be arranged.
    pub(crate) fn foreign_rules(base: &Path) -> Option<Rules> {
        let rules = Rules::machine();
        let handle = open_level(base, false).unwrap();
        let descriptor = GetSecurityInfo(
            &handle,
            SeObjectType::SE_FILE_OBJECT,
            SecurityInformation::Owner,
        )
        .unwrap();
        let owner = descriptor.owner().unwrap().to_string();
        (!rules.trusted.contains(&owner)).then_some(rules)
    }

    pub(crate) fn cleanup(base: &Path) {
        // Remove junctions first; the contents of their targets must stay.
        if let Ok(entries) = fs::read_dir(base) {
            for entry in entries.flatten() {
                let is_link = entry
                    .metadata()
                    .is_ok_and(|m| m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0);
                if is_link {
                    let _ = fs::remove_dir(entry.path());
                }
            }
        }
        let _ = fs::remove_dir_all(base);
    }

    fn sddl(text: &str) -> LocalBox<SecurityDescriptor> {
        text.parse().unwrap()
    }

    fn trusted(text: &str, kind: Kind) -> bool {
        descriptor_is_trusted(&sddl(text), kind, &Rules::machine())
    }

    #[test]
    fn administrator_only_lists_are_trusted() {
        for kind in [Kind::Ancestor, Kind::AdminDirectory, Kind::File] {
            assert!(trusted("O:BAD:PAI(A;;FA;;;BA)(A;;FA;;;SY)", kind));
            assert!(trusted(
                "O:SYD:(A;;FA;;;S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464)",
                kind
            ));
            // Read and run for everyone, full control for administrators.
            assert!(trusted(
                "O:BAD:(A;;FA;;;BA)(A;;FRFX;;;BU)(A;;FR;;;WD)",
                kind
            ));
        }
    }

    #[test]
    fn foreign_owner_or_missing_list_is_untrusted() {
        for kind in [Kind::Ancestor, Kind::AdminDirectory, Kind::File] {
            assert!(!trusted("O:BUD:(A;;FA;;;BA)", kind));
            assert!(!trusted("O:WDD:(A;;FA;;;BA)", kind));
            assert!(!trusted("D:(A;;FA;;;BA)", kind));
            // No discretionary list at all means full access for everyone.
            assert!(!trusted("O:BA", kind));
        }
    }

    #[test]
    fn write_delete_and_permission_changes_by_others_are_untrusted() {
        // (entry, fine on an ancestor, fine in the administrator directory, fine on the file)
        for (entry, ancestor, admin_directory, file) in [
            ("(A;;FW;;;BU)", true, false, false),
            ("(A;;FW;;;S-1-3-0)", true, false, false),
            ("(A;;0x2;;;BU)", true, false, false),
            ("(A;;0x4;;;WD)", true, false, false),
            // Write attributes (0x100) and write extended attributes (0x10) let an
            // account set a reparse point on an empty directory or a file.
            ("(A;;0x100;;;BU)", true, false, false),
            ("(A;;0x10;;;BU)", true, false, false),
            ("(A;;0x110;;;WD)", true, false, false),
            ("(A;;0x1;;;BU)(A;;0x80;;;BU)", true, true, true),
            // 0x40 is "run" on a file and "delete child" on a directory.
            ("(A;;0x40;;;BU)", false, false, true),
            ("(A;;FA;;;AU)", false, false, false),
            ("(A;;GW;;;WD)", false, false, false),
            ("(A;;GA;;;WD)", false, false, false),
            ("(A;;SD;;;BU)", false, false, false),
            ("(A;;WD;;;BU)", false, false, false),
            ("(A;;WO;;;BU)", false, false, false),
            ("(A;;FA;;;S-1-5-21-1-2-3-1001)", false, false, false),
        ] {
            let text = format!("O:BAD:(A;;FA;;;BA){entry}");
            assert_eq!(trusted(&text, Kind::Ancestor), ancestor, "{entry}");
            assert_eq!(
                trusted(&text, Kind::AdminDirectory),
                admin_directory,
                "{entry}"
            );
            assert_eq!(trusted(&text, Kind::File), file, "{entry}");
        }
    }

    #[test]
    fn inherit_only_and_deny_entries_do_not_change_the_verdict() {
        for kind in [Kind::Ancestor, Kind::AdminDirectory, Kind::File] {
            assert!(trusted("O:BAD:(A;;FA;;;BA)(A;OICIIO;FA;;;BU)", kind));
            // A deny entry on its own grants nothing.
            assert!(trusted("O:BAD:(A;;FA;;;BA)(D;;FW;;;BU)", kind));
        }
        // A deny entry is never used to excuse an allow entry.
        assert!(!trusted(
            "O:BAD:(D;;FW;;;BU)(A;;FW;;;BU)(A;;FA;;;BA)",
            Kind::File
        ));
    }

    #[test]
    fn program_data_style_ancestor_may_let_users_create_but_not_replace() {
        // Users may add files and folders directly in the folder, as in C:\ProgramData.
        let list = "O:SYD:PAI(A;OICIIO;GA;;;CO)(A;;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;0x1200a9;;;BU)(A;CI;0x6;;;BU)";
        assert!(trusted(list, Kind::Ancestor));
        assert!(!trusted(list, Kind::AdminDirectory));
    }

    #[test]
    fn the_stock_program_data_list_with_user_write_entries_is_a_trusted_ancestor_only() {
        // `icacls C:\ProgramData` on a stock Windows 11: Users hold (WD,AD,WEA,WA)
        // on the folder itself. Refusing that would lock out every default install.
        let stock = "O:SYD:PAI(A;OICIIO;GA;;;CO)(A;;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;0x1200a9;;;BU)(A;CI;0x116;;;BU)";
        assert!(trusted(stock, Kind::Ancestor));
        assert!(!trusted(stock, Kind::AdminDirectory));
        assert!(!trusted(stock, Kind::File));
    }

    #[test]
    fn explicit_attribute_changing_access_is_refused_on_the_directory_and_the_file() {
        for entry in [
            "(A;;0x100;;;BU)",
            "(A;;0x10;;;BU)",
            "(A;;0x100;;;WD)",
            "(A;;0x120116;;;AU)",
            "(A;;FW;;;S-1-5-21-1-2-3-1001)",
            "(A;;GW;;;BU)",
        ] {
            let text = format!("O:BAD:(A;;FA;;;BA){entry}");
            assert!(!trusted(&text, Kind::AdminDirectory), "{entry}");
            assert!(!trusted(&text, Kind::File), "{entry}");
        }
        // The same entry, trusted accounts only, stays fine.
        assert!(trusted("O:BAD:(A;;0x100;;;BA)(A;;FA;;;SY)", Kind::File));
        assert!(trusted(
            "O:BAD:(A;;0x100;;;BA)(A;;FA;;;SY)",
            Kind::AdminDirectory
        ));
        // Inherit-only entries apply to children, not to the level itself.
        assert!(trusted(
            "O:BAD:(A;;FA;;;BA)(A;OICIIO;0x100;;;BU)",
            Kind::AdminDirectory
        ));
    }

    #[test]
    fn plain_windows_disk_paths_are_accepted() {
        for path in [
            r"C:\ProgramData\evren-ajan\ca.pem",
            "c:/ProgramData/evren-ajan/ca.pem",
            r"D:\a",
            r"C:\dir.with.dots\corp ca.crt",
            r"C:\communicate\console.pem",
            r"C:\comfort\lptx.pem",
            r"C:\dir\COM10.pem",
            // Four-byte Unicode names must not break slicing.
            "C:\\dir\\\u{1F600}",
            "C:\\dir\\\u{1F600}\u{1F600}.pem",
            "C:\\dir\\COM\u{1F600}",
            "C:\\dir\\\u{00E7}a.pem",
        ] {
            assert!(is_plain_disk_path(path), "{path}");
            assert!(split(Path::new(path)).is_some(), "{path}");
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
            r"C:\dir\com0.pem",
            r"C:\dir\lpt9.txt",
            r"C:\dir\LPT0",
            r"C:\dir\CONIN$",
            r"C:\dir\conout$.txt",
            r"C:\dir\CON .txt",
            r"C:\dir\NUL  ",
            "C:\\dir\\COM\u{00B9}",
            "C:\\dir\\lpt\u{00B2}.pem",
            "C:\\dir\\COM\u{00B3}.txt",
            "C:\\dir\\ca\u{0}.pem",
        ] {
            assert!(!is_plain_disk_path(path), "{path}");
            assert!(split(Path::new(path)).is_none(), "{path}");
        }
    }

    #[test]
    fn machine_trust_accepts_no_network_or_device_text() {
        let trust = Trust::machine();
        for path in [
            r"\\server\share\evren-ajan\ca.pem",
            r"\\.\C:\ProgramData\evren-ajan\ca.pem",
            r"\\?\C:\ProgramData\evren-ajan\ca.pem",
            r"D:\ProgramData\evren-ajan\ca.pem",
            r"C:\ProgramData\evren-ajan\..\ca.pem",
            r"C:\ProgramData\other\ca.pem",
        ] {
            assert_eq!(trust.locate(Path::new(path)), None, "{path}");
            assert_eq!(
                trust.read(Path::new(path), 16),
                Err(TrustError::Untrusted),
                "{path}"
            );
        }
        assert_eq!(trust.locate(Path::new(r"C:\ProgramData\evren-ajan")), None);
        assert!(
            trust
                .locate(Path::new(r"c:/programdata/Evren-Ajan/Sub/ca.pem"))
                .is_some_and(|found| found == Path::new(r"C:\ProgramData\evren-ajan\Sub\ca.pem"))
        );
    }

    fn icacls(path: &Path, arguments: &[&str]) -> bool {
        Command::new("icacls")
            .arg(path)
            .args(arguments)
            .output()
            .is_ok_and(|out| out.status.success())
    }

    #[test]
    fn the_account_that_made_the_fixture_is_not_an_administrator_by_default() {
        let fixture = Fixture::new("owner");
        let file = fixture.write("ca.pem", b"data");
        let machine = Trust::new(
            &fixture.admin(),
            split(&fixture.base).unwrap().1.len(),
            Rules::machine(),
        )
        .unwrap();
        let handle = open_level(&file, true).unwrap();
        let descriptor = GetSecurityInfo(
            &handle,
            SeObjectType::SE_FILE_OBJECT,
            SecurityInformation::Owner,
        )
        .unwrap();
        let owner = descriptor.owner().unwrap().to_string();
        drop(handle);
        // An elevated process owns files as Administrators, which is trusted.
        if ![SYSTEM_SID, ADMINISTRATORS_SID, TRUSTED_INSTALLER_SID].contains(&owner.as_str()) {
            assert_eq!(machine.read(&file, 16), Err(TrustError::Untrusted));
        }
        assert_eq!(fixture.trust.read(&file, 16).unwrap(), b"data");
    }

    #[test]
    fn extra_write_access_for_everyone_is_untrusted_at_every_level() {
        let fixture = Fixture::new("everyone");
        let file = fixture.write("ca.pem", b"data");
        let sub = fixture.admin().join("sub");
        fs::create_dir(&sub).unwrap();
        let nested = sub.join("ca.pem");
        fs::write(&nested, b"data").unwrap();
        assert_eq!(fixture.trust.read(&file, 16).unwrap(), b"data");
        assert_eq!(fixture.trust.read(&nested, 16).unwrap(), b"data");

        // On the file, on the administrator directory, on a directory below it,
        // and (delete-child) on an ancestor.
        let admin = fixture.admin();
        let cases: [(&Path, &str, &Path); 4] = [
            (&file, "(W)", &file),
            (&admin, "(AD)", &file),
            (&sub, "(AD)", &nested),
            (&fixture.base, "(DC)", &file),
        ];
        for (target, right, read) in cases {
            assert!(icacls(target, &["/grant", &format!("*S-1-1-0:{right}")]));
            assert_eq!(
                fixture.trust.read(read, 16),
                Err(TrustError::Untrusted),
                "{} {right}",
                target.display()
            );
            assert!(icacls(target, &["/remove:g", "*S-1-1-0"]));
            assert_eq!(fixture.trust.read(read, 16).unwrap(), b"data");
        }
        // Adding entries directly in an ancestor does not matter, replacing does.
        assert!(icacls(&fixture.base, &["/grant", "*S-1-1-0:(AD)"]));
        assert_eq!(fixture.trust.read(&file, 16).unwrap(), b"data");
        assert!(icacls(&fixture.base, &["/remove:g", "*S-1-1-0"]));
    }

    #[test]
    fn junctions_on_the_way_and_as_the_administrator_directory_are_refused() {
        let fixture = Fixture::new("junction");
        fs::create_dir(fixture.admin().join("real")).unwrap();
        fs::write(fixture.admin().join("real").join("ca.pem"), b"data").unwrap();
        let link = fixture.admin().join("link");
        let made = |link: &Path, target: &Path| {
            Command::new("cmd")
                .args(["/C", "mklink", "/J"])
                .arg(link)
                .arg(target)
                .output()
                .is_ok_and(|out| out.status.success())
        };
        assert!(
            made(&link, &fixture.admin().join("real")),
            "mklink /J failed"
        );
        assert_eq!(
            fixture
                .trust
                .read(&fixture.admin().join("real").join("ca.pem"), 16)
                .unwrap(),
            b"data"
        );
        assert_eq!(
            fixture.trust.read(&link.join("ca.pem"), 16),
            Err(TrustError::Untrusted)
        );

        // The administrator directory itself replaced by a junction.
        let admin_link = fixture.base.join("admin-link");
        assert!(made(&admin_link, &fixture.admin()), "mklink /J failed");
        let anchor = split(&fixture.base).unwrap().1.len();
        let linked = Trust::new(&admin_link, anchor, rules_for(&fixture.base)).unwrap();
        fs::write(fixture.admin().join("ca.pem"), b"data").unwrap();
        assert_eq!(
            linked.read(&admin_link.join("ca.pem"), 16),
            Err(TrustError::Untrusted)
        );
    }

    #[test]
    fn a_checked_chain_cannot_be_renamed_deleted_or_rewritten_while_it_is_held() {
        let fixture = Fixture::new("pinned");
        let file = fixture.write("ca.pem", b"data");
        let sub = fixture.admin().join("sub");
        fs::create_dir(&sub).unwrap();
        let nested = sub.join("ca.pem");
        fs::write(&nested, b"data").unwrap();
        let anchor = split(&fixture.base).unwrap().1.len();

        for (target, shape) in [(&file, "file"), (&nested, "nested file")] {
            let (root, segments) = split(target).unwrap();
            let levels: Vec<(PathBuf, Role)> = (anchor..=segments.len())
                .map(|depth| {
                    let role = if depth < split(&fixture.admin()).unwrap().1.len() {
                        Role::Ancestor
                    } else {
                        Role::Admin
                    };
                    (
                        segments[..depth]
                            .iter()
                            .fold(root.clone(), |path, segment| path.join(segment)),
                        role,
                    )
                })
                .collect();
            let held = pin_chain(&rules_for(&fixture.base), &levels).unwrap();

            // Every swap an attacker would need: move a level away and put a
            // junction in its place, or remove or rewrite the file.
            let elsewhere = fixture.base.join("elsewhere");
            for level in levels.iter().map(|(path, _)| path) {
                assert!(fs::rename(level, &elsewhere).is_err(), "{shape} rename");
            }
            assert!(fs::remove_file(target).is_err(), "{shape} delete");
            assert!(
                OpenOptions::new().write(true).open(target).is_err(),
                "{shape} write"
            );
            assert!(fs::remove_dir(fixture.admin().join("sub")).is_err());
            assert!(!elsewhere.exists());
            drop(held);
        }
        // Nothing stays locked once the read is over.
        let moved = fixture.base.join("admin-moved");
        fs::rename(fixture.admin(), &moved).unwrap();
        fs::rename(&moved, fixture.admin()).unwrap();
        assert_eq!(fixture.trust.read(&file, 16).unwrap(), b"data");
        fs::remove_file(&file).unwrap();
    }

    #[test]
    fn short_names_are_refused_when_the_system_has_them() {
        let (Ok(short), Ok(long)) = (
            fs::canonicalize(r"C:\PROGRA~1"),
            fs::canonicalize(r"C:\Program Files"),
        ) else {
            return;
        };
        if short != long {
            return;
        }
        let rules = Rules::machine();
        let levels = [(PathBuf::from(r"C:\PROGRA~1"), Role::Ancestor)];
        let handle = open_level(&levels[0].0, false).unwrap();
        assert_eq!(
            check_level(&rules, &levels[0].0, &handle, Kind::Ancestor).err(),
            Some(TrustError::Untrusted)
        );
    }

    #[test]
    fn a_symbolic_link_in_place_of_the_file_is_refused() {
        let fixture = Fixture::new("symlink");
        let real = fixture.write("real.pem", b"data");
        let link = fixture.admin().join("link.pem");
        // Creating a link needs a privilege that ordinary accounts may lack.
        if std::os::windows::fs::symlink_file(&real, &link).is_err() {
            return;
        }
        assert_eq!(fixture.trust.read(&real, 16).unwrap(), b"data");
        assert_eq!(fixture.trust.read(&link, 16), Err(TrustError::Untrusted));
    }

    #[test]
    #[ignore = "inspects the real C:\\ and C:\\ProgramData access lists; run by hand"]
    fn the_real_machine_ancestors_are_trusted_and_not_closed_for_the_directory() {
        let rules = Rules::machine();
        for path in [r"C:\", r"C:\ProgramData"] {
            let handle = open_level(Path::new(path), false).unwrap();
            assert_eq!(
                check_level(&rules, Path::new(path), &handle, Kind::Ancestor).err(),
                None,
                "{path}"
            );
            // As the administrator directory, the default lists would be too open.
            let strict = check_access(&rules, &handle, Kind::AdminDirectory);
            eprintln!("{path} as administrator directory: {strict:?}");
        }
    }

    #[test]
    fn sid_strings_of_the_trusted_accounts_are_well_formed() {
        for text in [SYSTEM_SID, ADMINISTRATORS_SID, TRUSTED_INSTALLER_SID] {
            let sid: LocalBox<Sid> = text.parse().unwrap();
            assert_eq!(sid.to_string(), text);
        }
    }
}
