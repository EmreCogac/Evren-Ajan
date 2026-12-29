//! What may never be kept in memory, shared by the memory tools and the
//! screens that edit records. Phone numbers and e-mail addresses are allowed:
//! office work needs them, the user sees the exact text before it is saved, and
//! they are masked on the way to the model like any other text.

use evren_masking::engine::Session;

use crate::text::is_hidden;

pub(crate) const TCKN_REFUSED: &str = "Bu metinde TC kimlik numarası var. Hafızaya kimlik numarası, IBAN ve API anahtarı kaydedilmez. Numarayı çıkarıp tekrar dene.";
pub(crate) const IBAN_REFUSED: &str = "Bu metinde IBAN var. Hafızaya kimlik numarası, IBAN ve API anahtarı kaydedilmez. IBAN'ı çıkarıp tekrar dene.";
pub(crate) const KEY_REFUSED: &str = "Bu metinde API anahtarı var. Hafızaya kimlik numarası, IBAN ve API anahtarı kaydedilmez. Anahtarı çıkarıp tekrar dene.";

/// The reason to show the user when `text` must not be stored.
pub fn check_storable(text: &str) -> Result<(), &'static str> {
    if holds_api_key(text) {
        return Err(KEY_REFUSED);
    }
    let masked = Session::new().mask(text);
    // A code the text already had is replaced, so only new ones add to these.
    let found = |label: &str| masked.matches(label).count() > text.matches(label).count();
    if found("[[TCKN_") {
        Err(TCKN_REFUSED)
    } else if found("[[IBAN_") {
        Err(IBAN_REFUSED)
    } else {
        Ok(())
    }
}

/// Looks for a key prefix also when it is split by spaces, line breaks,
/// punctuation or invisible characters, or written full-width or JSON-escaped.
fn holds_api_key(text: &str) -> bool {
    let mut folded = String::with_capacity(text.len());
    let mut rest = text.chars();
    while let Some(mut c) = rest.next() {
        if c == '\\' {
            let mut ahead = rest.clone();
            if ahead.next() == Some('u') {
                let digits: String = ahead.by_ref().take(4).collect();
                if let Some(decoded) = u32::from_str_radix(&digits, 16)
                    .ok()
                    .and_then(char::from_u32)
                {
                    c = decoded;
                    rest = ahead;
                }
            }
        }
        if let '\u{FF01}'..='\u{FF5E}' = c {
            c = char::from_u32(u32::from(c) - 0xFEE0).unwrap_or(c);
        }
        if (c.is_alphanumeric() || c == '_') && !is_hidden(c) {
            folded.push(c.to_ascii_lowercase());
        }
    }
    folded.contains("evren_llm_") || folded.contains("evren_plt_")
}
