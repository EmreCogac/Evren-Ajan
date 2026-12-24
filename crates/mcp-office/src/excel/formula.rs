//! Just enough of the formula grammar to move and rename references.

use super::{CellRef, MAX_COL, MAX_ROW, column_name, column_number};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    /// A string literal, quotes included.
    Text,
    /// A quoted sheet name, quotes included.
    Quoted,
    /// A name, function, reference or number.
    Word,
    Space,
    Punct,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Token<'a> {
    pub kind: Kind,
    pub text: &'a str,
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '.' | '$' | '\\' | '?')
}

/// `None` when a quote is left open.
pub(super) fn tokens(formula: &str) -> Option<Vec<Token<'_>>> {
    let mut out = Vec::new();
    let mut rest = formula;
    while let Some(first) = rest.chars().next() {
        let (kind, len) = match first {
            '"' | '\'' => {
                // A doubled quote stands for itself.
                let mut at = 1;
                loop {
                    at += rest[at..].find(first)? + 1;
                    if rest[at..].starts_with(first) {
                        at += 1;
                    } else {
                        break;
                    }
                }
                let kind = if first == '"' {
                    Kind::Text
                } else {
                    Kind::Quoted
                };
                (kind, at)
            }
            c if is_word(c) => (Kind::Word, rest.find(|c| !is_word(c)).unwrap_or(rest.len())),
            c if c.is_whitespace() => (
                Kind::Space,
                rest.find(|c: char| !c.is_whitespace())
                    .unwrap_or(rest.len()),
            ),
            c => (Kind::Punct, c.len_utf8()),
        };
        let (text, tail) = rest.split_at(len);
        out.push(Token { kind, text });
        rest = tail;
    }
    Some(out)
}

/// The next token that is not a space.
pub(super) fn after<'a>(tokens: &[Token<'a>], at: usize) -> Option<Token<'a>> {
    tokens[at + 1..]
        .iter()
        .copied()
        .find(|t| t.kind != Kind::Space)
}

/// One side of a reference: a cell, a whole column or a whole row, with its
/// absolute markers.
#[derive(Clone, Copy)]
struct Part {
    col: Option<(bool, u32)>,
    row: Option<(bool, u32)>,
}

fn part(word: &str) -> Option<Part> {
    let (col_fixed, rest) = match word.strip_prefix('$') {
        Some(rest) => (true, rest),
        None => (false, word),
    };
    let letters = rest.bytes().take_while(u8::is_ascii_alphabetic).count();
    let (letters, rest) = rest.split_at(letters);
    let (row_fixed, digits) = match rest.strip_prefix('$') {
        Some(digits) => (true, digits),
        None => (false, rest),
    };
    let col = match letters {
        "" => None,
        _ => Some((col_fixed, column_number(letters)?)),
    };
    // Without letters the leading `$` belongs to the row.
    let row_fixed = row_fixed || (col.is_none() && col_fixed);
    let row = match digits {
        "" => None,
        _ if digits.bytes().all(|b| b.is_ascii_digit()) => Some((
            row_fixed,
            digits
                .parse()
                .ok()
                .filter(|row| (1..=MAX_ROW).contains(row))?,
        )),
        _ => return None,
    };
    (col.is_some() || row.is_some()).then_some(Part { col, row })
}

fn moved(value: (bool, u32), by: i64, max: u32) -> Option<(bool, u32)> {
    if value.0 {
        return Some(value);
    }
    let shifted = u32::try_from(i64::from(value.1) + by).ok()?;
    (1..=max).contains(&shifted).then_some((false, shifted))
}

fn shifted(part: Part, rows: i64, cols: i64) -> Option<String> {
    let mut out = String::new();
    if let Some(col) = part.col {
        let (fixed, col) = moved(col, cols, MAX_COL)?;
        if fixed {
            out.push('$');
        }
        out.push_str(&column_name(col));
    }
    if let Some(row) = part.row {
        let (fixed, row) = moved(row, rows, MAX_ROW)?;
        if fixed {
            out.push('$');
        }
        out.push_str(&row.to_string());
    }
    Some(out)
}

/// The formula as it reads when copied `rows` down and `cols` right.
pub(super) fn shift(formula: &str, rows: i64, cols: i64) -> Option<String> {
    let tokens = tokens(formula)?;
    let mut out = String::new();
    for (at, token) in tokens.iter().enumerate() {
        let next = after(&tokens, at).map(|t| t.text);
        let reference = (token.kind == Kind::Word && !matches!(next, Some("(" | "!")))
            .then(|| part(token.text))
            .flatten();
        // A lone column or row is only a reference next to a colon.
        let previous = tokens[..at]
            .iter()
            .rev()
            .find(|t| t.kind != Kind::Space)
            .map(|t| t.text);
        let in_range = next == Some(":") || previous == Some(":");
        match reference {
            Some(p) if CellRef::parse(token.text).is_some() || in_range => {
                out.push_str(&shifted(p, rows, cols).unwrap_or_else(|| "#REF!".to_owned()));
            }
            _ => out.push_str(token.text),
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shifts_only_relative_references() {
        let moved = |f| shift(f, 1, 1).unwrap();
        assert_eq!(moved("AVERAGE(C3:D3)"), "AVERAGE(D4:E4)");
        assert_eq!(moved("$A$1+A$1+$A1"), "$A$1+B$1+$A2");
        assert_eq!(moved("SUM(A:B)+SUM(1:2)"), "SUM(B:C)+SUM(2:3)");
        assert_eq!(moved("LOG10(A1)&\"A1\""), "LOG10(B2)&\"A1\"");
        assert_eq!(moved("'A1'!B2*2"), "'A1'!C3*2");
        assert_eq!(shift("A1", -1, 0).unwrap(), "#REF!");
        assert!(tokens("\"open").is_none());
    }
}
