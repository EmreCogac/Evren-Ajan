//! Read files that only an administrator may control.
//!
//! The machine-wide `policy.toml` and the extra root certificate are trust
//! anchors: whoever can replace them decides which proxy and which roots the
//! client uses. A fixed path is therefore not enough. Before any byte is read,
//! every directory from a trusted root down to the file is checked, from the top:
//!
//! * it is a real directory or file, never a symbolic link, junction or other
//!   reparse point;
//! * it is owned by an administrator (root, or SYSTEM / Administrators /
//!   TrustedInstaller on Windows);
//! * no one else may modify, replace, delete or rename it, or the entry that
//!   lies below it.
//!
//! Only paths inside the one administrator directory are ever opened. That
//! keeps network shares, mapped drives and device names out of reach by
//! construction: nothing outside the fixed machine location is touched.
//!
//! Limits that cannot be checked from here: POSIX mounts of foreign or network
//! file systems that report a local owner, other Windows trustees with
//! administrator-like power that are not in the fixed list (they are refused),
//! and a process that runs as an administrator itself.

#![cfg_attr(not(any(windows, target_os = "linux", test)), allow(dead_code))]

use std::path::{Path, PathBuf};

#[cfg(unix)]
mod unix;
#[cfg(unix)]
use unix as platform;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as platform;

#[cfg(not(any(unix, windows)))]
compile_error!("evren-policy supports Windows and Unix only");

#[cfg(windows)]
const MACHINE_ADMIN_DIR: &str = r"C:\ProgramData\evren-ajan";
#[cfg(target_os = "linux")]
const MACHINE_ADMIN_DIR: &str = "/etc/evren-ajan";

const POLICY_FILE_NAME: &str = "policy.toml";

/// Why a trusted file could not be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TrustError {
    /// Every checked level is trusted and the next one does not exist.
    Missing,
    /// A link, a foreign owner, or write access for someone else.
    Untrusted,
    /// Anything else: wrong type, too large, access denied, I/O failure.
    Unreadable,
}

/// How much write power matters at one level of the path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Role {
    /// A directory above the administrator directory. It may let others add
    /// entries, but not replace or remove the one on the way down.
    Ancestor,
    /// The administrator directory and everything inside it.
    Admin,
}

/// The trusted location, and what counts as an administrator on this platform.
#[derive(Clone)]
pub(crate) struct Trust {
    root: PathBuf,
    /// Segments from `root` down to the administrator directory.
    admin: Vec<String>,
    /// How many leading segments belong to the trusted anchor. Levels above it
    /// (and the root) are taken as given; the anchor itself is still checked.
    anchor_depth: usize,
    rules: platform::Rules,
}

impl Trust {
    /// The fixed machine-wide location. The trusted anchor is the file system root.
    #[cfg(any(windows, target_os = "linux"))]
    pub(crate) fn machine() -> Self {
        Self::new(Path::new(MACHINE_ADMIN_DIR), 0, platform::Rules::machine())
            .expect("the machine administrator directory is a plain absolute path")
    }

    fn new(admin_dir: &Path, anchor_depth: usize, rules: platform::Rules) -> Option<Self> {
        let (root, admin) = platform::split(admin_dir)?;
        (anchor_depth <= admin.len()).then_some(Self {
            root,
            admin,
            anchor_depth,
            rules,
        })
    }

    pub(crate) fn policy_path(&self) -> PathBuf {
        self.join(&self.admin).join(POLICY_FILE_NAME)
    }

    /// The path in the spelling that will be opened, if the text is a plain
    /// absolute path strictly inside the administrator directory. Nothing is
    /// touched on disk.
    pub(crate) fn locate(&self, path: &Path) -> Option<PathBuf> {
        let (root, segments) = platform::split(path)?;
        let inside = root == self.root
            && segments.len() > self.admin.len()
            && self
                .admin
                .iter()
                .zip(&segments)
                .all(|(admin, given)| platform::same_name(admin, given));
        inside.then(|| {
            let mut resolved = self.admin.clone();
            resolved.extend(segments[self.admin.len()..].iter().cloned());
            self.join(&resolved)
        })
    }

    /// Read at most `limit` bytes from a regular file that `path` names.
    /// The path is vetted by [`Trust::locate`] and checked level by level.
    pub(crate) fn read(&self, path: &Path, limit: u64) -> Result<Vec<u8>, TrustError> {
        let (root, segments) = platform::split(path).ok_or(TrustError::Untrusted)?;
        let inside = root == self.root
            && segments.len() >= self.admin.len()
            && segments.len() >= self.anchor_depth
            && self
                .admin
                .iter()
                .zip(&segments)
                .all(|(admin, given)| platform::same_name(admin, given));
        if !inside {
            return Err(TrustError::Untrusted);
        }

        let levels: Vec<(PathBuf, Role)> = (self.anchor_depth..=segments.len())
            .map(|depth| {
                let role = if depth < self.admin.len() {
                    Role::Ancestor
                } else {
                    Role::Admin
                };
                (self.join(&segments[..depth]), role)
            })
            .collect();
        platform::read_chain(&self.rules, &levels, limit)
    }

