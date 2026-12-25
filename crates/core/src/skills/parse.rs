//! Reads one `SKILL.md`: front matter between `---` lines, then the body.
//!
//! The front matter reader is a small subset of YAML, not a YAML library: the
//! maintained options are few, and only two string fields are needed. It reads
//! top-level keys, plain, quoted and block (`|`, `>`) values over one or more
//! lines. Everything below another key is skipped without being interpreted, so
//! anchors, aliases and tags are never expanded. One deliberate leniency: a
//! plain value may contain `: `, as many hand-written skills do.

use std::fmt;

use thiserror::Error;

use crate::paths::is_reserved_device_name;

/// Largest `SKILL.md`, in bytes.
pub const MAX_SKILL_BYTES: usize = 64 * 1024;
/// Longest skill name, in characters.
pub const MAX_NAME_CHARS: usize = 64;
/// Longest description, in characters.
pub const MAX_DESCRIPTION_CHARS: usize = 1024;

const MAX_IGNORED_FIELDS: usize = 32;
const MAX_KEY_CHARS: usize = 64;

/// Why a `SKILL.md` was refused. Messages never repeat the file's content.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum SkillError {
    #[error("SKILL.md çok büyük. En fazla 64 KB olabilir.")]
    TooLarge,
    #[error("SKILL.md okunamadı. Dosyayı UTF-8 olarak kaydet.")]
    NotUtf8,
    #[error(
        "SKILL.md içinde görünmeyen denetim veya yön değiştirme karakterleri var. Güvenlik \
         için kabul edilmiyor."
    )]
    HiddenCharacters,
    #[error("SKILL.md en üstte '---' satırları arasında üst bilgiyle başlamalı.")]
    NoFrontMatter,
    #[error(
        "SKILL.md üst bilgisi anlaşılamadı. Her satır 'alan: değer' biçiminde olmalı; \
         tırnakları kontrol et."
    )]
    BrokenFrontMatter,
    #[error("Üst bilgide 'name' veya 'description' birden fazla kez yazılmış.")]
    DuplicateField,
    #[error("Üst bilgide 'name' alanı eksik.")]
    MissingName,
    #[error("Üst bilgide 'description' alanı eksik.")]
    MissingDescription,
    #[error(
        "Skill adı yalnızca küçük İngilizce harfler (a-z), rakam ve tek tire içerebilir; en \
         fazla 64 karakter olabilir. Türkçe harf yerine i, s, g, u, o, c yaz."
    )]
    InvalidName,
    #[error("Skill adı Windows'un ayırdığı bir ad (con, nul, com1 gibi). Başka bir ad seç.")]
    ReservedName,
    #[error("Skill açıklaması çok uzun. En fazla 1024 karakter olabilir.")]
    DescriptionTooLong,
    #[error("SKILL.md içinde üst bilgiden sonra yönergeler yok.")]
    EmptyBody,
}

/// A parsed skill. `description` is a single line.
#[derive(Clone, PartialEq, Eq)]
pub struct Skill {
    pub name: String,
    pub description: String,
    pub body: String,
    /// Other front matter fields, such as `allowed-tools`. They have no effect
    /// and are listed only so the user can be told.
    pub ignored_fields: Vec<String>,
}

impl fmt::Debug for Skill {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Skill")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

/// Parses the bytes of a `SKILL.md`.
pub fn parse_skill(bytes: &[u8]) -> Result<Skill, SkillError> {
    if bytes.len() > MAX_SKILL_BYTES {
        return Err(SkillError::TooLarge);
    }
    let text = std::str::from_utf8(bytes).map_err(|_| SkillError::NotUtf8)?;
    let text = text.strip_prefix('\u{FEFF}').unwrap_or(text);
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    if text.chars().any(is_hidden) {
        return Err(SkillError::HiddenCharacters);
    }

    let mut lines = text.split('\n');
    if lines.next().map(str::trim_end) != Some("---") {
        return Err(SkillError::NoFrontMatter);
    }
    let mut header = Vec::new();
    loop {
        let line = lines.next().ok_or(SkillError::NoFrontMatter)?;
        if matches!(line.trim_end(), "---" | "...") {
            break;
        }
        header.push(line);
    }
    let body: Vec<&str> = lines.skip_while(|line| line.trim().is_empty()).collect();
    let body = body.join("\n").trim_end().to_owned();

    let mut name = None;
    let mut description = None;
    let mut ignored_fields = Vec::new();
    for field in fields(&header)? {
        let slot = match field.key {
            "name" => &mut name,
            "description" => &mut description,
            key => {
                if ignored_fields.len() < MAX_IGNORED_FIELDS {
                    ignored_fields.push(key.chars().take(MAX_KEY_CHARS).collect());
                }
                continue;
            }
        };
        if slot.is_some() {
            return Err(SkillError::DuplicateField);
        }
        *slot = Some(scalar(field.inline, &field.rest)?);
    }

    let name = name
        .filter(|value| !value.is_empty())
        .ok_or(SkillError::MissingName)?;
    validate_skill_name(&name)?;
    let description = description
        .filter(|value| !value.is_empty())
        .ok_or(SkillError::MissingDescription)?;
    if description.chars().count() > MAX_DESCRIPTION_CHARS {
        return Err(SkillError::DescriptionTooLong);
    }
    // Escapes can spell characters that the text itself did not contain.
    if description.chars().any(is_hidden) {
        return Err(SkillError::HiddenCharacters);
    }
    if body.is_empty() {
        return Err(SkillError::EmptyBody);
    }
    Ok(Skill {
        name,
        description,
        body,
        ignored_fields,
    })
}

/// A name is also a folder name, so it has to be safe as one on every system.
pub fn validate_skill_name(name: &str) -> Result<(), SkillError> {
    let plain = !name.is_empty()
        && name.len() <= MAX_NAME_CHARS
        && name.split('-').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        });
    if !plain {
        return Err(SkillError::InvalidName);
    }
    if is_reserved_device_name(name) {
        return Err(SkillError::ReservedName);
    }
    Ok(())
}

