//! Resolve the user's mode preference against the machine-wide policy.
//!
//! The administrator can permit Open Mode with `mode = "open"`. It still
//! requires the user's explicit preference. `locked = true` enforces Secure
//! Mode regardless of either mode setting. Both fields are optional.

#[cfg(any(target_os = "windows", target_os = "linux", test))]
use std::{fs, io, path::Path};

use serde::Deserialize;
use thiserror::Error;

// These locations must not depend on the caller's environment or working directory.
#[cfg(target_os = "windows")]
const ADMIN_POLICY_PATH: &str = r"C:\ProgramData\evren-ajan\policy.toml";
#[cfg(target_os = "linux")]
const ADMIN_POLICY_PATH: &str = "/etc/evren-ajan/policy.toml";

/// A configured or requested operating mode.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    #[default]
    Secure,
    Open,
}

/// A machine-wide policy issue. The resolved configuration stays locked in Secure Mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum AdminPolicyError {
    #[error("Yönetici ayarları okunamadı. Güvenli Mod kilitli. BT birimine bildir.")]
    Unreadable,
    #[error("Yönetici ayarlarının biçimi geçersiz. Güvenli Mod kilitli. BT birimine bildir.")]
    Invalid,
}

/// The effective mode and the state of the administrator lock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PolicyConfig {
    mode: Mode,
    locked: bool,
    admin_error: Option<AdminPolicyError>,
}

impl PolicyConfig {
    /// Load the machine-wide policy. Pass `None` when the user has no preference.
    pub fn load(requested_mode: Option<Mode>) -> Self {
        #[cfg(any(target_os = "windows", target_os = "linux"))]
        let admin = load_admin_policy(Path::new(ADMIN_POLICY_PATH));
        #[cfg(not(any(target_os = "windows", target_os = "linux")))]
        let admin = Ok(None);

        Self::resolve(requested_mode, admin)
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn is_locked(&self) -> bool {
        self.locked
    }

    pub fn admin_error(&self) -> Option<AdminPolicyError> {
        self.admin_error
    }

    fn resolve(
        requested_mode: Option<Mode>,
        admin: Result<Option<AdminPolicy>, AdminPolicyError>,
    ) -> Self {
        let admin = match admin {
            Ok(policy) => policy.unwrap_or_default(),
            Err(error) => {
                return Self {
                    mode: Mode::Secure,
                    locked: true,
                    admin_error: Some(error),
                };
            }
        };

        let mode = if !admin.locked && admin.mode == Mode::Open {
            requested_mode.unwrap_or_default()
        } else {
            Mode::Secure
        };

        Self {
            mode,
            locked: admin.locked,
            admin_error: None,
        }
    }
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct AdminPolicy {
    mode: Mode,
    locked: bool,
}

#[cfg(any(target_os = "windows", target_os = "linux", test))]
fn load_admin_policy(path: &Path) -> Result<Option<AdminPolicy>, AdminPolicyError> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_file() => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        _ => return Err(AdminPolicyError::Unreadable),
    }

    let contents = fs::read_to_string(path).map_err(|error| match error.kind() {
        io::ErrorKind::InvalidData => AdminPolicyError::Invalid,
        _ => AdminPolicyError::Unreadable,
    })?;
    parse_admin_policy(&contents).map(Some)
}

#[cfg(any(target_os = "windows", target_os = "linux", test))]
fn parse_admin_policy(contents: &str) -> Result<AdminPolicy, AdminPolicyError> {
    toml::from_str(contents).map_err(|_| AdminPolicyError::Invalid)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resolve(request: Option<Mode>, policy: &str) -> PolicyConfig {
        PolicyConfig::resolve(request, parse_admin_policy(policy).map(Some))
    }

    #[test]
    fn missing_or_default_policy_keeps_secure_mode() {
        let missing = PolicyConfig::resolve(Some(Mode::Open), Ok(None));
        assert_eq!(missing.mode(), Mode::Secure);
        assert!(!missing.is_locked());
        assert_eq!(missing.admin_error(), None);
        assert_eq!(resolve(Some(Mode::Open), ""), missing);
        assert_eq!(resolve(Some(Mode::Open), "mode = 'secure'"), missing);
    }

    #[test]
    fn open_mode_requires_an_explicit_user_preference_and_admin_permission() {
        let policy = "mode = 'open'";
        assert_eq!(resolve(None, policy).mode(), Mode::Secure);
        assert_eq!(resolve(Some(Mode::Secure), policy).mode(), Mode::Secure);
        assert_eq!(resolve(Some(Mode::Open), policy).mode(), Mode::Open);
    }

    #[test]
    fn admin_lock_overrides_an_open_policy_and_user_preference() {
        let config = resolve(Some(Mode::Open), "mode = 'open'\nlocked = true");
        assert_eq!(config.mode(), Mode::Secure);
        assert!(config.is_locked());
        assert_eq!(config.admin_error(), None);
    }

    #[test]
    fn invalid_policy_fails_closed_and_redacts_input() {
        for policy in [
            "mode = 'sensitive marker'",
            "mode = 'open'\nlocked = 'false'",
            "mode = 'open'\nlockd = true",
            "mode = [",
        ] {
            let config = resolve(Some(Mode::Open), policy);
            assert_eq!(config.mode(), Mode::Secure);
            assert!(config.is_locked());
            assert_eq!(config.admin_error(), Some(AdminPolicyError::Invalid));
            let error = config.admin_error().unwrap();
            assert!(!error.to_string().contains("sensitive marker"));
            assert!(!format!("{error:?}").contains("sensitive marker"));
        }
    }

    #[test]
    fn loader_distinguishes_missing_unreadable_and_invalid_policy() {
        let fixture_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
        let missing_path = fixture_dir.join("nonexistent-admin-policy.toml");
        let missing = PolicyConfig::resolve(Some(Mode::Open), load_admin_policy(&missing_path));
        assert_eq!(missing.mode(), Mode::Secure);
        assert!(!missing.is_locked());
        assert_eq!(missing.admin_error(), None);

        let unreadable = PolicyConfig::resolve(Some(Mode::Open), load_admin_policy(fixture_dir));
        assert_eq!(unreadable.mode(), Mode::Secure);
        assert!(unreadable.is_locked());
        assert_eq!(unreadable.admin_error(), Some(AdminPolicyError::Unreadable));

        let manifest = fixture_dir.join("Cargo.toml");
        let invalid = PolicyConfig::resolve(Some(Mode::Open), load_admin_policy(&manifest));
        assert_eq!(invalid.mode(), Mode::Secure);
        assert!(invalid.is_locked());
        assert_eq!(invalid.admin_error(), Some(AdminPolicyError::Invalid));
    }
}
