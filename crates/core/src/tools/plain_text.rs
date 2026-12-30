//! What `write_file` and `edit_file` may write. A file the agent made is opened
//! with a double click, so only formats that show their text and do nothing
//! else are allowed, and a spreadsheet file may not hold formulas. Reading is
//! not affected.

use std::collections::HashMap;

use crate::tool::ToolError;

const ALLOWED: [&str; 11] = [
    "txt", "md", "csv", "tsv", "json", "xml", "yaml", "yml", "toml", "ini", "log",
];
/// Endings that may not come before the last one: `tutanak.exe.txt`.
const DISGUISES: [&str; 35] = [
    "bat", "cmd", "com", "cpl", "dll", "exe", "hta", "htm", "html", "jar", "js", "jse", "lnk",
    "msi", "pif", "ps1", "reg", "scr", "sh", "url", "vbe", "vbs", "wsf", "wsh", "desktop", "doc",
    "docx", "docm", "xls", "xlsx", "xlsm", "pptx", "pptm", "pdf", "svg",
];
/// XML that a double click would hand to Excel or a browser to act on.
const ACTIVE_XML: [&str; 6] = [
    "<?mso-",
    "<?xml-stylesheet",
    "<!entity",
    "www.w3.org/1999/xhtml",
    "www.w3.org/2000/svg",
    "urn:schemas-microsoft-com:",
];

const NOT_PLAIN_TEXT: &str = "Güvenlik için yalnızca düz metin dosyaları yazılabilir: txt, md, \
                              csv, tsv, json, xml, yaml, yml, toml, ini, log. Tablo için .xlsx \
                              çizelgesi, yazı için Word belgesi oluşturabilirim.";
const FORMULA: &str = "Bu CSV/TSV dosyasında tablo programının formül sayıp çalıştıracağı bir \
                       hücre var (=, @ ya da sayı olmayan + veya - ile başlıyor). Formül \
                       gerekiyorsa çizelge araçlarıyla .xlsx dosyası oluştur; yazıysa hücreye \
                       harfle ya da sayıyla başla.";
const ACTIVE: &str = "Bu XML, açıldığında tablo programını ya da tarayıcıyı harekete geçirecek \
                      bölümler içerdiği için yazılmadı. Yalnızca veri içeren XML ya da düz metin \
                      yazabilirim.";

/// The lower-case extension of the file `path` names, if it may be written.
pub(super) fn extension(path: &str) -> Result<&'static str, ToolError> {
    let refused = ToolError::Refused(NOT_PLAIN_TEXT);
    let name = path.rsplit(['/', '\\']).next().unwrap_or_default();
    // A colon names a hidden NTFS stream; Windows drops a final dot or space.
    if name.contains(':') || name.ends_with(['.', ' ']) {
        return Err(refused);
    }
    let name = name.to_ascii_lowercase();
    let (stem, last) = name.rsplit_once('.').ok_or(refused)?;
    let extension = ALLOWED.into_iter().find(|&e| e == last).ok_or(refused)?;
    let disguised = stem
        .split('.')
        .skip(1)
        .any(|part| DISGUISES.contains(&part.trim()));
    // Explorer acts on `desktop.ini`, also under its short name.
    let explorer = extension == "ini" && (stem == "desktop" || stem.contains('~'));
    if stem.is_empty() || disguised || explorer {
        return Err(refused);
    }
    Ok(extension)
}

/// Refuses content that would act when the file is opened. `old` is what an
/// edited file held: what was there already, unchanged, is not held against it.
pub(super) fn check(extension: &str, old: Option<&str>, new: &str) -> Result<(), ToolError> {
    let (found, why): (fn(&str) -> Vec<String>, _) = match extension {
        "csv" | "tsv" => (formulas, FORMULA),
        "xml" => (active_parts, ACTIVE),
        _ => return Ok(()),
    };
    let mut before: HashMap<String, usize> = HashMap::new();
    for item in old.map(found).unwrap_or_default() {
        *before.entry(item).or_default() += 1;
    }
    for item in found(new) {
        match before.get_mut(&item) {
            Some(left) if *left > 0 => *left -= 1,
            _ => return Err(ToolError::Refused(why)),
        }
    }
    Ok(())
}

