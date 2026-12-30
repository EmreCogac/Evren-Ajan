//! `evren-ajan proxy`: keep or delete the user name and password of the
//! institution's proxy, in the operating system's credential store.

use anyhow::{Context, anyhow, bail};
use evren_client::keystore::{ProxyCredentialStore, ProxyStoreError, needs_proxy_credentials};
use evren_policy::audit::{AuditLog, Outcome};
use zeroize::Zeroizing;

use crate::{
    chat::data_dir,
    console::{Console, Terminal},
};

const TARGET: &str = "vekil sunucu bilgileri";

/// Where the pair is kept.
pub trait ProxyStore {
    fn save(&self, username: &str, password: &str) -> Result<(), ProxyStoreError>;
    fn delete(&self) -> Result<(), ProxyStoreError>;
}

impl ProxyStore for ProxyCredentialStore {
    fn save(&self, username: &str, password: &str) -> Result<(), ProxyStoreError> {
        ProxyCredentialStore::save(self, username, password)
    }

    fn delete(&self) -> Result<(), ProxyStoreError> {
        ProxyCredentialStore::delete(self)
    }
}

fn audited(
    audit: &AuditLog,
    action: &str,
    change: impl FnOnce() -> Result<(), ProxyStoreError>,
) -> anyhow::Result<()> {
    audit.record(action, TARGET, Outcome::Requested)?;
    let changed = change();
    let outcome = if changed.is_ok() {
        Outcome::Done
    } else {
        Outcome::Failed
    };
    let _ = audit.record(action, TARGET, outcome);
    Ok(changed?)
}

/// Asks for both and keeps them. `needed` says whether an `https://` proxy is
/// configured, the only kind that may receive a password.
pub fn save(
    console: &impl Console,
    needed: bool,
    store: &impl ProxyStore,
    audit: &AuditLog,
) -> anyhow::Result<()> {
    if !needed {
        bail!(
            "Bu bilgisayarda parola gönderilebilecek güvenli (https) bir vekil sunucu ayarlı \
             değil. Bilgiler sorulmadı ve kaydedilmedi."
        );
    }
    console
        .say("Bu bilgileri BT birimi verir. Yalnızca bu bilgisayarın güvenli alanında saklanır.");
    let username = Zeroizing::new(
        console
            .ask("Proxy kullanıcı adı: ")
            .ok_or_else(|| anyhow!("Kullanıcı adı girilmedi."))?,
    );
    let password = Zeroizing::new(
        console
            .ask_secret("Proxy parolası (ekranda görünmez): ")
            .ok_or_else(|| anyhow!("Parola girilmedi."))?,
    );
    audited(audit, "save_proxy_credentials", || {
        store.save(&username, &password)
    })?;
    console.say("Proxy bilgileri kaydedildi. Silmek için: evren-ajan proxy sil");
    Ok(())
}

pub fn delete(
    console: &impl Console,
    store: &impl ProxyStore,
    audit: &AuditLog,
) -> anyhow::Result<()> {
    audited(audit, "delete_proxy_credentials", || store.delete())?;
    console.say("Kayıtlı proxy bilgileri silindi.");
    Ok(())
}

pub fn run_native(remove: bool) -> anyhow::Result<()> {
    let store = ProxyCredentialStore::native()?;
    let data = data_dir()?;
    std::fs::create_dir_all(&data).context("Program klasörü oluşturulamadı.")?;
    let audit = AuditLog::open(&data.join("audit.jsonl"))?;
    if remove {
        delete(&Terminal, &store, &audit)
    } else {
        save(&Terminal, needs_proxy_credentials(), &store, &audit)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;
    use crate::console::testing::Script;

    const PASSWORD: &str = "cok-gizli-parola";

    #[derive(Default)]
    struct Memory(Mutex<Option<(String, String)>>);

    impl ProxyStore for Memory {
        fn save(&self, username: &str, password: &str) -> Result<(), ProxyStoreError> {
            *self.0.lock().unwrap() = Some((username.to_owned(), password.to_owned()));
            Ok(())
        }

        fn delete(&self) -> Result<(), ProxyStoreError> {
            *self.0.lock().unwrap() = None;
            Ok(())
        }
    }

    fn audit_log() -> (AuditLog, std::path::PathBuf) {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let number = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let temp = std::fs::canonicalize(std::env::temp_dir()).unwrap();
        let temp = std::path::PathBuf::from(temp.to_string_lossy().trim_start_matches(r"\\?\"));
        let path = temp.join(format!(
            "evren-proxy-test-{}-{number}.jsonl",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);
        (AuditLog::open(&path).unwrap(), path)
    }

    #[test]
    fn saves_and_deletes_without_showing_or_recording_a_value() {
        let (audit, path) = audit_log();
        let store = Memory::default();
        let script = Script::new(&["kurum-kullanicisi", PASSWORD]);
        save(&script, true, &store, &audit).unwrap();
        assert_eq!(store.0.lock().unwrap().as_ref().unwrap().1, PASSWORD);
        delete(&script, &store, &audit).unwrap();
        assert!(store.0.lock().unwrap().is_none());
        let recorded = std::fs::read_to_string(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert!(recorded.contains("save_proxy_credentials"));
        for text in [recorded, script.shown()] {
            assert!(
                !text.contains(PASSWORD) && !text.contains("kurum-"),
                "{text}"
            );
        }
    }

    #[test]
    fn nothing_is_asked_without_an_https_proxy() {
        let (audit, path) = audit_log();
        let store = Memory::default();
        let script = Script::new(&["a", "b"]);
        assert!(save(&script, false, &store, &audit).is_err());
        assert!(store.0.lock().unwrap().is_none());
        assert!(!script.shown().contains("parolası"));
        let _ = std::fs::remove_file(&path);
    }
}
