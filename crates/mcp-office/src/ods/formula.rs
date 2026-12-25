//! Translation between the English formula form used by the tools and
//! OpenFormula, and rewriting of sheet names inside references.

use super::{CellRef, OdsError, column_number};

/// Functions a written formula may call. Anything else is refused, which keeps
/// out calls that reach the network, other files or macros.
const FUNCTIONS: &str = "ABS ACOS ACOSH AND ASIN ASINH ATAN ATAN2 ATANH AVEDEV AVERAGE AVERAGEA \
    AVERAGEIF AVERAGEIFS CEILING CHAR CHOOSE CLEAN CODE COLUMN COLUMNS COMBIN CONCAT CONCATENATE \
    CORREL COS COSH COUNT COUNTA COUNTBLANK COUNTIF COUNTIFS DATE DATEDIF DATEVALUE DAY DAYS \
    DEGREES EDATE EOMONTH EVEN EXACT EXP FACT FALSE FIND FIXED FLOOR FV GCD HLOOKUP HOUR IF \
    IFERROR IFNA IFS INDEX INT IPMT IRR ISBLANK ISERR ISERROR ISEVEN ISLOGICAL ISNA \
    ISNONTEXT ISNUMBER ISODD ISOWEEKNUM ISTEXT LARGE LCM LEFT LEN LN LOG LOG10 LOOKUP LOWER \
    MATCH MAX MAXA MAXIFS MEDIAN MID MIN MINA MINIFS MINUTE MOD MODE MONTH MROUND NETWORKDAYS \
    NOT NOW NPER NPV ODD OFFSET OR PERCENTILE PERCENTRANK PERMUT PI PMT POWER PPMT PRODUCT \
    PROPER PV QUARTILE QUOTIENT RADIANS RAND RANDBETWEEN RANK RATE REPLACE REPT RIGHT ROMAN \
    ROUND ROUNDDOWN ROUNDUP ROW ROWS SEARCH SECOND SIGN SIN SINH SLOPE SMALL SQRT STDEV STDEVP \
    SUBSTITUTE SUBTOTAL SUM SUMIF SUMIFS SUMPRODUCT SUMSQ SWITCH T TAN TANH TEXT TEXTJOIN TIME \
    TIMEVALUE TODAY TRANSPOSE TRIM TRUE TRUNC TYPE UPPER VALUE VAR VARP VLOOKUP WEEKDAY WEEKNUM \
    WORKDAY XLOOKUP XOR YEAR YEARFRAC";

/// Functions that OpenFormula files name with a vendor prefix.
const PREFIXED: &str = "CEILING CONCAT FLOOR IFS MAXIFS MINIFS SWITCH TEXTJOIN XLOOKUP";
const PREFIX: &str = "COM.MICROSOFT.";

const BAD: OdsError = OdsError::Refused(
    "Formül anlaşılamadı. İngilizce işlev adları ve ayırıcı olarak virgül kullan, \
     örneğin =AVERAGE(C3:D3).",
);
const UNKNOWN: OdsError = OdsError::Refused(
    "Formüldeki bir işlev veya ad desteklenmiyor. Ağa, başka dosyaya veya makroya erişen \
     işlevler güvenlik nedeniyle yazılamaz.",
);
const OUTSIDE: OdsError = OdsError::Refused("Formül başka bir dosyaya veya adrese başvuramaz.");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Text,
    Quoted,
    Word,
    Space,
    Punct,
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '.' | '$')
}

/// Where the quoted string starting `text` ends. A doubled quote stands for
/// itself.
fn quoted_len(text: &str) -> Option<usize> {
    let quote = text.chars().next()?;
    let mut at = 1;
    loop {
        at += text[at..].find(quote)? + 1;
        if !text[at..].starts_with(quote) {
            return Some(at);
        }
        at += 1;
    }
}

fn tokens(formula: &str) -> Option<Vec<(Kind, &str)>> {
    let mut out = Vec::new();
    let mut rest = formula;
    while let Some(first) = rest.chars().next() {
        let (kind, len) = match first {
            '"' => (Kind::Text, quoted_len(rest)?),
            '\'' => (Kind::Quoted, quoted_len(rest)?),
            c if is_word(c) => (Kind::Word, rest.find(|c| !is_word(c)).unwrap_or(rest.len())),
            c if c.is_whitespace() => (
                Kind::Space,
                rest.find(|c: char| !c.is_whitespace())
                    .unwrap_or(rest.len()),
            ),
            c => (Kind::Punct, c.len_utf8()),
        };
        let (text, tail) = rest.split_at(len);
        out.push((kind, text));
        rest = tail;
    }
    Some(out)
}

fn quote_sheet(name: &str) -> String {
    format!("'{}'", name.replace('\'', "''"))
}

