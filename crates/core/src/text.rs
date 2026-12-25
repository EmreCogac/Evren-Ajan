//! Lossless text conversion for file tools. Callers handle permissions and I/O.

use std::{borrow::Cow, error::Error, fmt, str};

use encoding_rs::WINDOWS_1254;

const UTF8_BOM: &[u8] = b"\xef\xbb\xbf";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextEncoding {
    Utf8,
    Utf8Bom,
    Windows1254,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextError {
    UnsupportedEncoding,
    BinaryData,
    UnrepresentableEdit,
}

impl fmt::Display for TextError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::UnsupportedEncoding => "Dosyanın metin kodlaması desteklenmiyor.",
            Self::BinaryData => "Dosya düz metin olarak işlenemiyor.",
            Self::UnrepresentableEdit => "Düzenleme dosyanın metin kodlamasıyla kaydedilemiyor.",
        })
    }
}

impl Error for TextError {}

#[derive(Clone, Copy)]
enum LineEndings {
    Lf,
    CrLf,
    Preserve,
}

/// A decoded document with the format information needed to encode edits.
pub struct DecodedText<'a> {
    text: Cow<'a, str>,
    encoding: TextEncoding,
    line_endings: LineEndings,
}

impl fmt::Debug for DecodedText<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DecodedText")
            .field("encoding", &self.encoding)
            .finish_non_exhaustive()
    }
}

impl<'a> DecodedText<'a> {
    /// Prefers a UTF-8 BOM, then strictly valid UTF-8, then Windows-1254.
    ///
    /// BOM-less legacy encodings can share byte sequences. The fallback accepts
    /// only Windows-1254 text that passes control-character screening.
    pub fn decode(bytes: &'a [u8]) -> Result<Self, TextError> {
        let (text, encoding) = if let Some(body) = bytes.strip_prefix(UTF8_BOM) {
            let text = str::from_utf8(body).map_err(|_| TextError::UnsupportedEncoding)?;
            (Cow::Borrowed(text), TextEncoding::Utf8Bom)
        } else if has_unsupported_bom(bytes) {
            return Err(TextError::UnsupportedEncoding);
        } else if let Ok(text) = str::from_utf8(bytes) {
            (Cow::Borrowed(text), TextEncoding::Utf8)
        } else {
            let text = WINDOWS_1254
                .decode_without_bom_handling_and_without_replacement(bytes)
                .ok_or(TextError::UnsupportedEncoding)?;
            (text, TextEncoding::Windows1254)
        };

        if has_disallowed_controls(&text) {
            return Err(TextError::BinaryData);
        }
        let line_endings = LineEndings::detect(&text);
        Ok(Self {
            text,
            encoding,
            line_endings,
        })
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn encoding(&self) -> TextEncoding {
        self.encoding
    }

    /// Retains the original encoding and BOM. Uniform LF or CRLF line endings
    /// also apply to newly inserted lines. For mixed endings or a source with
    /// no line endings, the edit's line endings are kept as supplied.
    pub fn encode(&self, edited: &str) -> Result<Vec<u8>, TextError> {
        if has_disallowed_controls(edited) {
            return Err(TextError::BinaryData);
        }
        let text = self.line_endings.apply(edited);
        let bytes = match self.encoding {
            TextEncoding::Utf8 => text.as_bytes().to_vec(),
            TextEncoding::Utf8Bom => [UTF8_BOM, text.as_bytes()].concat(),
            TextEncoding::Windows1254 => {
                let (bytes, _, had_errors) = WINDOWS_1254.encode(&text);
                // A subsequent read prefers UTF-8. Reject ambiguous edits
                // that would reopen as different text.
                if had_errors
                    || str::from_utf8(&bytes).is_ok_and(|decoded| decoded != text.as_ref())
                {
                    return Err(TextError::UnrepresentableEdit);
                }
                bytes.into_owned()
            }
        };
        if self.encoding != TextEncoding::Utf8Bom
            && (bytes.starts_with(UTF8_BOM) || has_unsupported_bom(&bytes))
        {
            return Err(TextError::UnrepresentableEdit);
        }
        Ok(bytes)
    }
}

impl LineEndings {
    fn detect(text: &str) -> Self {
        let mut has_lf = false;
        let mut has_crlf = false;
        for line in text.split_inclusive('\n') {
            let content = if let Some(content) = line.strip_suffix("\r\n") {
                has_crlf = true;
                content
            } else if let Some(content) = line.strip_suffix('\n') {
                has_lf = true;
                content
            } else {
                line
            };
            if content.contains('\r') || (has_lf && has_crlf) {
                return Self::Preserve;
            }
        }
        match (has_lf, has_crlf) {
            (true, false) => Self::Lf,
            (false, true) => Self::CrLf,
            _ => Self::Preserve,
        }
    }