fn active_parts(text: &str) -> Vec<String> {
    let lower = text.to_ascii_lowercase();
    let mut found: Vec<String> = ACTIVE_XML
        .iter()
        .flat_map(|part| lower.matches(part).map(str::to_owned))
        .collect();
    // A namespace spelled with character references would pass the list above.
    for (at, _) in lower.match_indices("xmlns") {
        let value = lower[at..].split(['"', '\'']).nth(1).unwrap_or_default();
        if value.contains('&') {
            found.push(value.to_owned());
        }
    }
    found
}

/// What may stand before the first character of a cell.
fn padding(c: char) -> bool {
    c.is_whitespace() || matches!(c, '"' | '\u{feff}')
}

/// Every cell a spreadsheet would run. The separator depends on the computer's
/// language, so a cell may start after any of them, also inside quotes.
fn formulas(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    // A first line `sep=x` would choose another separator.
    if text
        .trim_start_matches(padding)
        .to_ascii_lowercase()
        .starts_with("sep=")
    {
        found.push("sep=".to_owned());
    }
    let mut start = 0;
    for piece in text.split(['\n', '\r', ';', ',', '\t']) {
        let cell = piece.trim_start_matches(padding);
        let formula = match cell.chars().next() {
            Some('=' | '@' | '＝' | '＠') => true,
            Some('+' | '-' | '＋' | '－') => !is_plain_number(cell),
            _ => false,
        };
        if formula {
            let at = start + piece.len() - cell.len();
            found.push(whole_formula(text, start, at).to_owned());
        }
        // Every separator is one byte.
        start += piece.len() + 1;
    }
    found
}

/// A signed number or telephone number, or an empty marker like `-`. Without
/// letters, `!` or `|` nothing can be called or reached.
fn is_plain_number(cell: &str) -> bool {
    let cell = cell.trim_end_matches(padding);
    if cell.chars().all(|c| matches!(c, '-' | '+')) {
        return true;
    }
    let mut chars = cell.chars();
    let first = chars.next();
    let rest = chars.as_str();
    let rest = rest.strip_suffix("TL").unwrap_or(rest);
    matches!(first, Some('+' | '-'))
        && rest.contains(|c: char| c.is_ascii_digit())
        && rest
            .chars()
            .all(|c| c.is_ascii_digit() || c.is_whitespace() || ".()-%₺€$".contains(c))
}