#[derive(Clone, Copy, PartialEq)]
enum Side {
    Cell,
    Column,
    Row,
}

fn side(word: &str) -> Option<Side> {
    if CellRef::parse(word).is_some() {
        return Some(Side::Cell);
    }
    let bare = word.strip_prefix('$').unwrap_or(word);
    if column_number(bare).is_some() {
        Some(Side::Column)
    } else if !bare.is_empty() && bare.bytes().all(|b| b.is_ascii_digit()) {
        Some(Side::Row)
    } else {
        None
    }
}

/// The OpenFormula text, without the `of:=` marker, of a formula typed the way
/// it is typed into Excel. `sheets` and `names` are the ones the file has.
pub(super) fn to_open(
    input: &str,
    sheets: &[String],
    names: &[String],
) -> Result<String, OdsError> {
    let input = input.trim();
    let input = input.strip_prefix('=').unwrap_or(input);
    if input.is_empty() || input.len() > 8192 {
        return Err(BAD);
    }
    let all = tokens(input).ok_or(BAD)?;
    let mut out = String::new();
    // Open brackets: true for a function call, false for grouping.
    let mut open: Vec<bool> = Vec::new();
    let mut braces = false;
    let mut operand = false;
    let mut at = 0;
    let text_at = |i: usize| all.get(i).map(|t| t.1);
    while at < all.len() {
        let (kind, text) = all[at];
        let next = text_at(at + 1);
        match kind {
            Kind::Space => {
                let follows = all.get(at + 1);
                let starts_operand = follows.is_some_and(|(kind, text)| {
                    matches!(kind, Kind::Word | Kind::Quoted | Kind::Text) || *text == "("
                });
                // A space between two operands is Excel's intersection.
                if operand && starts_operand {
                    return Err(BAD);
                }
                out.push_str(text);
            }
            Kind::Text => {
                if operand {
                    return Err(BAD);
                }
                if text.contains("://") || text.starts_with("\"\\\\") {
                    return Err(OUTSIDE);
                }
                out.push_str(text);
                operand = true;
            }
            Kind::Word | Kind::Quoted if next == Some("!") => {
                if operand {
                    return Err(BAD);
                }
                let name = match kind {
                    Kind::Quoted => text[1..text.len() - 1].replace("''", "'"),
                    _ => text.to_owned(),
                };
                let sheet = sheets
                    .iter()
                    .find(|s| s.to_lowercase() == name.to_lowercase())
                    .ok_or(OdsError::NoSheet)?;
                let sheet = format!("${}", quote_sheet(sheet));
                at = reference(&all, at + 2, &sheet, &mut out)?;
                operand = true;
                continue;
            }
            Kind::Quoted => return Err(BAD),
            Kind::Word if next == Some("(") => {
                if operand {
                    return Err(BAD);
                }
                let name = text.to_ascii_uppercase();
                if !text.is_ascii() || !FUNCTIONS.split_whitespace().any(|f| f == name) {
                    return Err(UNKNOWN);
                }
                if PREFIXED.split_whitespace().any(|f| f == name) {
                    out.push_str(PREFIX);
                }
                out.push_str(&name);
                out.push('(');
                open.push(true);
                at += 2;
                continue;
            }
            Kind::Word => {
                if operand {
                    return Err(BAD);
                }
                operand = true;
                let range = next == Some(":");
                let is_reference = match side(text) {
                    Some(Side::Cell) => true,
                    Some(_) => range,
                    None => false,
                };
                if is_reference {
                    at = reference(&all, at, "", &mut out)?;
                    continue;
                }
                let upper = text.to_ascii_uppercase();
                if upper == "TRUE" || upper == "FALSE" {
                    out.push_str(&upper);
                    out.push_str("()");
                } else if (text.starts_with(|c: char| c.is_ascii_digit() || c == '.')
                    && text
                        .chars()
                        .all(|c| c.is_ascii_digit() || ".eE".contains(c)))
                    || names
                        .iter()
                        .any(|n| n.to_lowercase() == text.to_lowercase())
                {
                    out.push_str(text);
                } else {
                    return Err(UNKNOWN);
                }
            }
            Kind::Punct => {
                operand = false;
                match text {
                    "(" => {
                        open.push(false);
                        out.push('(');
                    }
                    ")" => {
                        open.pop().ok_or(BAD)?;
                        out.push(')');
                        operand = true;
                    }
                    "{" if !braces => {
                        braces = true;
                        out.push('{');
                    }
                    "}" if braces => {
                        braces = false;
                        operand = true;
                        out.push('}');
                    }
                    "," if braces => out.push(';'),
                    ";" if braces => out.push('|'),
                    "," if open.last() == Some(&true) => out.push(';'),
                    "+" | "-" | "*" | "/" | "^" | "&" | "=" | "<" | ">" => out.push_str(text),
                    "%" => {
                        out.push('%');
                        operand = true;
                    }
                    "#" => {
                        let rest: String = all[at..].iter().map(|t| t.1).collect();
                        let error = ["#N/A", "#DIV/0!", "#VALUE!", "#REF!", "#NAME?", "#NUM!"]
                            .into_iter()
                            .find(|e| rest.to_ascii_uppercase().starts_with(e))
                            .ok_or(BAD)?;
                        let mut used = 0;
                        while used < error.len() {
                            used += all[at].1.len();
                            at += 1;
                        }
                        out.push_str(error);
                        operand = true;
                        continue;
                    }
                    _ => return Err(BAD),
                }
            }
        }
        at += 1;
    }
    if !open.is_empty() || braces {
        return Err(BAD);
    }
    Ok(out)
}

