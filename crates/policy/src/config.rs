//! Resolve the user's mode preference against the machine-wide policy.
//!
//! The administrator can permit Open Mode with `mode = "open"`. It still
//! requires the user's explicit preference: consent to the current warning
//! text, in a build with `open-providers`. `locked = true` enforces Secure
//! Mode regardless of either mode setting. Both fields are optional.
//!
//! `masking = "on"` or `"off"` fixes masking for every user of the machine.
//! Without it the user chooses, and masking stays on until the user explicitly
//! turns it off. `locked` is about the mode only. A policy that is there but
//! cannot be used leaves masking locked on.
//!
//! `memory = "off"` forbids persistent memory; `"allow"`, the same as leaving it
//! out, lets the user decide. Memory stays off until the user explicitly turns
//! it on, and the administrator cannot turn it on for them. A policy that is
//! there but cannot be used leaves memory locked off.
//!
//! `history = "off"` forbids the chat history, `"allow"` leaves it to the user,
//! with the same rules as `memory`: off until the user turns it on, and off and
//! locked when the policy cannot be used.
//!
//! `screen = "off"` forbids the screen helper; `"allow"`, the same as leaving it
//! out, lets the user decide, and it stays off until they turn it on.
//! `screen_programs = ["C:\\...\\app.exe"]` limits the helper to those programs
//! and vouches for where they are installed (see [`crate::screen`]).
//!
//! The optional `[network]` table lets the administrator name an explicit
//! corporate proxy (`proxy = "http://host:port"`) and an extra root certificate
//! file (`ca_file = "<absolute path>"`, PEM). There is deliberately no setting
//! that relaxes certificate checks, and nothing is read from the environment.
//!
//! The policy decides which proxy and which roots are trusted, so it is only
//! used when it provably comes from an administrator: the fixed machine
//! location, every level of its path owned by an administrator and closed to
//! everyone else, no links on the way (see `trusted_file`). A missing policy
//! means the protected defaults. A policy that is there but cannot be trusted
//! leaves Secure Mode locked and no connection is made.
//!
//! `ca_file` must name a file inside the same administrator directory
//! (`C:\ProgramData\evren-ajan` on Windows, `/etc/evren-ajan` on Linux). It is
//! checked in the same way every time it is read.

use std::{fmt, path::PathBuf};

use reqwest::Url;
use serde::Deserialize;
use thiserror::Error;
use zeroize::Zeroizing;

use crate::{
    screen::ProgramPath,
    trusted_file::{Trust, TrustError},
};

const MAX_POLICY_BYTES: u64 = 64 * 1024;

/// The version of the warning shown before Open Mode. The interface keeps the
/// same number next to the text; raise both when the text changes, so that
/// everyone is asked again.
pub const OPEN_WARNING_VERSION: u32 = 1;

fn decide(permitted: bool, requested: Option<Mode>) -> Mode {
    match requested {
        Some(Mode::Open) if permitted => Mode::Open,
        _ => Mode::Secure,
    }
}

/// A configured or requested operating mode.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(try_from = "String")]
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
    #[error(
        "Yönetici ayarlarının güvenilir bir yönetici tarafından konulduğu doğrulanamadı. Güvenli Mod kilitli. BT birimine bildir."
    )]
    Untrusted,
}

/// The effective mode and the state of the administrator lock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PolicyConfig {
    mode: Mode,
    locked: bool,
    open_permitted: bool,
    admin_error: Option<AdminPolicyError>,
    admin_masking: Option<AdminMasking>,
    admin_memory: AdminMemory,
    admin_screen: AdminMemory,
    admin_history: AdminMemory,
    admin_screen_programs: Option<Vec<ProgramPath>>,
}

/// Proof that the resolved mode is Open. Only [`PolicyConfig::open_mode`]
/// makes one.
#[cfg(feature = "open-providers")]
#[derive(Debug, Clone, Copy)]
pub struct OpenMode(());

/// The effective value of a user-facing switch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SwitchState {
    pub enabled: bool,
    /// The user cannot change it, so an interface should not offer to.
    pub locked: bool,
    /// Turkish text that can be shown as it is.
    pub explanation: &'static str,
}

impl PolicyConfig {
    #[cfg(test)]
    pub(crate) fn from_toml(contents: &str) -> Self {
        let trust = Trust::machine();
        Self::resolve(None, parse_admin_policy(contents, &trust).map(Some))
    }