/// The formula starting at `at`, in a cell that starts at `cell`: up to where
/// the cell ends, so that a change further inside it counts as a new one.
fn whole_formula(text: &str, cell: usize, at: usize) -> &str {
    let quoted = text[cell..at].contains('"');
    let (mut depth, mut quote) = (0_u32, None);
    let mut chars = text[at..].char_indices().peekable();
    while let Some((offset, c)) = chars.next() {
        let ends = if quoted {
            // In a quoted cell `""` is a quote; a single one closes it.
            c == '"' && chars.next_if(|&(_, next)| next == '"').is_none()
        } else {
            match (quote, c) {
                (Some(open), c) if c == open => quote = None,
                (Some(_), _) => {}
                (None, '"' | '\'') => quote = Some(c),
                (None, '(') => depth += 1,
                (None, ')') => depth = depth.saturating_sub(1),
                _ => {}
            }
            matches!(c, '\n' | '\r')
                || (quote.is_none() && depth == 0 && matches!(c, ';' | ',' | '\t'))
        };
        if ends {
            return &text[at..at + offset];
        }
    }
    &text[at..]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_text_names_are_accepted() {
        for name in [
            "a.txt",
            "NOTLAR.TXT",
            "klasör/liste.Csv",
            "toplanti.27.12.md",
            "a.bat/b.json",
            r"x\ayar.ini",
            "v1.2 rapor.log",
        ] {
            assert!(extension(name).is_ok(), "{name}");
        }
        for name in [
            "a",
            "a/",
            ".txt",
            "a.bat",
            "a.BaT",
            "a.Hta",
            "a.vbs",
            "a.lnk",
            "a.exe",
            "a.ps1",
            "a.docm",
            "a.xlsx",
            "a.html",
            "a.url",
            "a.sh",
            "a.txt.bat",
            "a.bat.txt",
            "a.EXE .txt",
            "a.bat.",
            "a.bat ",
            "a.txt.",
            "a.txt ",
            "a.bat:b.txt",
            "a.txt::$DATA",
            "a.ｔｘｔ",
            "a.txt\u{200b}",
            "Desktop.ini",
            "DESKTO~1.INI",
        ] {
            assert_eq!(
                extension(name),
                Err(ToolError::Refused(NOT_PLAIN_TEXT)),
                "{name}"
            );
        }
    }

    #[test]
    fn a_spreadsheet_file_holds_no_formulas() {
        for text in [
            "=1+1",
            "a;=1+1",
            "a,@SUM(A1)",
            "a\t=cmd|' /C calc'!A0",
            "a\r=1",
            "\u{feff}=1",
            "a;\"=1\"",
            "a; \" =1",
            "\"x,=1\"",
            "-2+3",
            "+A1",
            "-cmd|'/c calc'!A0",
            "- madde",
            "＝1",
            "sep=|\na|b",
        ] {
            assert_eq!(
                check("csv", None, text),
                Err(ToolError::Refused(FORMULA)),
                "{text:?}"
            );
        }
        for text in [
            "Ad;Not\nAli;-5\nVeli;+3,5",
            "+90 312 123 45 67;+90 (532) 000-00-00",
            "-1.250,00 TL;-%5;-;--",
            "a=b;x@example.com;3-5",
        ] {
            assert_eq!(check("tsv", None, text), Ok(()), "{text:?}");
        }
        assert_eq!(check("txt", None, "- madde\n=1"), Ok(()));
    }

    #[test]
    fn an_edit_is_not_blamed_for_what_was_there() {
        let old = "a;=TOPLA(1,2);b\n\"=X(\"\"u\"\")\";c";
        for new in [
            "z;=TOPLA(1,2);y\n\"=X(\"\"u\"\")\";c",
            "\"=X(\"\"u\"\")\";d\na;=TOPLA(1,2)",
        ] {
            assert_eq!(check("csv", Some(old), new), Ok(()), "{new}");
        }
        for new in [
            "a;=TOPLA(1,3);b",
            "a;=TOPLA(1,2)&X();b",
            "\"=X(\"\"v\"\")\";c",
            "a;=TOPLA(1,2);=TOPLA(1,2)",
        ] {
            assert!(check("csv", Some(old), new).is_err(), "{new}");
        }
    }

    #[test]
    fn xml_that_would_act_is_refused() {
        for text in [
            "<?mso-application progid=\"Excel.Sheet\"?><a/>",
            "<?xml-stylesheet href=\"a.xsl\"?><a/>",
            "<a xmlns=\"http://www.w3.org/1999/XHTML\"/>",
            "<a xmlns:s='http://www.w3.org/2000/svg'/>",
            "<a xmlns=\"&#104;ttp://x\"/>",
        ] {
            assert_eq!(
                check("xml", None, text),
                Err(ToolError::Refused(ACTIVE)),
                "{text}"
            );
        }
        let data =
            "<?xml version=\"1.0\"?><liste xmlns=\"urn:okul\"><ad>Ali &amp; Veli</ad></liste>";
        assert_eq!(check("xml", None, data), Ok(()));
    }
}
