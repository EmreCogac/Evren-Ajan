//! Resolve the user's mode preference against the machine-wide policy.
//!
//! The administrator can permit Open Mode with `mode = "open"`. It still
//! requires the user's explicit preference. `locked = true` enforces Secure
//! Mode regardless of either mode setting. Both fields are optional.
//!
//! The optional `[network]` table lets the administrator name an explicit
//! corporate proxy (`proxy = "http://host:port"`) and an extra root certificate
//! file (`ca_file = "<absolute path>"`, PEM). There is deliberately no setting
//! that relaxes certificate checks, and nothing is read from the environment.
//!
//! On Windows `ca_file` must be a plain local disk path such as
//! `C:\ProgramData\evren-ajan\ca.pem`; network shares, device names, links and
//! junctions are refused. The file and its directory must be writable only by
//! administrators, the same assumption that protects `policy.toml` itself.

use std::{
    fmt,
    path::{Path, PathBuf},
};
#[cfg(any(target_os = "windows", target_os = "linux", test))]
use std::{fs, io};

use reqwest::Url;
use serde::Deserialize;
use thiserror::Error;

use crate::ca_file;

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
        Self::resolve(requested_mode, load_machine_policy())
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

/// Explicit network routing: an optional proxy and extra trusted root certificates.
///
/// It never enables system or environment proxies and cannot switch TLS
/// verification off. Debug output redacts every value.
#[derive(Clone, Default)]
pub struct NetworkConfig {
    proxy: Option<Url>,
    credentials: Option<ProxyCredentials>,
    ca_file: Option<PathBuf>,
}

impl NetworkConfig {
    /// Load the machine-wide network settings. A policy that cannot be read or
    /// parsed is an error so the caller can refuse to connect.
    pub fn load() -> Result<Self, AdminPolicyError> {
        Self::from_admin(load_machine_policy())
    }

    /// Attach proxy credentials obtained at run time (never read from `policy.toml`).
    pub fn with_proxy_credentials(mut self, credentials: ProxyCredentials) -> Self {
        self.credentials = Some(credentials);
        self
    }

    pub fn has_proxy(&self) -> bool {
        self.proxy.is_some()
    }

    pub fn has_custom_ca(&self) -> bool {
        self.ca_file.is_some()
    }

    pub(crate) fn proxy(&self) -> Option<&Url> {
        self.proxy.as_ref()
    }

    pub(crate) fn credentials(&self) -> Option<&ProxyCredentials> {
        self.credentials.as_ref()
    }

    pub(crate) fn ca_file(&self) -> Option<&Path> {
        self.ca_file.as_deref()
    }

    fn from_admin(
        admin: Result<Option<AdminPolicy>, AdminPolicyError>,
    ) -> Result<Self, AdminPolicyError> {
        match admin? {
            Some(policy) => policy.network.validate(),
            None => Ok(Self::default()),
        }
    }

    #[cfg(test)]
    pub(crate) fn from_toml(contents: &str) -> Result<Self, AdminPolicyError> {
        Self::from_admin(parse_admin_policy(contents).map(Some))
    }
}

impl fmt::Debug for NetworkConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let present = |set: bool| if set { "<configured>" } else { "<none>" };
        f.debug_struct("NetworkConfig")
            .field("proxy", &present(self.proxy.is_some()))
            .field("credentials", &present(self.credentials.is_some()))
            .field("ca_file", &present(self.ca_file.is_some()))
            .finish()
    }
}

/// Basic-auth credentials for the corporate proxy. Debug output is redacted.
#[derive(Clone)]
pub struct ProxyCredentials {
    username: String,
    password: String,
}

impl ProxyCredentials {
    pub fn new(username: impl Into<String>, password: impl Into<String>) -> Self {
        Self {
            username: username.into(),
            password: password.into(),
        }
    }

    pub(crate) fn username(&self) -> &str {
        &self.username
    }

    pub(crate) fn password(&self) -> &str {
        &self.password
    }
}