/// Writes the reference starting at token `at` and returns the token after it.
fn reference(
    all: &[(Kind, &str)],
    at: usize,
    sheet: &str,
    out: &mut String,
) -> Result<usize, OdsError> {
    let &(Kind::Word, first) = all.get(at).ok_or(BAD)? else {
        return Err(BAD);
    };
    let kind = side(first).ok_or(BAD)?;
    let first = first.to_ascii_uppercase();
    if all.get(at + 1).map(|t| t.1) != Some(":") {
        if kind != Side::Cell {
            return Err(BAD);
        }
        out.push_str(&format!("[{sheet}.{first}]"));
        return Ok(at + 1);
    }
    let &(Kind::Word, second) = all.get(at + 2).ok_or(BAD)? else {
        return Err(BAD);
    };
    if side(second) != Some(kind) || all.get(at + 3).is_some_and(|t| t.1 == "!") {
        return Err(BAD);
    }
    out.push_str(&format!(
        "[{sheet}.{first}:.{}]",
        second.to_ascii_uppercase()
    ));
    Ok(at + 3)
}

/// The sheet name a reference part starts with, as written, and its length.
/// Returns `None` unless a `.` follows.
fn sheet_prefix(text: &str) -> Option<(String, usize)> {
    let (name, len) = if text.starts_with('\'') {
        let len = quoted_len(text)?;
        (text[1..len - 1].replace("''", "'"), len)
    } else {
        let len = text.find(|c: char| " .'[]:$;(),#".contains(c))?;
        (text[..len].to_owned(), len)
    };
    (!name.is_empty() && text[len..].starts_with('.')).then_some((name, len))
}