    fn apply(self, text: &str) -> Cow<'_, str> {
        match self {
            Self::Preserve => Cow::Borrowed(text),
            Self::Lf if !text.contains("\r\n") => Cow::Borrowed(text),
            Self::Lf => Cow::Owned(text.replace("\r\n", "\n")),
            Self::CrLf => {
                let mut normalized = String::with_capacity(text.len());
                for line in text.split_inclusive('\n') {
                    if let Some(content) = line.strip_suffix('\n') {
                        normalized.push_str(content.strip_suffix('\r').unwrap_or(content));
                        normalized.push_str("\r\n");
                    } else {
                        normalized.push_str(line);
                    }
                }
                Cow::Owned(normalized)
            }
        }
    }
}

pub(crate) fn has_disallowed_controls(text: &str) -> bool {
    text.chars()
        .any(|c| c.is_control() && !matches!(c, '\t' | '\n' | '\r'))
}

/// How a hidden character is written out for the user.
pub(crate) fn spelled(c: char) -> String {
    format!("<U+{:04X}>", u32::from(c))
}

/// Characters a screen does not show, or that reorder what it does show.
/// Tabs and newlines are ordinary text.
pub fn is_hidden(c: char) -> bool {
    (c.is_control() && !matches!(c, '\t' | '\n'))
        || matches!(
            c,
            '\u{00AD}'
                | '\u{034F}'
                | '\u{061C}'
                | '\u{115F}'
                | '\u{1160}'
                | '\u{17B4}'
                | '\u{17B5}'
                | '\u{180B}'..='\u{180F}'
                | '\u{200B}'..='\u{200F}'
                | '\u{2028}'..='\u{202E}'
                | '\u{2060}'..='\u{206F}'
                | '\u{3164}'
                | '\u{FE00}'..='\u{FE0F}'
                | '\u{FEFF}'
                | '\u{FFA0}'
                | '\u{FFF0}'..='\u{FFFB}'
                | '\u{1BCA0}'..='\u{1BCA3}'
                | '\u{1D173}'..='\u{1D17A}'
                // Tags and more variation selectors, which can carry hidden text.
                | '\u{E0000}'..='\u{E0FFF}'
        )
}

