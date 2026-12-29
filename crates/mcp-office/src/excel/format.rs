//! Number formats: what a stored number looks like to the person.

use super::xml::Element;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Shape {
    General,
    Fixed(usize),
    Percent(usize),
    Date {
        date: bool,
        time: bool,
    },
    /// A duration such as `[h]:mm`, counted in its largest unit: `h`, `m` or
    /// `s`.
    Elapsed(char),
}

/// The format code of a built-in id that this code cares about.
pub(super) const BUILTIN: [(u32, &str); 9] = [
    (0, "General"),
    (1, "0"),
    (2, "0.00"),
    (3, "#,##0"),
    (4, "#,##0.00"),
    (9, "0%"),
    (10, "0.00%"),
    (14, "mm-dd-yy"),
    (49, "@"),
];

pub(super) fn shape_of_id(id: u32, custom: Option<&str>) -> Shape {
    if let Some(code) = custom {
        return shape_of_code(code);
    }
    match id {
        14..=17 | 27..=36 | 50..=58 => Shape::Date {
            date: true,
            time: false,
        },
        18..=21 | 45..=47 => Shape::Date {
            date: false,
            time: true,
        },
        22 => Shape::Date {
            date: true,
            time: true,
        },
        5 | 6 | 37 | 38 | 41 | 42 => Shape::Fixed(0),
        7 | 8 | 39 | 40 | 43 | 44 => Shape::Fixed(2),
        _ => BUILTIN
            .iter()
            .find(|(known, _)| *known == id)
            .map_or(Shape::General, |(_, code)| shape_of_code(code)),
    }
}

pub(super) fn shape_of_code(code: &str) -> Shape {
    // Keep only the characters that act as placeholders in the first section.
    let mut bare = String::new();
    let mut chars = code.chars();
    let mut elapsed = None;
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                chars.by_ref().find(|&c| c == '"');
            }
            '[' => {
                let inside: String = chars.by_ref().take_while(|&c| c != ']').collect();
                if !inside.is_empty() && inside.chars().all(|c| "hHmMsS".contains(c)) {
                    elapsed = inside.chars().next().map(|c| c.to_ascii_lowercase());
                }
            }
            '\\' | '_' | '*' => {
                chars.next();
            }
            ';' => break,
            c => bare.push(c.to_ascii_lowercase()),
        }
    }
    if let Some(unit) = elapsed {
        return Shape::Elapsed(unit);
    }
    if bare == "general" || bare == "@" {
        return Shape::General;
    }
    let decimals = bare.split_once('.').map_or(0, |(_, tail)| {
        tail.chars().take_while(|&c| c == '0' || c == '#').count()
    });
    if bare.contains('%') {
        return Shape::Percent(decimals);
    }
    let time = bare.contains(['h', 's']);
    let date = bare.contains(['y', 'd']) || (!time && bare.contains('m'));
    if date || time {
        Shape::Date { date, time }
    } else if bare.contains(['0', '#']) && !bare.contains(['e', '/', '?']) {
        Shape::Fixed(decimals)
    } else {
        Shape::General
    }
}

/// Number formats of a workbook, indexed by a cell's style number.
#[derive(Default)]
pub(super) struct Shapes(Vec<Shape>);

impl Shapes {
    pub fn new(styles: &Element) -> Self {
        let custom: Vec<(u32, String)> = styles
            .child("numFmts")
            .into_iter()
            .flat_map(Element::elements)
            .filter_map(|f| Some((f.number("numFmtId")?, f.attr("formatCode")?)))
            .collect();
        let shapes = styles
            .child("cellXfs")
            .into_iter()
            .flat_map(Element::elements)
            .map(|xf| {
                let id = xf.number("numFmtId").unwrap_or(0);
                let code = custom.iter().find(|(known, _)| *known == id);
                shape_of_id(id, code.map(|(_, code)| code.as_str()))
            })
            .collect();
        Self(shapes)
    }

    pub fn get(&self, style: u32) -> Shape {
        self.0
            .get(style as usize)
            .copied()
            .unwrap_or(Shape::General)
    }
}

/// Days from 1970-01-01 of a Gregorian date.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let of_era = year - era * 400;
    let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let day_of_era = of_era * 365 + of_era / 4 - of_era / 100 + of_year;
    era * 146_097 + day_of_era - 719_468
}

fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days - era * 146_097;
    let of_era = (day_of_era - day_of_era / 1460 + day_of_era / 36524 - day_of_era / 146_096) / 365;
    let of_year = day_of_era - (365 * of_era + of_era / 4 - of_era / 100);
    let mp = (5 * of_year + 2) / 153;
    let day = of_year - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (of_era + era * 400 + i64::from(month <= 2), month, day)
}

/// The serial number of a date, or `None` when it does not exist or predates
/// the calendar Excel counts correctly.
pub(super) fn serial(year: i32, month: u32, day: u32, date_1904: bool) -> Option<f64> {
    let (year, month, day) = (i64::from(year), i64::from(month), i64::from(day));
    let days = days_from_civil(year, month, day);
    if !(1900..=9999).contains(&year) || civil_from_days(days) != (year, month, day) {
        return None;
    }
    let epoch = if date_1904 {
        days_from_civil(1904, 1, 1)
    } else {
        days_from_civil(1899, 12, 30)
    };
    let serial = days - epoch;
    // Before March 1900 Excel's numbering includes a day that never existed.
    (serial >= if date_1904 { 0 } else { 61 }).then_some(serial as f64)
}