    /// Load the machine-wide policy. Pass `None` when the user has no preference.
    pub fn load(requested_mode: Option<Mode>) -> Self {
        Self::resolve(requested_mode, load_machine_policy())
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// Whether the administrator permits Open Mode on this machine.
    pub fn open_permitted(&self) -> bool {
        self.open_permitted
    }

    /// This policy for a user whose saved consent is `accepted_warning`, the
    /// version of the warning they agreed to. A build without `open-providers`
    /// ignores it and stays in Secure Mode. A program built without that
    /// feature passes `None` itself, as Cargo may still give it to this crate.
    pub fn with_user_choice(&self, accepted_warning: Option<u32>) -> Self {
        let asked =
            cfg!(feature = "open-providers") && accepted_warning == Some(OPEN_WARNING_VERSION);
        Self {
            mode: decide(self.open_permitted, asked.then_some(Mode::Open)),
            ..self.clone()
        }
    }

    /// An administrator who forbids the screen helper, for tests of other crates.
    #[cfg(any(test, feature = "test-util"))]
    pub fn screen_off_for_tests() -> Self {
        Self::resolve(
            None,
            Ok(Some(AdminPolicy {
                screen: AdminMemory::Off,
                ..AdminPolicy::default()
            })),
        )
    }

    /// An administrator who forbids the chat history, for tests of other crates.
    #[cfg(any(test, feature = "test-util"))]
    pub fn history_off_for_tests() -> Self {
        Self::resolve(
            None,
            Ok(Some(AdminPolicy {
                history: AdminMemory::Off,
                ..AdminPolicy::default()
            })),
        )
    }

    /// A policy that permits Open Mode, with a user who has not asked for it,
    /// for tests of other crates.
    #[cfg(any(test, feature = "test-util"))]
    pub fn permitting_open_for_tests(locked: bool) -> Self {
        Self::resolve(
            None,
            Ok(Some(AdminPolicy {
                mode: Mode::Open,
                locked,
                ..AdminPolicy::default()
            })),
        )
    }

    /// `None` unless the administrator permits Open Mode and the user asked
    /// for it.
    #[cfg(feature = "open-providers")]
    pub fn open_mode(&self) -> Option<OpenMode> {
        (self.mode == Mode::Open).then_some(OpenMode(()))
    }

    /// A policy that permits Open Mode, with a user who asked for it, for
    /// tests of other crates.
    #[cfg(all(feature = "open-providers", any(test, feature = "test-util")))]
    pub fn open_for_tests(locked: bool) -> Self {
        Self::resolve(
            Some(Mode::Open),
            Ok(Some(AdminPolicy {
                mode: Mode::Open,
                locked,
                ..AdminPolicy::default()
            })),
        )
    }

    pub fn is_locked(&self) -> bool {
        self.locked
    }

    pub fn admin_error(&self) -> Option<AdminPolicyError> {
        self.admin_error
    }

    /// Whether text is masked before it goes to the model. Pass the user's
    /// saved choice, `None` if there is none.
    pub fn masking(&self, user_choice: Option<bool>) -> SwitchState {
        let (enabled, locked, explanation) = if self.admin_error.is_some() {
            (
                true,
                true,
                "Yönetici ayarları kullanılamadığı için maskeleme açık ve kilitli. BT birimine bildir.",
            )
        } else {
            match (self.admin_masking, user_choice) {
                (Some(AdminMasking::On), _) => {
                    (true, true, "Maskeleme yöneticin tarafından açık tutuluyor.")
                }
                (Some(AdminMasking::Off), _) => (
                    false,
                    true,
                    "Maskeleme yöneticin tarafından kapatıldı. Kişisel bilgiler modele olduğu gibi gider.",
                ),
                (None, Some(false)) => (
                    false,
                    false,
                    "Maskelemeyi sen kapattın. Kişisel bilgiler modele olduğu gibi gider.",
                ),
                (None, _) => (
                    true,
                    false,
                    "Maskeleme açık. Tanınan kişisel bilgiler modele gönderilmeden gizlenir.",
                ),
            }
        };
        SwitchState {
            enabled,
            locked,
            explanation,
        }
    }

    /// Whether persistent memory is used. Pass the user's saved choice, `None`
    /// if there is none.
    pub fn memory(&self, user_choice: Option<bool>) -> SwitchState {
        let (enabled, locked, explanation) = if self.admin_error.is_some() {
            (
                false,
                true,
                "Yönetici ayarları kullanılamadığı için hafıza kapalı ve kilitli. BT birimine bildir.",
            )
        } else {
            match (self.admin_memory, user_choice) {
                (AdminMemory::Off, _) => (false, true, "Hafıza yöneticin tarafından kapatıldı."),
                (AdminMemory::Allow, Some(true)) => (
                    true,
                    false,
                    "Hafızayı sen açtın. Ajan, sonraki sohbetlerde kullanmak üzere not tutabilir.",
                ),
                (AdminMemory::Allow, _) => (
                    false,
                    false,
                    "Hafıza kapalı. Ajan sohbetler arasında bilgi saklamaz. İstersen açabilirsin.",
                ),
            }
        };
        SwitchState {
            enabled,
            locked,
            explanation,
        }
    }

    /// Whether conversations are saved by themselves. Pass the user's saved
    /// choice, `None` if there is none.
    pub fn history(&self, user_choice: Option<bool>) -> SwitchState {
        let (enabled, locked, explanation) = if self.admin_error.is_some() {
            (
                false,
                true,
                "Yönetici ayarları kullanılamadığı için sohbet geçmişi kapalı ve kilitli. BT birimine bildir.",
            )
        } else {
            match (self.admin_history, user_choice) {
                (AdminMemory::Off, _) => (
                    false,
                    true,
                    "Sohbet geçmişi yöneticin tarafından kapatıldı.",
                ),
                (AdminMemory::Allow, Some(true)) => (
                    true,
                    false,
                    "Sohbet geçmişi açık. Konuşmaların bu bilgisayarda şifreli saklanır.",
                ),
                (AdminMemory::Allow, _) => {
                    (false, false, "Sohbet geçmişi kapalı. İstersen açabilirsin.")
                }
            }
        };
        SwitchState {
            enabled,
            locked,
            explanation,
        }
    }

    /// A policy as an administrator file would resolve, for tests of other
    /// crates: `masking` fixes masking, `memory_off` forbids memory.
    #[cfg(any(test, feature = "test-util"))]
    pub fn for_tests(masking: Option<bool>, memory_off: bool) -> Self {
        Self::resolve(
            None,
            Ok(Some(AdminPolicy {
                masking: masking.map(|on| {
                    if on {
                        AdminMasking::On
                    } else {
                        AdminMasking::Off
                    }
                }),
                memory: if memory_off {
                    AdminMemory::Off
                } else {
                    AdminMemory::Allow
                },
                ..AdminPolicy::default()
            })),
        )
    }

    /// A policy file that is there but cannot be used, for tests.
    #[cfg(any(test, feature = "test-util"))]
    pub fn unusable_for_tests() -> Self {
        Self::resolve(None, Err(AdminPolicyError::Invalid))
    }

    /// Parse policy text with the machine trust rules, for documentation
    /// tests. A `ca_file` path is checked against the machine location; no
    /// file is opened here.
    #[cfg(all(feature = "test-util", any(windows, target_os = "linux")))]
    pub fn from_text_for_tests(contents: &str) -> Self {
        let trust = Trust::machine();
        Self::resolve(None, parse_admin_policy(contents, &trust).map(Some))
    }

    /// Whether the screen helper may be used. Pass the user's saved choice,
    /// `None` if there is none.
    pub fn screen(&self, user_choice: Option<bool>) -> SwitchState {
        let (enabled, locked, explanation) = if self.admin_error.is_some() {
            (
                false,
                true,
                "Yönetici ayarları kullanılamadığı için ekran yardımcısı kapalı ve kilitli. BT birimine bildir.",
            )
        } else {
            match (self.admin_screen, user_choice) {
                (AdminMemory::Off, _) => (
                    false,
                    true,
                    "Ekran yardımcısı yöneticin tarafından kapatıldı.",
                ),
                (AdminMemory::Allow, Some(true)) => (
                    true,
                    false,
                    "Ekran yardımcısını sen açtın. Yalnızca seçtiğin programlarda çalışır.",
                ),
                (AdminMemory::Allow, _) => (
                    false,
                    false,
                    "Ekran yardımcısı kapalı. Ajan programlarının penceresini göremez. İstersen açabilirsin.",
                ),
            }
        };
        SwitchState {
            enabled,
            locked,
            explanation,
        }
    }

    /// The only programs the administrator allows, if they limited them.
    pub(crate) fn screen_programs(&self) -> Option<&[ProgramPath]> {
        self.admin_screen_programs.as_deref()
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
                    open_permitted: false,
                    admin_error: Some(error),
                    admin_masking: None,
                    admin_memory: AdminMemory::Off,
                    admin_screen: AdminMemory::Off,
                    admin_history: AdminMemory::Off,
                    admin_screen_programs: Some(Vec::new()),
                };
            }
        };

        let open_permitted = !admin.locked && admin.mode == Mode::Open;

        Self {
            mode: decide(open_permitted, requested_mode),
            locked: admin.locked,
            open_permitted,
            admin_error: None,
            admin_masking: admin.masking,
            admin_memory: admin.memory,
            admin_screen: admin.screen,
            admin_history: admin.history,
            admin_screen_programs: admin.screen_programs.map(|programs| {
                // Already vetted by `parse_admin_policy`.
                programs
                    .iter()
                    .filter_map(|path| ProgramPath::parse(path))
                    .collect()
            }),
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
    ca_file: Option<CaFile>,
}