fn has_unsupported_bom(bytes: &[u8]) -> bool {
    matches!(
        bytes,
        [0xfe, 0xff, ..]  // UTF-16 BE
            | [0xff, 0xfe, ..] // UTF-16 LE or UTF-32 LE
            | [0, 0, 0xfe, 0xff, ..] // UTF-32 BE
            | [b'+', b'/', b'v', b'8' | b'9' | b'+' | b'/', ..] // UTF-7
            | [0xf7, 0x64, 0x4c, ..] // UTF-1
            | [0xdd, 0x73, 0x66, 0x73, ..] // UTF-EBCDIC
            | [0x0e, 0xfe, 0xff, ..] // SCSU
            | [0xfb, 0xee, 0x28, ..] // BOCU-1
            | [0x84, 0x31, 0x95, 0x33, ..] // GB18030
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_turkish_text_in_each_encoding_and_line_ending() {
        for ending in ["\n", "\r\n"] {
            let text = format!("İıĞğŞşÇçÖöÜü{ending}İkinci satır{ending}");
            let legacy = [
                &b"\xdd\xfd\xd0\xf0\xde\xfe\xc7\xe7\xd6\xf6\xdc\xfc"[..],
                ending.as_bytes(),
                b"\xddkinci sat\xfdr",
                ending.as_bytes(),
            ]
            .concat();
            for (encoding, bytes) in [
                (TextEncoding::Utf8, text.as_bytes().to_vec()),
                (TextEncoding::Utf8Bom, [UTF8_BOM, text.as_bytes()].concat()),
                (TextEncoding::Windows1254, legacy),
            ] {
                let document = DecodedText::decode(&bytes).unwrap();
                assert_eq!(document.text(), text);
                assert_eq!(document.encoding(), encoding);
                assert_eq!(document.encode(document.text()).unwrap(), bytes);

                let edited = document.encode("Ç\nş\r\nÖ").unwrap();
                let edited = DecodedText::decode(&edited).unwrap();
                assert_eq!(edited.encoding(), encoding);
                assert_eq!(edited.text(), format!("Ç{ending}ş{ending}Ö"));
            }
        }
    }

    #[test]
    fn handles_mixed_line_endings_and_documents_without_line_endings() {
        for (input, edited) in [
            ("bir\r\niki\nüç\rdört", "yeni\r\niki\nüç\rdört"),
            ("bir", "yeni\r\nsatır"),
            ("", ""),
        ] {
            let document = DecodedText::decode(input.as_bytes()).unwrap();
            assert_eq!(document.encode(document.text()).unwrap(), input.as_bytes());
            assert_eq!(document.encode(edited).unwrap(), edited.as_bytes());
        }
        let bom_only = DecodedText::decode(UTF8_BOM).unwrap();
        assert_eq!(bom_only.text(), "");
        assert_eq!(bom_only.encode("").unwrap(), UTF8_BOM);
    }

    #[test]
    fn resolves_ambiguous_bytes_in_favor_of_utf8() {
        let ascii = DecodedText::decode(b"Merhaba").unwrap();
        assert_eq!(ascii.encoding(), TextEncoding::Utf8);

        let ambiguous = DecodedText::decode(b"\xc3\xa9").unwrap();
        assert_eq!(ambiguous.text(), "é");
        assert_eq!(ambiguous.encoding(), TextEncoding::Utf8);

        let legacy = DecodedText::decode(b"\xfd").unwrap();
        assert_eq!(legacy.encoding(), TextEncoding::Windows1254);
        assert_eq!(legacy.encode("a").unwrap(), b"a");
        assert_eq!(
            legacy.encode("\u{00c3}\u{00a9}"),
            Err(TextError::UnrepresentableEdit)
        );
    }

    #[test]
    fn rejects_unsupported_boms_invalid_bom_payloads_and_binary_data() {
        for bytes in [
            &b"\xff\xfe\0\0"[..],
            b"\0\0\xfe\xff",
            b"\xff\xfeS\0",
            b"\xfe\xff\0S",
            b"+/v8-bilinmeyen",
            b"\x84\x31\x95\x33",
            b"\xef\xbb\xbf\xfd",
        ] {
            assert_eq!(
                DecodedText::decode(bytes).unwrap_err(),
                TextError::UnsupportedEncoding
            );
        }
        for bytes in [
            &b"PNG\0"[..],
            b"PK\x03\x04",
            b"\xc2\x81",
            b"\x81",
            b"\xef\xbb\xbf\0",
        ] {
            assert!(matches!(
                DecodedText::decode(bytes).unwrap_err(),
                TextError::BinaryData | TextError::UnsupportedEncoding
            ));
        }
    }

    #[test]
    fn rejects_lossy_or_binary_edits_without_exposing_data() {
        let document = DecodedText::decode(b"gizli\xfd").unwrap();
        assert_eq!(
            document.encode("gizli🙂"),
            Err(TextError::UnrepresentableEdit)
        );
        assert_eq!(document.encode("gizli\0"), Err(TextError::BinaryData));
        assert!(!format!("{document:?}").contains("gizli"));
        assert!(!TextError::UnrepresentableEdit.to_string().contains("gizli"));

        let utf8 = DecodedText::decode(b"abc").unwrap();
        for edited in ["\u{feff}abc", "+/v8-abc"] {
            assert_eq!(utf8.encode(edited), Err(TextError::UnrepresentableEdit));
        }
    }
}
