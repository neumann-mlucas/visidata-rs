//! Ex ranges (S-26 B): `:5,20 cmd`, `:%`, `:g/re/cmd`.

use super::ExError;

/// A row address of an ex range (S-26 B), rows counting from 1.
#[derive(Debug, Clone, PartialEq)]
pub enum Addr {
    Line(u64),
    /// `.`: the cursor row.
    Cursor,
    /// `.+N` / `.-N`: rows below / above the cursor.
    Offset(i64),
    /// `$`: the last row.
    Last,
    /// `'<` / `'>`: the first / last row of the last visual range.
    VisualStart,
    VisualEnd,
}

/// Which rows a ranged command runs on.
#[derive(Debug, Clone, PartialEq)]
pub enum Rows {
    Span(Addr, Addr),
    /// `%`
    All,
    /// `g/re/`, `v/re/` (`invert`); `col=re` may name the column.
    Match {
        pattern: String,
        invert: bool,
    },
    /// `g{sql predicate}`
    Where(String),
}

/// `rows` + `cmd` as the ex text [`ranged`] reads back: what a macro or `.`
/// replays.
// A `g/` pattern ending in `\` doesn't read back; such a line can't be typed
// either.
pub fn ranged_text(rows: &Rows, cmd: &str) -> String {
    let addr = |a: &Addr| match a {
        Addr::Line(n) => n.to_string(),
        Addr::Cursor => ".".into(),
        Addr::Offset(d) if *d < 0 => format!(".{d}"),
        Addr::Offset(d) => format!(".+{d}"),
        Addr::Last => "$".into(),
        Addr::VisualStart => "'<".into(),
        Addr::VisualEnd => "'>".into(),
    };
    let head = match rows {
        Rows::Span(a, b) => format!("{},{} ", addr(a), addr(b)),
        Rows::All => "% ".into(),
        Rows::Match { pattern, invert } => {
            let g = if *invert { 'v' } else { 'g' };
            format!("{g}/{}/", pattern.replace('/', "\\/"))
        }
        Rows::Where(p) => format!("g{{{p}}} "),
    };
    (head + cmd).trim_end().to_string()
}

/// `:5,20 setcol 0`, `:% y`, `:g/^n/d`: rows, then the command (empty: just
/// select them). `None`: not a ranged line (a bare `:12` goes to row 12).
pub fn ranged(input: &str) -> Option<Result<(Rows, String), ExError>> {
    let s = input.trim().strip_prefix(':').unwrap_or(input.trim()).trim_start();
    let done = |rows, rest: &str| Some(Ok((rows, rest.trim().to_string())));
    if let Some(rest) = s.strip_prefix('%') {
        return done(Rows::All, rest);
    }
    for (head, invert) in [("g/", false), ("v/", true)] {
        if let Some(body) = s.strip_prefix(head) {
            // the pattern ends at the next `/` not escaped by `\`
            let mut end = None;
            let mut esc = false;
            for (i, c) in body.char_indices() {
                match (esc, c) {
                    (true, _) => esc = false,
                    (false, '\\') => esc = true,
                    (false, '/') => {
                        end = Some(i);
                        break;
                    }
                    _ => {}
                }
            }
            let (pattern, rest) = match end {
                Some(i) => (&body[..i], &body[i + 1..]),
                None => (body, ""),
            };
            if pattern.is_empty() {
                return Some(Err(ExError::Usage(":g/regex/[command] or :v/regex/[command]")));
            }
            let pattern = pattern.replace("\\/", "/");
            return done(Rows::Match { pattern, invert }, rest);
        }
    }
    if let Some(body) = s.strip_prefix("g{") {
        return Some(match body.split_once('}') {
            Some((pred, rest)) if !pred.trim().is_empty() => {
                Ok((Rows::Where(pred.trim().to_string()), rest.trim().to_string()))
            }
            _ => Err(ExError::Usage(":g{sql predicate}[command]")),
        });
    }
    let addr = |t: &str| -> Option<(Addr, usize)> {
        if let Some(m) = t.strip_prefix('\'') {
            return match m.chars().next()? {
                '<' => Some((Addr::VisualStart, 2)),
                '>' => Some((Addr::VisualEnd, 2)),
                _ => None,
            };
        }
        if let Some(m) = t.strip_prefix(".+").or(t.strip_prefix(".-")) {
            let n = m.bytes().take_while(u8::is_ascii_digit).count();
            let v: i64 = m[..n].parse().ok()?;
            let v = if t.starts_with(".-") { -v } else { v };
            return Some((Addr::Offset(v), n + 2));
        }
        match t.chars().next()? {
            '.' => Some((Addr::Cursor, 1)),
            '$' => Some((Addr::Last, 1)),
            c if c.is_ascii_digit() => {
                let n = t.bytes().take_while(u8::is_ascii_digit).count();
                Some((Addr::Line(t[..n].parse().ok()?), n))
            }
            _ => None,
        }
    };
    let (a, n) = addr(s)?;
    let comma = s[n..].starts_with(',');
    let (b, rest) = match s[n..].strip_prefix(',') {
        Some(t) => match addr(t) {
            Some((b, m)) => (b, &t[m..]),
            None => {
                return Some(Err(ExError::Usage(":<from>,<to> <command> (rows: 5, ., $)")));
            }
        },
        None => (a.clone(), &s[n..]),
    };
    // `:12` alone goes to row 12; a ranged command needs a comma or a name
    if matches!(a, Addr::Line(_)) && !comma && rest.trim().is_empty() {
        return None;
    }
    done(Rows::Span(a, b), rest)
}