impl NetworkConfig {
    /// Load the machine-wide network settings. A policy that cannot be read,
    /// parsed or trusted is an error so the caller can refuse to connect.
    pub fn load() -> Result<Self, AdminPolicyError> {
        #[cfg(any(target_os = "windows", target_os = "linux"))]
        {
            let trust = Trust::machine();
            Self::from_admin(load_admin_policy(&trust), &trust)
        }
        #[cfg(not(any(target_os = "windows", target_os = "linux")))]
        {
            Ok(Self::default())
        }
    }

    /// Attach proxy credentials obtained at run time (never read from `policy.toml`).
    pub(crate) fn with_proxy_credentials(mut self, credentials: ProxyCredentials) -> Self {
        self.credentials = Some(credentials);
        self
    }

    pub fn has_proxy(&self) -> bool {
        self.proxy.is_some()
    }

    /// The only kind of proxy that may receive credentials.
    pub fn has_https_proxy(&self) -> bool {
        self.proxy
            .as_ref()
            .is_some_and(|url| url.scheme() == "https")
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

    pub(crate) fn ca_file(&self) -> Option<&CaFile> {
        self.ca_file.as_ref()
    }

    fn from_admin(
        admin: Result<Option<AdminPolicy>, AdminPolicyError>,
        trust: &Trust,
    ) -> Result<Self, AdminPolicyError> {
        match admin? {
            Some(policy) => policy.network.validate(trust),
            None => Ok(Self::default()),
        }
    }

    #[cfg(test)]
    pub(crate) fn from_toml(contents: &str, trust: &Trust) -> Result<Self, AdminPolicyError> {
        Self::from_admin(parse_admin_policy(contents, trust).map(Some), trust)
    }

    /// Parse network settings from policy text with the machine trust rules,
    /// for documentation tests. No file is opened here.
    #[cfg(all(feature = "test-util", any(windows, target_os = "linux")))]
    pub fn from_text_for_tests(contents: &str) -> Result<Self, AdminPolicyError> {
        let trust = Trust::machine();
        Self::from_admin(parse_admin_policy(contents, &trust).map(Some), &trust)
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

/// The extra root certificate file, together with the trust rules that every
/// read of it must satisfy again.
#[derive(Clone)]
pub(crate) struct CaFile {
    trust: Trust,
    path: PathBuf,
}

impl CaFile {
    /// Read at most `limit` bytes, only if the file and every directory above
    /// it are still administrator-owned and closed to others.
    pub(crate) fn read(&self, limit: u64) -> Result<Vec<u8>, TrustError> {
        self.trust.read(&self.path, limit)
    }

    #[cfg(test)]
    pub(crate) fn path(&self) -> &std::path::Path {
        &self.path
    }
}

/// Basic-auth credentials for the corporate proxy. Debug output is redacted and
/// the text is overwritten when the value is dropped.
#[derive(Clone)]
pub struct ProxyCredentials {
    username: Zeroizing<String>,
    password: Zeroizing<String>,
}

impl ProxyCredentials {
    pub fn new(username: impl Into<String>, password: impl Into<String>) -> Self {
        Self {
            username: Zeroizing::new(username.into()),
            password: Zeroizing::new(password.into()),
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
    fn validate(&self, trust: &Trust) -> Result<NetworkConfig, AdminPolicyError> {
        let proxy = self.proxy.as_deref().map(parse_proxy_url).transpose()?;
        // Only a plain absolute path inside the administrator directory is
        // accepted: a relative path would depend on the working directory, and
        // a network, device or foreign location could start traffic or be
        // controlled by someone else. Nothing is touched on disk here.
        let ca_file = self
            .ca_file
            .as_deref()
            .map(|path| {
                trust
                    .locate(path)
                    .map(|path| CaFile {
                        trust: trust.clone(),
                        path,
                    })
                    .ok_or(AdminPolicyError::Invalid)
            })
            .transpose()?;
        Ok(NetworkConfig {
            proxy,
            credentials: None,
            ca_file,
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
    masking: Option<AdminMasking>,
    memory: AdminMemory,
    screen: AdminMemory,
    history: AdminMemory,
    screen_programs: Option<Vec<String>>,
    network: RawNetwork,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(try_from = "String")]
enum AdminMasking {
    On,
    Off,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(try_from = "String")]
enum AdminMemory {
    #[default]
    Allow,
    Off,
}

/// Policy values are plain strings. A derived enum would also accept a table
/// named after the value, such as `masking = { off = {} }`.
macro_rules! from_policy_string {
    ($name:ident { $($text:literal => $variant:ident),+ }) => {
        impl TryFrom<String> for $name {
            type Error = &'static str;

            fn try_from(value: String) -> Result<Self, Self::Error> {
                match value.as_str() {
                    $($text => Ok(Self::$variant),)+
                    _ => Err("unknown value"),
                }
            }
        }
    };
}

from_policy_string!(Mode { "secure" => Secure, "open" => Open });
from_policy_string!(AdminMasking { "on" => On, "off" => Off });
from_policy_string!(AdminMemory { "allow" => Allow, "off" => Off });

fn load_machine_policy() -> Result<Option<AdminPolicy>, AdminPolicyError> {
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    {
        load_admin_policy(&Trust::machine())
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        Ok(None)
    }
}

/// No file at the fixed location means no policy. Anything there is used only
/// if it provably belongs to an administrator.
#[cfg(any(target_os = "windows", target_os = "linux", test))]
fn load_admin_policy(trust: &Trust) -> Result<Option<AdminPolicy>, AdminPolicyError> {
    let bytes = match trust.read(&trust.policy_path(), MAX_POLICY_BYTES) {
        Ok(bytes) => bytes,
        Err(TrustError::Missing) => return Ok(None),
        Err(TrustError::Untrusted) => return Err(AdminPolicyError::Untrusted),
        Err(TrustError::Unreadable) => return Err(AdminPolicyError::Unreadable),
    };
    let contents = String::from_utf8(bytes).map_err(|_| AdminPolicyError::Invalid)?;
    // Notepad saves a byte order mark that TOML does not allow.
    let contents = contents.strip_prefix('\u{feff}').unwrap_or(&contents);
    parse_admin_policy(contents, trust).map(Some)
}

#[cfg(any(target_os = "windows", target_os = "linux", test))]
fn parse_admin_policy(contents: &str, trust: &Trust) -> Result<AdminPolicy, AdminPolicyError> {
    let policy: AdminPolicy = toml::from_str(contents).map_err(|_| AdminPolicyError::Invalid)?;
    // A bad network section invalidates the whole file, so the mode stays locked too.
    policy.network.validate(trust)?;
    let mut programs = policy.screen_programs.iter().flatten();
    if programs.any(|path| ProgramPath::parse(path).is_none()) {
        return Err(AdminPolicyError::Invalid);
    }
    Ok(policy)
}

#[cfg(test)]
mod tests {
    /// Consent counts only where the administrator permits it, only for the
    /// current warning and only in a build made for it.
    #[test]
    fn consent_opens_only_a_permitted_open_build() {
        let permitted = PolicyConfig::permitting_open_for_tests(false);
        assert_eq!(permitted.mode(), Mode::Secure);
        assert!(permitted.open_permitted());
        let current = Some(OPEN_WARNING_VERSION);
        let chosen = permitted.with_user_choice(current);
        assert_eq!(
            chosen.mode() == Mode::Open,
            cfg!(feature = "open-providers")
        );
        for stale in [None, Some(0), Some(OPEN_WARNING_VERSION + 1)] {
            assert_eq!(chosen.with_user_choice(stale).mode(), Mode::Secure);
        }
        for policy in [
            PolicyConfig::permitting_open_for_tests(true),
            PolicyConfig::for_tests(None, false),
            PolicyConfig::unusable_for_tests(),
        ] {
            assert!(!policy.open_permitted(), "{policy:?}");
            assert_eq!(policy.with_user_choice(current).mode(), Mode::Secure);
        }
    }

    use super::*;
    use crate::trusted_file::tests::Fixture;

    use std::{fs, path::Path};

    fn resolve(fixture: &Fixture, request: Option<Mode>, policy: &str) -> PolicyConfig {
        PolicyConfig::resolve(
            request,
            parse_admin_policy(policy, &fixture.trust).map(Some),
        )
    }

    fn network(fixture: &Fixture, policy: &str) -> Result<NetworkConfig, AdminPolicyError> {
        NetworkConfig::from_admin(
            parse_admin_policy(policy, &fixture.trust).map(Some),
            &fixture.trust,
        )
    }

    fn ca_path(fixture: &Fixture) -> String {
        fixture
            .admin()
            .join("corporate-ca.pem")
            .to_string_lossy()
            .into_owned()
    }

    fn policy_file(fixture: &Fixture, contents: &[u8]) {
        fixture.write("policy.toml", contents);
    }

    fn load(fixture: &Fixture, request: Option<Mode>) -> PolicyConfig {
        PolicyConfig::resolve(request, load_admin_policy(&fixture.trust))
    }

    fn loaded_network(fixture: &Fixture) -> Result<NetworkConfig, AdminPolicyError> {
        NetworkConfig::from_admin(load_admin_policy(&fixture.trust), &fixture.trust)
    }

    #[test]
    fn missing_or_default_policy_keeps_secure_mode() {
        let fixture = Fixture::new("cfg-default");
        let missing = PolicyConfig::resolve(Some(Mode::Open), Ok(None));
        assert_eq!(missing.mode(), Mode::Secure);
        assert!(!missing.is_locked());
        assert_eq!(missing.admin_error(), None);
        assert_eq!(resolve(&fixture, Some(Mode::Open), ""), missing);
        assert_eq!(
            resolve(&fixture, Some(Mode::Open), "mode = 'secure'"),
            missing
        );
    }

    #[test]
    fn open_mode_requires_an_explicit_user_preference_and_admin_permission() {
        let fixture = Fixture::new("cfg-open");
        let policy = "mode = 'open'";
        assert_eq!(resolve(&fixture, None, policy).mode(), Mode::Secure);
        assert_eq!(
            resolve(&fixture, Some(Mode::Secure), policy).mode(),
            Mode::Secure
        );
        assert_eq!(
            resolve(&fixture, Some(Mode::Open), policy).mode(),
            Mode::Open
        );
    }

    #[test]
    fn admin_lock_overrides_an_open_policy_and_user_preference() {
        let fixture = Fixture::new("cfg-lock");
        let config = resolve(&fixture, Some(Mode::Open), "mode = 'open'\nlocked = true");
        assert_eq!(config.mode(), Mode::Secure);
        assert!(config.is_locked());
        assert_eq!(config.admin_error(), None);
    }

    #[test]
    fn invalid_policy_fails_closed_and_redacts_input() {
        let fixture = Fixture::new("cfg-invalid");
        for policy in [
            "mode = 'sensitive marker'",
            "mode = 'open'\nlocked = 'false'",
            "mode = 'open'\nlockd = true",
            "mode = [",
        ] {
            let config = resolve(&fixture, Some(Mode::Open), policy);
            assert_eq!(config.mode(), Mode::Secure);
            assert!(config.is_locked());
            assert_eq!(config.admin_error(), Some(AdminPolicyError::Invalid));
            let error = config.admin_error().unwrap();
            assert!(!error.to_string().contains("sensitive marker"));
            assert!(!format!("{error:?}").contains("sensitive marker"));
        }
    }

    #[test]
    fn masking_is_on_until_the_user_explicitly_turns_it_off() {
        let fixture = Fixture::new("cfg-mask-user");
        // Policies written before the switch existed.
        for policy in ["", "mode = 'open'", "locked = true", "[network]"] {
            let config = resolve(&fixture, None, policy);
            for (choice, enabled) in [(None, true), (Some(true), true), (Some(false), false)] {
                let state = config.masking(choice);
                assert_eq!(state.enabled, enabled, "{policy} {choice:?}");
                assert!(!state.locked);
            }
        }
        assert!(!PolicyConfig::resolve(None, Ok(None)).masking(None).locked);
    }

    #[test]
    fn admin_masking_setting_wins_over_the_user() {
        let fixture = Fixture::new("cfg-mask-admin");
        for (value, enabled) in [("on", true), ("off", false)] {
            let config = resolve(&fixture, None, &format!("masking = '{value}'"));
            for choice in [None, Some(true), Some(false)] {
                let state = config.masking(choice);
                assert_eq!(state.enabled, enabled, "{value} {choice:?}");
                assert!(state.locked);
            }
        }
    }

    #[test]
    fn a_policy_that_cannot_be_used_keeps_masking_on() {
        let fixture = Fixture::new("cfg-mask-bad");
        let assert_on = |config: PolicyConfig| {
            let state = config.masking(Some(false));
            assert!(state.enabled && state.locked);
        };
        for policy in [
            "masking = 'maybe'",
            "masking = 'OFF'",
            "masking = false",
            "maskin = 'off'",
            "masking = 'off'\nmode = [",
            "masking = 'off'\nunknown = 1",
            "[network]\nmasking = 'off'",
        ] {
            assert_on(resolve(&fixture, None, policy));
        }
        for error in [AdminPolicyError::Unreadable, AdminPolicyError::Untrusted] {
            assert_on(PolicyConfig::resolve(None, Err(error)));
        }
    }

    #[test]
    fn history_is_off_until_chosen_and_can_be_forbidden_like_memory() {
        let fixture = Fixture::new("cfg-history");
        for text in ["", "history = 'allow'"] {
            let policy = resolve(&fixture, None, text);
            for choice in [None, Some(false)] {
                let state = policy.history(choice);
                assert!(!state.enabled && !state.locked, "{text}");
            }
            assert!(policy.history(Some(true)).enabled);
        }
        for policy in [
            resolve(&fixture, None, "history = 'off'"),
            PolicyConfig::history_off_for_tests(),
            PolicyConfig::unusable_for_tests(),
            resolve(&fixture, None, "history = 'on'"),
        ] {
            let state = policy.history(Some(true));
            assert!(!state.enabled && state.locked, "{policy:?}");
        }
    }

    #[test]
    fn memory_is_off_until_the_user_explicitly_turns_it_on() {
        let fixture = Fixture::new("cfg-memory-user");
        for policy in ["", "locked = true", "memory = 'allow'", "[network]"] {
            let config = resolve(&fixture, None, policy);
            for (choice, enabled) in [(None, false), (Some(false), false), (Some(true), true)] {
                let state = config.memory(choice);
                assert_eq!(state.enabled, enabled, "{policy} {choice:?}");
                assert!(!state.locked);
            }
        }
        let unmanaged = PolicyConfig::resolve(None, Ok(None));
        assert!(!unmanaged.memory(None).enabled);
        assert!(unmanaged.memory(Some(true)).enabled);
    }

    #[test]
    fn admin_can_lock_memory_off_but_never_on() {
        let fixture = Fixture::new("cfg-memory-admin");
        let config = resolve(&fixture, None, "memory = 'off'");
        for choice in [None, Some(true), Some(false)] {
            let state = config.memory(choice);
            assert!(!state.enabled && state.locked, "{choice:?}");
        }
        assert_eq!(
            resolve(&fixture, None, "memory = 'on'").admin_error(),
            Some(AdminPolicyError::Invalid)
        );
    }

    #[test]
    fn a_policy_that_cannot_be_used_keeps_memory_off() {
        let fixture = Fixture::new("cfg-memory-bad");
        let assert_off = |config: PolicyConfig| {
            let state = config.memory(Some(true));
            assert!(!state.enabled && state.locked);
        };
        for policy in [
            "memory = 'on'",
            "memory = true",
            "memory = 'allow'\nmode = [",
            "memory = 'allow'\nunknown = 1",
            "[network]\nmemory = 'allow'",
        ] {
            assert_off(resolve(&fixture, None, policy));
        }
        for error in [AdminPolicyError::Unreadable, AdminPolicyError::Untrusted] {
            assert_off(PolicyConfig::resolve(None, Err(error)));
        }
    }

    #[test]
    fn network_settings_default_to_direct_connection_without_extra_roots() {
        let fixture = Fixture::new("cfg-direct");
        for config in [
            NetworkConfig::default(),
            network(&fixture, "").unwrap(),
            network(&fixture, "[network]").unwrap(),
            NetworkConfig::from_admin(Ok(None), &fixture.trust).unwrap(),
        ] {
            assert!(!config.has_proxy());
            assert!(!config.has_custom_ca());
        }
    }

    #[test]
    fn network_settings_read_proxy_and_ca_file_from_the_policy() {
        let fixture = Fixture::new("cfg-network");
        for proxy in [
            "http://proxy.example:3128",
            "https://proxy.example",
            "http://10.0.0.5:8080/",
            "http://[::1]:8080",
        ] {
            let policy = format!(
                "[network]\nproxy = '{proxy}'\nca_file = '{}'",
                ca_path(&fixture)
            );
            let config = network(&fixture, &policy).unwrap();
            assert!(config.has_proxy(), "{proxy}");
            assert!(config.has_custom_ca());
            assert_eq!(
                config.ca_file().map(CaFile::path),
                Some(Path::new(&ca_path(&fixture)))
            );
        }
    }

    #[test]
    fn only_an_https_proxy_can_take_credentials() {
        let fixture = Fixture::new("cfg-https-proxy");
        for (table, expected) in [
            ("", false),
            ("[network]\nproxy = 'http://proxy.example:3128'", false),
            ("[network]\nproxy = 'https://proxy.example'", true),
            ("[network]\nproxy = 'HTTPS://proxy.example:8443'", true),
        ] {
            let config = network(&fixture, table).unwrap();
            assert_eq!(config.has_https_proxy(), expected, "{table}");
        }
    }

    #[test]
    fn network_settings_cannot_weaken_certificate_checks_or_embed_secrets() {
        let fixture = Fixture::new("cfg-weaken");
        let ca = ca_path(&fixture);
        let text = |path: PathBuf| path.to_string_lossy().into_owned();
        let outside = text(fixture.base.join("outside.pem"));
        let parent = text(fixture.admin().join("..").join("outside.pem"));
        let admin = text(fixture.admin());
        for network_table in [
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
            // Outside the administrator directory, or the directory itself.
            format!("ca_file = '{outside}'"),
            format!("ca_file = '{parent}'"),
            format!("ca_file = '{admin}'"),
            format!("ca_file = '{ca}'\nca_file = '{ca}'"),
        ] {
            let policy = format!("[network]\n{network_table}");
            assert_eq!(
                network(&fixture, &policy).unwrap_err(),
                AdminPolicyError::Invalid,
                "{network_table}"
            );
            let config = resolve(
                &fixture,
                Some(Mode::Open),
                &format!("mode = 'open'\n{policy}"),
            );
            assert_eq!(config.mode(), Mode::Secure);
            assert!(config.is_locked());
            assert_eq!(config.admin_error(), Some(AdminPolicyError::Invalid));
        }
    }

    #[cfg(windows)]
    #[test]
    fn windows_ca_file_must_be_a_plain_path_inside_the_machine_directory() {
        let trust = Trust::machine();
        let check = |path: &str| {
            let policy = format!("[network]\nca_file = '{path}'");
            NetworkConfig::from_admin(parse_admin_policy(&policy, &trust).map(Some), &trust)
        };
        for path in [
            r"\\server\share\ca.pem",
            r"\\127.0.0.1\c$\ca.pem",
            r"\\.\pipe\evren",
            r"\\?\C:\ProgramData\evren-ajan\ca.pem",
            r"\\?\UNC\server\share\ca.pem",
            r"C:\ProgramData\evren-ajan\..\ca.pem",
            r"C:\ProgramData\evren-ajan\ca.pem:stream",
            r"C:\ProgramData\evren-ajan\CON",
            r"C:ca.pem",
            r"D:\ProgramData\evren-ajan\ca.pem",
            r"C:\ca.pem",
            r"C:\ProgramData\ca.pem",
            r"C:\ProgramData\evren-ajan",
        ] {
            assert_eq!(
                check(path).unwrap_err(),
                AdminPolicyError::Invalid,
                "{path}"
            );
        }
        assert!(check(r"C:\ProgramData\evren-ajan\ca.pem").is_ok());
        assert!(check(r"c:/programdata/evren-ajan/sub/ca.pem").is_ok());
    }

    #[test]
    fn network_errors_and_debug_output_redact_proxy_credentials_and_paths() {
        let fixture = Fixture::new("cfg-redact");
        let error = network(
            &fixture,
            "[network]\nproxy = 'http://user:secret-pass@proxy.example:8080'",
        )
        .unwrap_err();
        assert!(!error.to_string().contains("secret-pass"));
        assert!(!format!("{error:?}").contains("secret-pass"));

        let config = network(
            &fixture,
            &format!(
                "[network]\nproxy = 'http://proxy.example:8080'\nca_file = '{}'",
                ca_path(&fixture)
            ),
        )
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
    fn a_trusted_policy_file_is_applied_and_a_missing_one_means_defaults() {
        let fixture = Fixture::new("cfg-load");
        let missing = load(&fixture, Some(Mode::Open));
        assert_eq!(missing.mode(), Mode::Secure);
        assert!(!missing.is_locked());
        assert_eq!(missing.admin_error(), None);
        assert!(
            loaded_network(&fixture)
                .is_ok_and(|config| !config.has_proxy() && !config.has_custom_ca())
        );

        let policy = format!(
            "mode = 'open'\n[network]\nproxy = 'http://proxy.example:8080'\nca_file = '{}'",
            ca_path(&fixture)
        );
        policy_file(&fixture, policy.as_bytes());
        assert_eq!(load(&fixture, Some(Mode::Open)).mode(), Mode::Open);
        let config = loaded_network(&fixture).unwrap();
        assert!(config.has_proxy() && config.has_custom_ca());

        // A byte order mark from Notepad is tolerated.
        let mut with_bom = vec![0xEF, 0xBB, 0xBF];
        with_bom.extend_from_slice(b"locked = true");
        policy_file(&fixture, &with_bom);
        assert!(load(&fixture, None).is_locked());
        assert_eq!(load(&fixture, None).admin_error(), None);
    }

    #[test]
    fn loader_distinguishes_unreadable_and_invalid_policy() {
        let fixture = Fixture::new("cfg-bad");
        policy_file(&fixture, b"mode = [");
        let invalid = load(&fixture, Some(Mode::Open));
        assert_eq!(invalid.mode(), Mode::Secure);
        assert!(invalid.is_locked());
        assert_eq!(invalid.admin_error(), Some(AdminPolicyError::Invalid));
        assert_eq!(
            loaded_network(&fixture).unwrap_err(),
            AdminPolicyError::Invalid
        );

        policy_file(&fixture, &[0xFF, 0xFE, 0x00]);
        assert_eq!(
            load(&fixture, None).admin_error(),
            Some(AdminPolicyError::Invalid)
        );

        policy_file(&fixture, &vec![b'#'; MAX_POLICY_BYTES as usize + 1]);
        assert_eq!(
            load(&fixture, None).admin_error(),
            Some(AdminPolicyError::Unreadable)
        );

        // A directory in place of the file.
        fs::remove_file(fixture.admin().join("policy.toml")).unwrap();
        fs::create_dir(fixture.admin().join("policy.toml")).unwrap();
        let unreadable = load(&fixture, Some(Mode::Open));
        assert_eq!(unreadable.mode(), Mode::Secure);
        assert!(unreadable.is_locked());
        assert_eq!(unreadable.admin_error(), Some(AdminPolicyError::Unreadable));
        assert_eq!(
            loaded_network(&fixture).unwrap_err(),
            AdminPolicyError::Unreadable
        );
    }

    #[test]
    fn a_policy_not_owned_by_an_administrator_is_never_applied() {
        let Some(fixture) = Fixture::foreign_owner("cfg-foreign") else {
            return;
        };
        // This policy would permit Open Mode and route through a proxy.
        let policy = "mode = 'open'\n[network]\nproxy = 'http://proxy.example:8080'";
        policy_file(&fixture, policy.as_bytes());

        let config = load(&fixture, Some(Mode::Open));
        assert_eq!(config.mode(), Mode::Secure);
        assert!(config.is_locked());
        assert_eq!(config.admin_error(), Some(AdminPolicyError::Untrusted));
        assert_eq!(
            loaded_network(&fixture).unwrap_err(),
            AdminPolicyError::Untrusted
        );
        let message = AdminPolicyError::Untrusted.to_string();
        assert!(message.contains("Güvenli Mod kilitli"));
        assert!(!message.contains("proxy.example"));
    }

    #[test]
    fn values_dressed_up_as_tables_are_unknown_values() {
        let fixture = Fixture::new("cfg-tables");
        for policy in [
            "masking = { off = {} }",
            "masking = { off = [] }",
            "[masking.off]",
            "memory = { allow = {} }",
            "[memory.allow]",
            "mode = { open = {} }",
            "[mode.open]",
            "masking = ['off']",
        ] {
            let config = resolve(&fixture, Some(Mode::Open), policy);
            assert_eq!(
                config.admin_error(),
                Some(AdminPolicyError::Invalid),
                "{policy}"
            );
        }
    }
}
