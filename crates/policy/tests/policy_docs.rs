#![cfg(all(feature = "test-util", any(windows, target_os = "linux")))]

//! The example policy must be accepted by the real policy reader, and it must
//! name every setting the reader knows.

use evren_policy::config::{Mode, NetworkConfig, PolicyConfig};

const EXAMPLE: &str = include_str!("../../../docs/policy.ornek.toml");
const CONFIG_SOURCE: &str = include_str!("../src/config.rs");

#[test]
fn the_example_is_read_by_the_real_reader_with_the_documented_values() {
    let policy = PolicyConfig::from_text_for_tests(EXAMPLE);
    assert_eq!(policy.admin_error(), None);
    assert_eq!(policy.mode(), Mode::Secure);
    assert!(policy.is_locked());

    let masking = policy.masking(Some(false));
    assert!(masking.enabled && masking.locked);
    let memory = policy.memory(Some(true));
    assert!(!memory.enabled && memory.locked);
    let screen = policy.screen(Some(true));
    assert!(!screen.enabled && screen.locked);

    let network = NetworkConfig::from_text_for_tests(EXAMPLE).unwrap();
    assert!(network.has_proxy());
    assert!(!network.has_https_proxy());
    assert!(!network.has_custom_ca());
    assert!(EXAMPLE.contains(r"C:\Program Files\KurumUygulamasi\uygulama.exe"));
}

#[test]
fn every_setting_the_reader_knows_is_documented_in_the_example() {
    let mut settings = fields_of("AdminPolicy", CONFIG_SOURCE);
    settings.extend(fields_of("RawNetwork", CONFIG_SOURCE));
    assert!(settings.len() >= 9, "{settings:?}");
    for setting in settings {
        assert!(
            documents(EXAMPLE, &setting),
            "docs/policy.ornek.toml does not document {setting}"
        );
    }
}

/// Field names of a plain settings struct in the reader's source. A new field
/// added there makes the documentation test fail until it is documented.
fn fields_of(struct_name: &str, source: &str) -> Vec<String> {
    let start = source
        .find(&format!("struct {struct_name} {{"))
        .unwrap_or_else(|| panic!("struct {struct_name} not found in config.rs"));
    let body = &source[start..];
    let body = &body[body.find('{').unwrap() + 1..];
    let body = &body[..body.find('}').unwrap()];
    body.lines()
        .filter_map(|line| {
            let line = line.trim();
            if line.is_empty() || line.starts_with("//") {
                return None;
            }
            let (name, _) = line.split_once(':')?;
            Some(name.trim().to_owned())
        })
        .collect()
}

/// Whether `text` has a line naming `key` as a setting or as its table.
fn documents(text: &str, key: &str) -> bool {
    text.lines().any(|line| {
        let line = line.trim().trim_start_matches('#').trim();
        if key == "network" {
            line == "[network]"
        } else {
            line.strip_prefix(key)
                .is_some_and(|rest| rest.trim_start().starts_with('='))
        }
    })
}