/// Replaces the sheet `old` with `new` where `value` refers to it. With
/// `bracketed`, only inside `[...]`, as in formulas; otherwise the value is a
/// list of addresses.
pub(super) fn rename_sheet(value: &str, old: &str, new: &str, bracketed: bool) -> String {
    let old = old.to_lowercase();
    let mut out = String::new();
    let mut rest = value;
    let mut inside = !bracketed;
    let mut boundary = !bracketed;
    while let Some(c) = rest.chars().next() {
        if boundary && inside {
            let dollar = usize::from(c == '$');
            if let Some((name, len)) = sheet_prefix(&rest[dollar..])
                && name.to_lowercase() == old
            {
                out.push_str(&rest[..dollar]);
                out.push_str(&quote_sheet(new));
                rest = &rest[dollar + len..];
                boundary = false;
                continue;
            }
        }
        // Skip strings, and quoted names that did not match.
        if (c == '"' || c == '\'')
            && let Some(len) = quoted_len(rest)
        {
            out.push_str(&rest[..len]);
            rest = &rest[len..];
            boundary = false;
            continue;
        }
        match c {
            '[' if bracketed => inside = true,
            ']' if bracketed => inside = false,
            _ => {}
        }
        boundary = c == '[' || c == ':' || (!bracketed && (c == ' ' || c == ';'));
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    out
}

/// `[$'Sheet'.A1:.B2]` without the brackets, as Excel writes it.
fn english_reference(text: &str) -> String {
    let mut parts = Vec::new();
    let mut rest = text;
    loop {
        let part = rest.strip_prefix('$').unwrap_or(rest);
        let (sheet, part) = match sheet_prefix(part) {
            Some((name, len)) => (Some(name), &part[len..]),
            None => (None, rest),
        };
        let part = part.strip_prefix('.').unwrap_or(part);
        let end = part.find(':').unwrap_or(part.len());
        let prefix = sheet.map_or_else(String::new, |name| {
            if name.chars().all(|c| c.is_alphanumeric() || c == '_') {
                format!("{name}!")
            } else {
                format!("{}!", quote_sheet(&name))
            }
        });
        parts.push(format!("{prefix}{}", &part[..end]));
        match part.get(end + 1..) {
            Some(tail) => rest = tail,
            None => break,
        }
    }
    parts.join(":")
}

/// A stored formula in the form the tools use. Unknown dialects are shown as
/// they are.
pub(super) fn to_english(stored: &str) -> String {
    let Some(mut rest) = stored.strip_prefix("of:=") else {
        return stored.to_owned();
    };
    let mut out = String::new();
    let mut braces = false;
    while let Some(c) = rest.chars().next() {
        let mut used = c.len_utf8();
        match c {
            '"' => {
                used = quoted_len(rest).unwrap_or(rest.len());
                out.push_str(&rest[..used]);
            }
            '[' => {
                let mut end = 1;
                while let Some(next) = rest[end..].chars().next() {
                    match next {
                        ']' => break,
                        '\'' => end += quoted_len(&rest[end..]).unwrap_or(1),
                        _ => end += next.len_utf8(),
                    }
                }
                out.push_str(&english_reference(&rest[1..end.min(rest.len())]));
                used = (end + 1).min(rest.len());
            }
            '{' => {
                braces = true;
                out.push(c);
            }
            '}' => {
                braces = false;
                out.push(c);
            }
            ';' => out.push(','),
            '|' if braces => out.push(';'),
            _ if rest.starts_with(PREFIX) => used = PREFIX.len(),
            _ if rest.starts_with("TRUE()") || rest.starts_with("FALSE()") => {
                used = rest.find('(').unwrap_or(0) + 2;
                out.push_str(&rest[..used - 2]);
            }
            _ => out.push(c),
        }
        rest = &rest[used..];
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open(input: &str) -> Result<String, OdsError> {
        let sheets = ["Notlar".to_owned(), "Ali'nin Sayfası".to_owned()];
        to_open(input, &sheets, &["Katsayi".to_owned()])
    }

    #[test]
    fn translates_both_ways() {
        for (english, stored) in [
            ("AVERAGE(C3:D3)", "AVERAGE([.C3:.D3])"),
            (
                "IF(E3>=50,\"Geçti, iyi\",\"Kaldı\")",
                "IF([.E3]>=50;\"Geçti, iyi\";\"Kaldı\")",
            ),
            ("Notlar!A1+$B$2*Katsayi", "[$'Notlar'.A1]+[.$B$2]*Katsayi"),
            (
                "SUM('Ali''nin Sayfası'!A1:B2)",
                "SUM([$'Ali''nin Sayfası'.A1:.B2])",
            ),
            ("SUM(A:A)+SUM(1:2)", "SUM([.A:.A])+SUM([.1:.2])"),
            (
                "TEXTJOIN(\";\",TRUE,A1)",
                "COM.MICROSOFT.TEXTJOIN(\";\";TRUE();[.A1])",
            ),
            ("SUM({1,2;3,4})*50%", "SUM({1;2|3;4})*50%"),
            ("IFERROR(A1/0,#N/A)", "IFERROR([.A1]/0;#N/A)"),
        ] {
            assert_eq!(open(&format!("={english}")).unwrap(), stored, "{english}");
            let back = to_english(&format!("of:={stored}"));
            assert_eq!(back, english);
        }
    }

    #[test]
    fn refuses_reaching_out_and_nonsense() {
        for input in [
            "WEBSERVICE(\"x\")",
            "DDE(\"soffice\",\"x\",\"y\")",
            "HYPERLINK(A1)",
            "com.sun.star.Function(1)",
            "MyMacro()",
            "\"http://x.invalid/\"&A1",
            "'file:///x.ods'#$S.A1",
            "[1]Notlar!A1",
            "cmd|'/c calc'!A1",
            "INDIRECT(\"fi\"&A1)",
            "Yok!A1",
            "SUM(A1;B1)",
            "A1 B1",
            "SUM(A1",
            "\"open",
            "ORTALAMA(A1)",
            "",
        ] {
            assert!(open(input).is_err(), "{input}");
        }
    }

    #[test]
    fn renames_only_references() {
        let formula = "of:=SUM([$Eski.A1:.B2];[$'Eski'.C1])&\"$Eski.A1\"&[$EskiDegil.A1]";
        assert_eq!(
            rename_sheet(formula, "Eski", "Yeni Ad", true),
            "of:=SUM([$'Yeni Ad'.A1:.B2];[$'Yeni Ad'.C1])&\"$Eski.A1\"&[$EskiDegil.A1]"
        );
        assert_eq!(
            rename_sheet("$Eski.$A$1:Eski.B2 'Eski'.C3 X.Eski", "eski", "Y", false),
            "$'Y'.$A$1:'Y'.B2 'Y'.C3 X.Eski"
        );
    }
}
