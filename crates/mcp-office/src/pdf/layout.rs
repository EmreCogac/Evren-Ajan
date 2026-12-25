//! Turns positioned glyphs back into lines of text.

pub(super) struct Glyph {
    pub text: String,
    /// Start of the glyph on the page, y pointing down.
    pub x: f64,
    pub y: f64,
    /// Where the next glyph is expected.
    pub end: (f64, f64),
    /// Font size in page units.
    pub size: f64,
}

struct Placed<'a> {
    text: &'a str,
    /// Along and across the writing direction.
    u: f64,
    v: f64,
    width: f64,
    size: f64,
}

/// Orders glyphs top to bottom and left to right. Rotated text is laid out
/// on its own, after the upright text. Side by side columns are read as rows.
pub(super) fn layout(glyphs: &[Glyph]) -> String {
    let mut directions: Vec<(i32, Vec<Placed>)> = Vec::new();
    for glyph in glyphs {
        let (dx, dy) = (glyph.end.0 - glyph.x, glyph.end.1 - glyph.y);
        let width = dx.hypot(dy);
        let angle = if width > 0.0 {
            dy.atan2(dx).to_degrees().round() as i32
        } else {
            0
        };
        let (sin, cos) = f64::from(angle).to_radians().sin_cos();
        let placed = Placed {
            text: &glyph.text,
            u: glyph.x * cos + glyph.y * sin,
            v: glyph.y * cos - glyph.x * sin,
            width,
            size: glyph.size,
        };
        match directions.iter_mut().find(|(a, _)| *a == angle) {
            Some((_, list)) => list.push(placed),
            None => directions.push((angle, vec![placed])),
        }
    }
    directions.sort_by_key(|(angle, _)| angle.unsigned_abs());

    let mut out = String::new();
    for (_, mut list) in directions {
        list.sort_by(|a, b| a.v.total_cmp(&b.v));
        let mut previous: Option<(f64, f64)> = None;
        let mut rest = list.as_mut_slice();
        while let Some(first) = rest.first() {
            let (v, size) = (first.v, first.size);
            let len = rest
                .iter()
                .position(|g| g.v - v > 0.5 * size.max(1.0))
                .unwrap_or(rest.len());
            let (line, tail) = rest.split_at_mut(len);
            rest = tail;
            line.sort_by(|a, b| a.u.total_cmp(&b.u));
            if let Some((above, above_size)) = previous
                && v - above > 1.8 * above_size.max(size)
            {
                out.push('\n');
            }
            previous = Some((v, size));
            push_line(line, &mut out);
        }
    }
    out.truncate(out.trim_end().len());
    out
}

fn push_line(line: &[Placed], out: &mut String) {
    let start = out.len();
    let mut last: Option<&Placed> = None;
    for glyph in line {
        if let Some(last) = last {
            // Bold faked by drawing a glyph twice.
            if last.text == glyph.text && (glyph.u - last.u).abs() < 0.1 * glyph.size {
                continue;
            }
            let gap = glyph.u - (last.u + last.width);
            if gap > 0.2 * glyph.size
                && !out.ends_with(char::is_whitespace)
                && !glyph.text.starts_with(char::is_whitespace)
            {
                out.push(if gap > 1.5 * glyph.size { '\t' } else { ' ' });
            }
        }
        out.push_str(glyph.text);
        last = Some(glyph);
    }
    let kept = out[start..].trim_end().len();
    out.truncate(start + kept);
    if kept > 0 {
        out.push('\n');
    }
}