/// Characters a reader cannot see but a model reads: controls, bidirectional
/// overrides and Unicode tag characters.
pub(super) fn is_hidden(c: char) -> bool {
    (c.is_control() && !matches!(c, '\n' | '\t'))
        || matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{E0000}'..='\u{E007F}')
}

/// One top-level key with the text after it and the lines that belong to it.
struct Field<'a> {
    key: &'a str,
    inline: &'a str,
    rest: Vec<&'a str>,
}

fn fields<'a>(lines: &[&'a str]) -> Result<Vec<Field<'a>>, SkillError> {
    let mut fields: Vec<Field<'a>> = Vec::new();
    for &line in lines {
        // Indented lines, list items and closing brackets continue a value.
        let continuation = line.starts_with([' ', '\t', ']', '}'])
            || line == "-"
            || line.starts_with("- ")
            || line.is_empty();
        if continuation {
            match fields.last_mut() {
                Some(field) => field.rest.push(line),
                None if line.trim().is_empty() => {}
                None => return Err(SkillError::BrokenFrontMatter),
            }
            continue;
        }
        if line.starts_with('#') {
            continue;
        }
        let (key, after) = line.split_once(':').ok_or(SkillError::BrokenFrontMatter)?;
        if !(after.is_empty() || after.starts_with([' ', '\t'])) {
            return Err(SkillError::BrokenFrontMatter);
        }
        let key = key.trim_end();
        let key = ['"', '\'']
            .iter()
            .find_map(|&q| key.strip_prefix(q)?.strip_suffix(q))
            .unwrap_or(key);
        let simple = |c: char| c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | ' ' | '/');
        if key.is_empty() || !key.chars().all(simple) {
            return Err(SkillError::BrokenFrontMatter);
        }
        fields.push(Field {
            key,
            inline: after.trim(),
            rest: Vec::new(),
        });
    }
    Ok(fields)
}

/// The text of a string value, with all whitespace runs folded into one space.
/// That makes the block styles and their chomping indicators equivalent.
fn scalar(inline: &str, rest: &[&str]) -> Result<String, SkillError> {
    if inline.starts_with(['|', '>']) {
        let indicators = without_comment(&inline[1..]);
        if !indicators
            .chars()
            .all(|c| matches!(c, '+' | '-' | '1'..='9'))
        {
            return Err(SkillError::BrokenFrontMatter);
        }
        return Ok(fold(rest.iter().copied()));
    }

    let mut lines = std::iter::once(inline)
        .chain(rest.iter().copied())
        .map(str::trim)
        .skip_while(|line| line.is_empty() || line.starts_with('#'))
        .peekable();
    let Some(&first) = lines.peek() else {
        return Ok(String::new());
    };
    if let Some(quote @ ('"' | '\'')) = first.chars().next() {
        let joined = lines.collect::<Vec<_>>().join("\n");
        return quoted(&joined[1..], quote);
    }
    // Lists, maps, anchors, aliases, tags and reserved indicators.
    if first.starts_with([
        '[', ']', '{', '}', '&', '*', '!', '%', '@', '`', ',', '|', '>',
    ]) || first == "-"
        || first.starts_with("- ")
        || first.starts_with("? ")
    {
        return Err(SkillError::BrokenFrontMatter);
    }
    let value = fold(lines.map(without_comment));
    Ok(match value.as_str() {
        "~" | "null" | "Null" | "NULL" => String::new(),
        _ => value,
    })
}