fn date_text(value: f64, date: bool, time: bool, date_1904: bool) -> Option<String> {
    if !(0.0..2_958_466.0).contains(&value) {
        return None;
    }
    let seconds = (value * 86_400.0).round() as i64;
    let (days, seconds) = (seconds / 86_400, seconds % 86_400);
    let mut text = String::new();
    if date {
        let (year, month, day) = if !date_1904 && days == 60 {
            (1900, 2, 29)
        } else {
            let epoch = if date_1904 {
                days_from_civil(1904, 1, 1)
            } else if days < 60 {
                days_from_civil(1899, 12, 31)
            } else {
                days_from_civil(1899, 12, 30)
            };
            civil_from_days(epoch + days)
        };
        text = format!("{day:02}.{month:02}.{year}");
    }
    if time {
        if date {
            text.push(' ');
        }
        let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
        text.push_str(&format!("{h:02}:{m:02}"));
        if s != 0 {
            text.push_str(&format!(":{s:02}"));
        }
    }
    Some(text)
}

fn elapsed_text(value: f64, unit: char) -> Option<String> {
    if !(0.0..2_958_466.0).contains(&value) {
        return None;
    }
    let total = (value * 86_400.0).round() as i64;
    let (minutes, s) = (total / 60, total % 60);
    Some(match unit {
        'h' if s == 0 => format!("{:02}:{:02}", minutes / 60, minutes % 60),
        'h' => format!("{:02}:{:02}:{s:02}", minutes / 60, minutes % 60),
        'm' => format!("{minutes:02}:{s:02}"),
        _ => total.to_string(),
    })
}

/// A number with the 15 significant digits Excel keeps.
fn general(value: f64) -> String {
    let rounded: f64 = format!("{value:.14e}").parse().unwrap_or(value);
    let size = rounded.abs();
    if size != 0.0 && !(1e-9..1e15).contains(&size) {
        format!("{rounded:e}")
    } else {
        format!("{rounded}")
    }
}

/// The number as a Turkish spreadsheet shows it, without digit grouping.
pub(super) fn display(value: f64, shape: Shape, date_1904: bool) -> String {
    let text = match shape {
        Shape::General => general(value),
        Shape::Fixed(decimals) => format!("{value:.*}", decimals.min(15)),
        // A number this long is no percentage: multiplied, an identity or phone
        // number would no longer be recognised and hidden.
        Shape::Percent(_) if value.abs() >= 1e9 => general(value),
        Shape::Percent(decimals) => {
            let percent = format!("{:.*}", decimals.min(15), value * 100.0);
            return format!("%{}", percent.replace('.', ","));
        }
        Shape::Date { date, time } => {
            date_text(value, date, time, date_1904).unwrap_or_else(|| general(value))
        }
        Shape::Elapsed(unit) => elapsed_text(value, unit).unwrap_or_else(|| general(value)),
    };
    if matches!(shape, Shape::Date { .. }) {
        text
    } else {
        text.replace('.', ",")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shows_numbers_dates_and_percentages() {
        let show = |v, code| display(v, shape_of_code(code), false);
        assert_eq!(show(67.5, "General"), "67,5");
        assert_eq!(show(0.1 + 0.2, "General"), "0,3");
        assert_eq!(show(85.0, "0.00"), "85,00");
        assert_eq!(show(1234.5, "#,##0.00 \"TL\""), "1234,50");
        assert_eq!(show(0.95, "0%"), "%95");
        assert_eq!(show(46279.0, "dd\\.mm\\.yyyy"), "14.09.2026");
        assert_eq!(show(46279.5, "d/m/yyyy h:mm"), "14.09.2026 12:00");
        assert_eq!(show(0.25, "hh:mm"), "06:00");
        assert_eq!(show(59.0, "dd.mm.yyyy"), "28.02.1900");
        assert_eq!(show(61.0, "dd.mm.yyyy"), "01.03.1900");
        assert_eq!(show(-1.0, "dd.mm.yyyy"), "-1");
    }

    #[test]
    fn dates_round_trip_and_reject_impossible_days() {
        assert_eq!(serial(2026, 9, 14, false), Some(46279.0));
        assert_eq!(
            display(
                serial(2026, 9, 14, true).unwrap(),
                shape_of_code("yyyy-mm-dd"),
                true
            ),
            "14.09.2026"
        );
        assert_eq!(serial(2026, 2, 30, false), None);
        assert_eq!(serial(1899, 12, 31, false), None);
    }
}

#[cfg(test)]
mod masking_tests {
    use super::*;

    #[test]
    fn large_whole_numbers_stay_recognisable_in_every_format() {
        let codes = [
            "General",
            "0",
            "0.00",
            "#,##0",
            "#,##0.00",
            "0%",
            "0.00%",
            "0.00E+00",
            "dd.mm.yyyy",
            "hh:mm",
            "[h]:mm",
            "[s]",
            "@",
        ];
        for code in codes {
            // Made up: an identity number and a mobile number.
            for number in [10_000_000_146_u64, 5_321_234_567] {
                let shown = display(number as f64, shape_of_code(code), false);
                assert!(shown.contains(&number.to_string()), "{code}: {shown}");
                let masked = evren_masking::engine::Session::new().mask(&shown);
                assert!(!masked.contains(&number.to_string()), "{code}: {masked}");
            }
        }
    }
}