impl fmt::Debug for ProxyCredentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ProxyCredentials(<redacted>)")
    }
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct RawNetwork {
    proxy: Option<String>,
    ca_file: Option<PathBuf>,
}

impl RawNetwork {
    fn validate(&self) -> Result<NetworkConfig, AdminPolicyError> {
        let proxy = self.proxy.as_deref().map(parse_proxy_url).transpose()?;
        // A relative path would depend on the caller's working directory, and a
        // network or device path could start traffic when the file is opened.
        if self
            .ca_file
            .as_ref()
            .is_some_and(|path| !ca_file::is_acceptable_path(path))
        {
            return Err(AdminPolicyError::Invalid);
        }
        Ok(NetworkConfig {
            proxy,
            credentials: None,
            ca_file: self.ca_file.clone(),
        })
    }
}

/// Accept only a bare `http://host[:port]` or `https://host[:port]` proxy address.
/// Credentials must not be stored in the policy file.
fn parse_proxy_url(value: &str) -> Result<Url, AdminPolicyError> {
    let url = Url::parse(value).map_err(|_| AdminPolicyError::Invalid)?;
    let plain = matches!(url.scheme(), "http" | "https")
        && url.host_str().is_some_and(|host| !host.is_empty())
        && url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none()
        && url.path() == "/";
    if plain {
        Ok(url)
    } else {
        Err(AdminPolicyError::Invalid)
    }
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct AdminPolicy {
    mode: Mode,
    locked: bool,
    network: RawNetwork,
}

fn load_machine_policy() -> Result<Option<AdminPolicy>, AdminPolicyError> {
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    {
        load_admin_policy(Path::new(ADMIN_POLICY_PATH))
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        Ok(None)
    }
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
    let policy: AdminPolicy = toml::from_str(contents).map_err(|_| AdminPolicyError::Invalid)?;
    // A bad network section invalidates the whole file, so the mode stays locked too.
    policy.network.validate()?;
    Ok(policy)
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

    fn absolute_ca_path() -> String {
        std::env::temp_dir()
            .join("corporate-ca.pem")
            .to_string_lossy()
            .into_owned()
    }

    #[test]
    fn network_settings_default_to_direct_connection_without_extra_roots() {
        for config in [
            NetworkConfig::default(),
            NetworkConfig::from_toml("").unwrap(),
            NetworkConfig::from_toml("[network]").unwrap(),
            NetworkConfig::from_admin(Ok(None)).unwrap(),
        ] {
            assert!(!config.has_proxy());
            assert!(!config.has_custom_ca());
        }
    }

    #[test]
    fn network_settings_read_proxy_and_ca_file_from_the_policy() {
        for proxy in [
            "http://proxy.example:3128",
            "https://proxy.example",
            "http://10.0.0.5:8080/",
            "http://[::1]:8080",
        ] {
            let policy = format!(
                "[network]\nproxy = '{proxy}'\nca_file = '{}'",
                absolute_ca_path()
            );
            let config = NetworkConfig::from_toml(&policy).unwrap();
            assert!(config.has_proxy(), "{proxy}");
            assert!(config.has_custom_ca());
            assert_eq!(config.ca_file(), Some(Path::new(&absolute_ca_path())));
        }
    }

    #[test]
    fn network_settings_cannot_weaken_certificate_checks_or_embed_secrets() {
        let ca = absolute_ca_path();
        for network in [
            "insecure = true".to_owned(),
            "verify = false".to_owned(),
            "tls_verify = false".to_owned(),
            "danger_accept_invalid_certs = true".to_owned(),
            "accept_invalid_hostnames = true".to_owned(),
            "use_env_proxy = true".to_owned(),
            "no_proxy = '*'".to_owned(),
            "proxy_password = 'secret-pass'".to_owned(),
            "proxy = 'socks5://proxy.example:1080'".to_owned(),
            "proxy = 'ftp://proxy.example'".to_owned(),
            "proxy = 'proxy.example:8080'".to_owned(),
            "proxy = ''".to_owned(),
            "proxy = 'http://'".to_owned(),
            "proxy = 'http://user:secret-pass@proxy.example:8080'".to_owned(),
            "proxy = 'http://user@proxy.example:8080'".to_owned(),
            "proxy = 'http://proxy.example:8080/path'".to_owned(),
            "proxy = 'http://proxy.example:8080/?key=secret-pass'".to_owned(),
            "proxy = 'http://proxy.example:8080/#secret-pass'".to_owned(),
            "proxy = 7".to_owned(),
            "ca_file = 'relative/ca.pem'".to_owned(),
            "ca_file = ''".to_owned(),
            "ca_file = 7".to_owned(),
            format!("ca_file = '{ca}'\nca_file = '{ca}'"),
        ] {
            let policy = format!("[network]\n{network}");
            assert_eq!(
                NetworkConfig::from_toml(&policy).unwrap_err(),
                AdminPolicyError::Invalid,
                "{network}"
            );
            let config = resolve(Some(Mode::Open), &format!("mode = 'open'\n{policy}"));
            assert_eq!(config.mode(), Mode::Secure);
            assert!(config.is_locked());
            assert_eq!(config.admin_error(), Some(AdminPolicyError::Invalid));
        }
    }

    #[cfg(windows)]
    #[test]
    fn windows_ca_file_must_be_a_plain_local_disk_path() {
        for path in [
            r"\\server\share\ca.pem",
            r"\\127.0.0.1\c$\ca.pem",
            r"\\.\pipe\evren",
            r"\\?\C:\ca.pem",
            r"\\?\UNC\server\share\ca.pem",
            r"C:\dir\..\ca.pem",
            r"C:\dir\ca.pem:stream",
            r"C:\CON",
            r"C:ca.pem",
        ] {
            let policy = format!("[network]\nca_file = '{path}'");
            assert_eq!(
                NetworkConfig::from_toml(&policy).unwrap_err(),
                AdminPolicyError::Invalid,
                "{path}"
            );
        }
        let plain = r"C:\ProgramData\evren-ajan\ca.pem";
        assert!(NetworkConfig::from_toml(&format!("[network]\nca_file = '{plain}'")).is_ok());
    }

    #[test]
    fn network_errors_and_debug_output_redact_proxy_credentials_and_paths() {
        let error = NetworkConfig::from_toml(
            "[network]\nproxy = 'http://user:secret-pass@proxy.example:8080'",
        )
        .unwrap_err();
        assert!(!error.to_string().contains("secret-pass"));
        assert!(!format!("{error:?}").contains("secret-pass"));

        let config = NetworkConfig::from_toml(&format!(
            "[network]\nproxy = 'http://proxy.example:8080'\nca_file = '{}'",
            absolute_ca_path()
        ))
        .unwrap()
        .with_proxy_credentials(ProxyCredentials::new("proxy-user", "secret-pass"));
        for output in [format!("{config:?}"), format!("{config:#?}")] {
            for leaked in [
                "proxy.example",
                "8080",
                "corporate-ca",
                "proxy-user",
                "secret-pass",
            ] {
                assert!(!output.contains(leaked), "{leaked}");
            }
        }
        let credentials = ProxyCredentials::new("proxy-user", "secret-pass");
        assert!(!format!("{credentials:?}").contains("secret-pass"));
        assert!(!format!("{credentials:?}").contains("proxy-user"));
    }

    #[test]
    fn unreadable_policy_gives_no_network_settings() {
        let fixture_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
        let unreadable = NetworkConfig::from_admin(load_admin_policy(fixture_dir));
        assert_eq!(unreadable.unwrap_err(), AdminPolicyError::Unreadable);
        let manifest = fixture_dir.join("Cargo.toml");
        let invalid = NetworkConfig::from_admin(load_admin_policy(&manifest));
        assert_eq!(invalid.unwrap_err(), AdminPolicyError::Invalid);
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