    fn join(&self, segments: &[String]) -> PathBuf {
        segments
            .iter()
            .fold(self.root.clone(), |path, segment| path.join(segment))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use std::fs;

    /// A throwaway administrator location below the system temp directory. On
    /// Unix the current user stands in for root; on Windows the owner of the
    /// fixture stands in for an administrator.
    pub(crate) struct Fixture {
        pub(crate) base: PathBuf,
        pub(crate) trust: Trust,
    }

    impl Fixture {
        pub(crate) fn new(name: &str) -> Self {
            use std::sync::atomic::{AtomicUsize, Ordering};
            static NEXT: AtomicUsize = AtomicUsize::new(0);

            let real = fs::canonicalize(std::env::temp_dir()).unwrap();
            let real = real.to_string_lossy();
            let real = real.strip_prefix(r"\\?\").unwrap_or(&real).to_owned();
            let base = PathBuf::from(real).join(format!(
                "evren-trust-{name}-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            let admin = base.join("admin");
            fs::create_dir_all(&admin).unwrap();
            platform::tests::prepare_dir(&base);
            platform::tests::prepare_dir(&admin);

            let anchor_depth = platform::split(&base).unwrap().1.len();
            let rules = platform::tests::rules_for(&base);
            let trust = Trust::new(&admin, anchor_depth, rules).unwrap();
            Self { base, trust }
        }

        /// A fixture whose owner is not trusted, to show that files created by
        /// someone else are refused. `None` where that cannot be arranged (for
        /// example when the tests run as an administrator).
        pub(crate) fn foreign_owner(name: &str) -> Option<Self> {
            let mut fixture = Self::new(name);
            let rules = platform::tests::foreign_rules(&fixture.base)?;
            fixture.trust = Trust::new(&fixture.admin(), fixture.trust.anchor_depth, rules)?;
            Some(fixture)
        }

        pub(crate) fn admin(&self) -> PathBuf {
            self.base.join("admin")
        }

        pub(crate) fn write(&self, name: &str, contents: &[u8]) -> PathBuf {
            let path = self.admin().join(name);
            fs::write(&path, contents).unwrap();
            platform::tests::prepare_file(&path);
            path
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            platform::tests::cleanup(&self.base);
        }
    }

    #[test]
    fn a_trusted_regular_file_is_read() {
        let fixture = Fixture::new("read");
        let file = fixture.write("ca.pem", b"data");
        assert_eq!(fixture.trust.read(&file, 16).unwrap(), b"data");
        assert_eq!(fixture.trust.locate(&file), Some(file.clone()));
    }

    #[test]
    fn size_limit_missing_files_and_directories_are_refused() {
        let fixture = Fixture::new("limits");
        let file = fixture.write("ca.pem", b"data");
        assert_eq!(fixture.trust.read(&file, 3), Err(TrustError::Unreadable));
        assert_eq!(fixture.trust.read(&file, 4).unwrap(), b"data");

        let missing = fixture.admin().join("absent.pem");
        assert_eq!(fixture.trust.read(&missing, 16), Err(TrustError::Missing));
        let deeper = fixture.admin().join("nodir").join("absent.pem");
        assert_eq!(fixture.trust.read(&deeper, 16), Err(TrustError::Missing));

        assert_eq!(
            fixture.trust.read(&fixture.admin(), 16),
            Err(TrustError::Unreadable)
        );
    }

    #[test]
    fn paths_outside_the_administrator_directory_are_never_opened() {
        let fixture = Fixture::new("outside");
        let outside = fixture.base.join("outside.pem");
        fs::write(&outside, b"data").unwrap();
        platform::tests::prepare_file(&outside);

        assert_eq!(fixture.trust.locate(&outside), None);
        assert_eq!(fixture.trust.read(&outside, 16), Err(TrustError::Untrusted));
        assert_eq!(fixture.trust.locate(&fixture.admin()), None);
        assert_eq!(fixture.trust.locate(Path::new("ca.pem")), None);
        let parent = fixture.admin().join("..").join("outside.pem");
        assert_eq!(fixture.trust.locate(&parent), None);
        assert_eq!(fixture.trust.read(&parent, 16), Err(TrustError::Untrusted));
    }

    #[test]
    fn machine_location_is_a_plain_path_with_a_policy_file() {
        #[cfg(any(windows, target_os = "linux"))]
        {
            let trust = Trust::machine();
            let policy = trust.policy_path();
            assert_eq!(policy.file_name().unwrap(), POLICY_FILE_NAME);
            assert_eq!(
                trust.locate(&policy.with_file_name("ca.pem")),
                Some(policy.with_file_name("ca.pem"))
            );
            assert_eq!(trust.locate(&policy), Some(policy.clone()));
        }
    }
}