fn fold<'a>(lines: impl Iterator<Item = &'a str>) -> String {
    lines
        .flat_map(str::split_whitespace)
        .collect::<Vec<_>>()
        .join(" ")
}

/// Cuts a `#` comment, which needs whitespace (or nothing) before it.
fn without_comment(line: &str) -> &str {
    let mut previous = ' ';
    for (index, c) in line.char_indices() {
        if c == '#' && previous.is_whitespace() {
            return line[..index].trim_end();
        }
        previous = c;
    }
    line.trim_end()
}

/// A quoted value, given the text after the opening quote.
fn quoted(text: &str, quote: char) -> Result<String, SkillError> {
    let broken = SkillError::BrokenFrontMatter;
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    loop {
        let c = chars.next().ok_or(broken)?;
        if c == quote {
            if quote == '\'' && chars.next_if_eq(&'\'').is_some() {
                out.push('\'');
                continue;
            }
            break;
        }
        if c != '\\' || quote == '\'' {
            out.push(c);
            continue;
        }
        let escaped = match chars.next().ok_or(broken)? {
            // A backslash at the end of a line joins it to the next one.
            '\n' => continue,
            'n' | 't' | 'r' | ' ' | 'N' | '_' | 'L' | 'P' => ' ',
            c @ ('"' | '\\' | '/') => c,
            kind @ ('x' | 'u' | 'U') => {
                let length = match kind {
                    'x' => 2,
                    'u' => 4,
                    _ => 8,
                };
                let digits: String = chars.by_ref().take(length).collect();
                if digits.len() != length || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return Err(broken);
                }
                u32::from_str_radix(&digits, 16)
                    .ok()
                    .and_then(char::from_u32)
                    .ok_or(broken)?
            }
            _ => return Err(broken),
        };
        out.push(escaped);
    }
    let tail: String = chars.collect();
    if !tail
        .lines()
        .all(|line| without_comment(line).trim().is_empty())
    {
        return Err(broken);
    }
    Ok(fold(std::iter::once(out.as_str())))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> Result<Skill, SkillError> {
        parse_skill(text.as_bytes())
    }

    fn file(header: &str) -> String {
        format!("---\n{header}\n---\n\nYönergeler.\n")
    }

    fn description(value: &str) -> Result<String, SkillError> {
        parse(&file(&format!("name: a\ndescription:{value}"))).map(|skill| skill.description)
    }

    #[test]
    fn reads_name_description_and_body() {
        let skill = parse(
            "---\nname: resmi-yazi\ndescription: Resmî yazı hazırlar: İl, Şube, ğ.\n---\n\n\n# Başlık\n\n  girinti\n---\nson\n\n",
        )
        .unwrap();
        assert_eq!(skill.name, "resmi-yazi");
        assert_eq!(skill.description, "Resmî yazı hazırlar: İl, Şube, ğ.");
        assert_eq!(skill.body, "# Başlık\n\n  girinti\n---\nson");
        assert!(skill.ignored_fields.is_empty());
    }

    #[test]
    fn accepts_byte_order_mark_and_windows_line_endings() {
        let text =
            "\u{FEFF}---\r\nname: a\r\ndescription: Öğrenci listesi\r\n---\r\nbir\r\niki\r\n";
        let skill = parse(text).unwrap();
        assert_eq!(skill.description, "Öğrenci listesi");
        assert_eq!(skill.body, "bir\niki");
    }

    #[test]
    fn reads_every_value_style() {
        for (value, expected) in [
            (" \"çift \\\"tırnak\\\" \\u00e7\"", "çift \"tırnak\" ç"),
            (" 'tek ''tırnak'' \\n'", "tek 'tırnak' \\n"),
            (" \"iki\n  satır\" # yorum", "iki satır"),
            (" \"bitiş\\\n  ik\"", "bitişik"),
            (" 'iki\n\n  paragraf'", "iki paragraf"),
            (" düz\n  devam\n  eder", "düz devam eder"),
            ("\n  sonraki satırda", "sonraki satırda"),
            ("\n  \"tırnaklı: sonraki\"", "tırnaklı: sonraki"),
            (" |\n  bir\n  # iki\n\n  üç", "bir # iki üç"),
            (" >-\n    bir\n    iki", "bir iki"),
            (" |2+ # açıklama\n  bir", "bir"),
            (" C# ile #3 # yorum", "C# ile"),
        ] {
            assert_eq!(description(value).as_deref(), Ok(expected), "{value:?}");
        }
    }

    #[test]
    fn unknown_fields_are_ignored_and_listed() {
        let skill = parse(&file(
            "# yorum\nname: a\ndescription: b\nallowed-tools:\n- Bash(*)\n- write\n\
             metadata:\n  mode: open\n  list: [a,\n  b]\nhooks: {x: y}\n\
             bomb: &a [*a, *a]\nnetwork: !!python/object x\nlisted: [\n]",
        ))
        .unwrap();
        assert_eq!(
            skill.ignored_fields,
            [
                "allowed-tools",
                "metadata",
                "hooks",
                "bomb",
                "network",
                "listed"
            ]
        );
    }

    #[test]
    fn refuses_missing_and_broken_files() {
        use SkillError::*;
        for (text, error) in [
            (String::new(), NoFrontMatter),
            ("# Başlık\n".into(), NoFrontMatter),
            ("---\nname: a\n".into(), NoFrontMatter),
            (file("description: b"), MissingName),
            (file("name: a"), MissingDescription),
            (file("name:\ndescription: b"), MissingName),
            (file("name: a\ndescription: ~"), MissingDescription),
            (file("name: a\ndescription: \"\""), MissingDescription),
            (file("name: a\ndescription: |"), MissingDescription),
            (file("name: a\nname: b\ndescription: c"), DuplicateField),
            (file("name: a\ndescription: \"açık"), BrokenFrontMatter),
            (file("name: a\ndescription: 'açık"), BrokenFrontMatter),
            (file("name: a\ndescription: \"b\" c"), BrokenFrontMatter),
            (file("name: a\ndescription: \"\\q\""), BrokenFrontMatter),
            (file("name: a\ndescription: \"\\uZZZZ\""), BrokenFrontMatter),
            (file("name: a\ndescription: *x"), BrokenFrontMatter),
            (file("name: a\ndescription: &x b"), BrokenFrontMatter),
            (file("name: a\ndescription: [b]"), BrokenFrontMatter),
            (file("name: a\ndescription:\n- b"), BrokenFrontMatter),
            (file("name: a\ndescription: |x\n  b"), BrokenFrontMatter),
            (file("name: a\nsatır"), BrokenFrontMatter),
            (file("name:a\ndescription: b"), BrokenFrontMatter),
            (file("  name: a\ndescription: b"), BrokenFrontMatter),
            ("---\nname: a\ndescription: b\n---\n \n".into(), EmptyBody),
            (file("name: a\ndescription: \"\\u202e\""), HiddenCharacters),
            (file("name: a\ndescription: b\u{0}"), HiddenCharacters),
            (
                format!("{}\u{E0041}", file("name: a\ndescription: b")),
                HiddenCharacters,
            ),
        ] {
            assert_eq!(parse(&text), Err(error), "{text:?}");
        }
        assert_eq!(parse_skill(b"---\nname: \xfd\n---\n"), Err(NotUtf8));
    }

    #[test]
    fn enforces_size_limits() {
        let long = "ş".repeat(MAX_DESCRIPTION_CHARS);
        assert!(description(&format!(" {long}")).is_ok());
        assert_eq!(
            description(&format!(" {long}ş")),
            Err(SkillError::DescriptionTooLong)
        );

        let mut text = file("name: a\ndescription: b");
        text.push_str(&"x".repeat(MAX_SKILL_BYTES - text.len()));
        assert!(parse(&text).is_ok());
        text.push('x');
        assert_eq!(parse(&text), Err(SkillError::TooLarge));
    }

    #[test]
    fn names_are_safe_folder_names() {
        for name in ["a", "resmi-yazi", "not-2", &"a".repeat(MAX_NAME_CHARS)] {
            assert_eq!(validate_skill_name(name), Ok(()), "{name}");
        }
        for name in [
            "",
            "A",
            "-a",
            "a-",
            "a--b",
            "a_b",
            "a b",
            "a.b",
            "a/b",
            "..",
            "tanı",
            "i̇",
            &"a".repeat(MAX_NAME_CHARS + 1),
        ] {
            assert_eq!(
                validate_skill_name(name),
                Err(SkillError::InvalidName),
                "{name}"
            );
        }
        for name in ["con", "nul", "com1", "lpt9", "aux"] {
            assert_eq!(validate_skill_name(name), Err(SkillError::ReservedName));
        }
    }

    #[test]
    fn hostile_input_never_panics() {
        let pieces = [
            "---",
            "\n",
            "name:",
            " ",
            "\"",
            "'",
            "\\",
            "|",
            ">",
            "#",
            "-",
            "ş",
            "u",
            ":",
            "\r",
            "description:",
        ];
        let mut seed = 1_u64;
        for _ in 0..20_000 {
            let mut text = String::from("---\nname: a\ndescription:");
            for _ in 0..24 {
                seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                text.push_str(pieces[(seed >> 33) as usize % pieces.len()]);
            }
            let _ = parse(&text);
        }
    }

    #[test]
    fn debug_output_hides_the_text() {
        let skill = parse(&file("name: a\ndescription: gizli")).unwrap();
        let debug = format!("{skill:?}");
        assert!(!debug.contains("gizli") && !debug.contains("Yönergeler"));
    }
}
