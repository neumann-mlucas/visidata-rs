//! One read of a whole CSV before Polars parses it: the widest row, integers
//! with a leading zero past the rows types are inferred from, blank lines,
//! and quotes that Polars misreads.

use super::CsvShape;
use std::io::{self, BufRead, BufReader, Read, Seek, Write};
use std::path::Path;

/// A file this big is scanned in parallel chunks: one thread read 610 MiB
/// in about 0.7 s, most of a first screen (2026-12-21).
const PARALLEL_SCAN_BYTES: u64 = 64 << 20;

/// What a scan found in some lines of a CSV.
#[derive(Default)]
pub(super) struct Scan {
    /// The most fields on a line.
    pub width: usize,
    /// Per checked field: it holds an integer with a leading zero.
    pub zero_led: Vec<bool>,
    /// A blank line has a line with content after it.
    pub blank_lines: bool,
    /// Blank lines after the last line with content. Polars reads each as
    /// an all-null row.
    pub trailing_blanks: u32,
    /// Blank lines before the first line with content, once one is seen.
    lead: Option<u32>,
    /// A quote inside an unquoted field, kept as text: the quotes before a
    /// point no longer tell whether it is inside a quoted field.
    pub stray: bool,
    /// Polars splits these lines wrongly or refuses them: text after a
    /// closing quote (`"X"Z`), a field with an odd number of stray quotes
    /// (`5"`), or a quoted field the file ends in. [`requote`] fixes them.
    pub misquoted: bool,
    /// A quote after only spaces (` "X"`): it opens the field if
    /// `csv_skipinitialspace` is on.
    pub spaced_quote: bool,
    /// Lines of `CsvShape::skip` and `header` still to come at the end.
    skip: usize,
    header: usize,
}

impl Scan {
    /// A blank line anywhere.
    pub fn any_blank(&self) -> bool {
        self.blank_lines || self.trailing_blanks > 0 || self.lead > Some(0)
    }

    /// A line with content ended (or the file did).
    fn content_line(&mut self, fields: usize) {
        self.width = self.width.max(fields);
        self.header = self.header.saturating_sub(1);
        match self.lead {
            None => self.lead = Some(self.trailing_blanks),
            Some(_) => self.blank_lines |= self.trailing_blanks > 0,
        }
        self.trailing_blanks = 0;
    }

    /// `next`: the scan of the lines after these.
    fn join(mut self, next: Scan) -> Scan {
        self.width = self.width.max(next.width);
        self.misquoted |= next.misquoted;
        for (a, z) in self.zero_led.iter_mut().zip(next.zero_led) {
            *a |= z;
        }
        match next.lead {
            None => self.trailing_blanks += next.trailing_blanks,
            Some(lead) => {
                let before = self.trailing_blanks + lead;
                self.blank_lines |= next.blank_lines || (self.lead.is_some() && before > 0);
                self.lead = self.lead.or(Some(before));
                self.trailing_blanks = next.trailing_blanks;
            }
        }
        self
    }
}

/// Scan `path`. `ints` marks the fields to check for a leading zero
/// (`082053`) on data lines. A separator or a line break inside a quoted
/// field does not count, as in Polars: a quote opens a field only at its
/// start, and `""` inside it is a quote.
pub(super) fn scan_file(path: &Path, c: CsvShape, ints: &[bool]) -> io::Result<Scan> {
    let len = std::fs::metadata(path)?.len();
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).min(8);
    if len >= PARALLEL_SCAN_BYTES
        && threads > 1
        && let Some(found) = scan_parallel(path, c, ints, threads)?
    {
        return Ok(found);
    }
    scan_lines(BufReader::with_capacity(1 << 16, std::fs::File::open(path)?), c, ints)
}

/// [`scan_file`] on `threads` chunks of `path` at once. A chunk starts at
/// the first line break past its offset that the quotes before it leave
/// outside a quoted field. `None` when that count can't be trusted (a stray
/// quote) or the first chunk ends inside the skipped or header lines: scan
/// in one pass then.
pub(super) fn scan_parallel(
    path: &Path,
    c: CsvShape,
    ints: &[bool],
    threads: usize,
) -> io::Result<Option<Scan>> {
    let len = std::fs::metadata(path)?.len();
    let step = len.div_ceil(threads as u64).max(1);
    let offsets: Vec<u64> = (0..threads as u64).map(|k| (k * step).min(len)).collect();
    let quotes = per_chunk(path, &offsets, len, |_, mut r| {
        let mut n = 0;
        let Some(quote) = c.quote_char() else { return Ok(n) };
        loop {
            let buf = r.fill_buf()?;
            if buf.is_empty() {
                return Ok(n);
            }
            n += memchr::memchr_iter(quote, buf).count();
            let used = buf.len();
            r.consume(used);
        }
    })?;
    let mut starts = vec![0];
    let mut quoted = false;
    for (k, &at) in offsets.iter().enumerate().skip(1) {
        quoted ^= quotes[k - 1] % 2 == 1;
        // the chunk before may have started past this offset already
        starts.push(line_start(path, at, c.quote_char(), quoted)?.max(starts[k - 1]));
    }
    let scans = per_chunk(path, &starts, len, |k, r| {
        // only the first chunk holds the skipped and header lines
        let c = if k == 0 { c } else { CsvShape { skip: 0, header: 0, ..c } };
        scan_lines(r, c, ints)
    })?;
    if scans.iter().any(|s| s.stray) || scans[0].skip > 0 || scans[0].header > 0 {
        return Ok(None);
    }
    Ok(scans.into_iter().reduce(Scan::join))
}

/// `f` on each chunk of `path` at once: chunk `k` runs from `starts[k]` to
/// the next start, the last one to `len`.
fn per_chunk<T: Send>(
    path: &Path,
    starts: &[u64],
    len: u64,
    f: impl Fn(usize, BufReader<io::Take<std::fs::File>>) -> io::Result<T> + Sync,
) -> io::Result<Vec<T>> {
    let run = |k: usize, at: u64| {
        let end = starts.get(k + 1).copied().unwrap_or(len);
        let mut file = std::fs::File::open(path)?;
        file.seek(io::SeekFrom::Start(at))?;
        f(k, BufReader::with_capacity(1 << 16, file.take(end - at)))
    };
    std::thread::scope(|sc| {
        let jobs: Vec<_> =
            starts.iter().enumerate().map(|(k, &at)| sc.spawn(move || run(k, at))).collect();
        jobs.into_iter()
            .map(|j| j.join().unwrap_or_else(|_| Err(io::Error::other("scan crashed"))))
            .collect()
    })
}

/// The offset past the first line break outside quotes from `at` on, or the
/// file's end. `quoted`: `at` is inside a quoted field.
fn line_start(path: &Path, at: u64, quote: Option<u8>, mut quoted: bool) -> io::Result<u64> {
    let mut file = std::fs::File::open(path)?;
    file.seek(io::SeekFrom::Start(at))?;
    let mut pos = at;
    for b in BufReader::new(file).bytes() {
        let b = b?;
        pos += 1;
        if Some(b) == quote {
            quoted = !quoted;
        } else if b == b'\n' && !quoted {
            break;
        }
    }
    Ok(pos)
}

/// What the current field shows of a leading zero.
#[derive(Clone, Copy, PartialEq)]
enum Lead {
    /// No digit yet.
    Start,
    /// The first digit is `0`.
    Zero,
    /// It can't show a leading zero, or the field isn't checked.
    Done,
}

/// The field and line [`scan_lines`] is in.
struct Cursor<'a> {
    scan: Scan,
    ints: &'a [bool],
    /// Fields on this line so far, this one included.
    fields: usize,
    lead: Lead,
    /// The stray quotes in this field so far are odd in number.
    odd_strays: bool,
    /// Nothing but spaces in this field yet.
    only_spaces: bool,
    /// Nothing on this line, or in this field, yet.
    line_empty: bool,
    field_empty: bool,
}

impl Cursor<'_> {
    fn start_field(&mut self) {
        let i = self.fields - 1;
        let data = self.scan.skip == 0 && self.scan.header == 0;
        let check = data && self.ints.get(i) == Some(&true) && !self.scan.zero_led[i];
        self.lead = if check { Lead::Start } else { Lead::Done };
        (self.field_empty, self.only_spaces, self.odd_strays) = (true, true, false);
    }

    /// `text` is part of the field.
    fn feed(&mut self, text: &[u8]) {
        (self.line_empty, self.field_empty) = (false, false);
        self.only_spaces = self.only_spaces && text.iter().all(|b| *b == b' ');
        for b in text {
            self.lead = match (self.lead, b) {
                (Lead::Done, _) => return,
                (Lead::Start, b' ' | b'+' | b'-') => Lead::Start,
                (Lead::Start, b'0') => Lead::Zero,
                (Lead::Zero, b'0'..=b'9') => {
                    self.scan.zero_led[self.fields - 1] = true;
                    Lead::Done
                }
                _ => Lead::Done,
            };
        }
    }

    /// A quote that does not open or close the field.
    fn stray_quote(&mut self) {
        self.scan.stray = true;
        self.scan.spaced_quote |= self.only_spaces;
        self.odd_strays = !self.odd_strays;
    }

    fn end_field(&mut self) {
        self.scan.misquoted |= self.odd_strays;
        self.line_empty = false;
        self.fields += 1;
        self.start_field();
    }

    fn end_line(&mut self) {
        self.scan.misquoted |= self.odd_strays;
        if self.scan.skip > 0 {
            self.scan.skip -= 1;
        } else if self.line_empty {
            self.scan.trailing_blanks += 1;
        } else {
            self.scan.content_line(self.fields);
        }
        (self.fields, self.line_empty) = (1, true);
        self.start_field();
    }
}

/// [`scan_file`] on the lines `r` reads, from a line start outside quotes.
pub(super) fn scan_lines(mut r: impl BufRead, c: CsvShape, ints: &[bool]) -> io::Result<Scan> {
    let zero_led = vec![false; ints.len()];
    let scan = Scan { zero_led, skip: c.skip, header: c.header, ..Scan::default() };
    let mut at = Cursor {
        scan,
        ints,
        fields: 1,
        lead: Lead::Done,
        odd_strays: false,
        only_spaces: true,
        line_empty: true,
        field_empty: true,
    };
    at.start_field();
    // without quotes, look for the line break twice
    let quote = c.quote_char().unwrap_or(b'\n');
    // `closed`: the byte before was a closing quote, so a quote here is `""`
    let (mut quoted, mut closed) = (false, false);
    // memchr jumps to the next separator, quote or line break: a byte loop
    // ran at about 170 MB/s, a quarter of a 1M-row open (2026-12-21)
    loop {
        let buf = r.fill_buf()?;
        if buf.is_empty() {
            break;
        }
        let mut rest = buf;
        while !rest.is_empty() {
            let stop = match quoted {
                true => memchr::memchr(quote, rest),
                false => memchr::memchr3(c.sep, quote, b'\n', rest),
            };
            let (text, after) = rest.split_at(stop.unwrap_or(rest.len()));
            // a `\r` before the line break is no content
            if !text.is_empty() {
                at.scan.misquoted |= closed && text != b"\r";
                closed = false;
                if quoted || text != b"\r" {
                    at.feed(text);
                }
            }
            let Some((&b, after)) = after.split_first() else { break };
            rest = after;
            if quoted {
                (quoted, closed) = (false, true);
            } else if b == b'\n' || b == c.sep {
                closed = false;
                if b == b'\n' { at.end_line() } else { at.end_field() }
            } else {
                quoted = at.field_empty || closed;
                closed = false;
                if !quoted {
                    at.stray_quote();
                }
                at.feed(if quoted { b"" } else { std::slice::from_ref(&b) });
            }
        }
        let used = buf.len();
        r.consume(used);
    }
    at.scan.misquoted |= quoted || at.odd_strays;
    if at.scan.skip == 0 && !at.line_empty {
        at.scan.content_line(at.fields);
    }
    Ok(at.scan)
}

/// Copy `r` with regular quotes, reading fields as Python's `csv` does
/// (VisiData's reader): a quote opens a field only at its start, text after
/// the closing quote joins the field, and any other quote is text. With
/// `skip_space` a quote after only spaces opens the field too. With
/// `CsvShape::text_quotes` no quote opens a field: all are text. Blank lines
/// past `CsvShape::skip` stay out: VisiData skips them.
/// A quoted field stays quoted, so Polars types it the same.
// ponytail: one thread; only files Polars can't read pay for it.
pub(super) fn requote(
    mut r: impl BufRead,
    out: &mut impl Write,
    c: CsvShape,
    skip_space: bool,
) -> io::Result<()> {
    #[derive(PartialEq)]
    enum At {
        Plain,
        Quoted,
        /// Just past a quote that closed the field, or begins `""`.
        Closed,
    }
    let (mut field, mut opened, mut at) = (Vec::new(), false, At::Plain);
    // `escaped`: the byte before was the escape character
    let (mut escaped, mut line_empty, mut skip) = (false, true, c.skip);
    loop {
        let buf = r.fill_buf()?;
        if buf.is_empty() {
            break;
        }
        for &b in buf {
            if escaped {
                field.push(b);
                escaped = false;
                continue;
            }
            match at {
                At::Plain | At::Quoted if Some(b) == c.escape => escaped = true,
                At::Quoted if b == c.quote && !c.double_quote => at = At::Plain,
                At::Quoted if b == c.quote => at = At::Closed,
                At::Quoted => field.push(b),
                At::Closed if b == c.quote => {
                    field.push(b);
                    at = At::Quoted;
                }
                _ if b == b'\n'
                    && line_empty
                    && !opened
                    && skip == 0
                    && matches!(field[..], [] | [b'\r']) =>
                {
                    field.clear();
                }
                _ if b == c.sep || b == b'\n' => {
                    line_empty = b == b'\n';
                    skip = skip.saturating_sub(usize::from(line_empty));
                    let cr = b == b'\n' && at == At::Plain && field.last() == Some(&b'\r');
                    field.truncate(field.len() - usize::from(cr));
                    write_field(out, &field, opened, c)?;
                    out.write_all(if cr { b"\r" } else { b"" })?;
                    out.write_all(&[b])?;
                    field.clear();
                    (opened, at) = (false, At::Plain);
                }
                _ if b == c.quote
                    && !c.text_quotes
                    && !opened
                    && (field.is_empty() || (skip_space && field.iter().all(|b| *b == b' '))) =>
                {
                    field.clear();
                    (opened, at) = (true, At::Quoted);
                }
                _ => {
                    field.push(b);
                    at = At::Plain;
                }
            }
        }
        let used = buf.len();
        r.consume(used);
    }
    write_field(out, &field, opened, c)
}

/// `field` as it is, or in quotes if it was (`opened`) or needs them.
fn write_field(out: &mut impl Write, field: &[u8], opened: bool, c: CsvShape) -> io::Result<()> {
    let quote = c.quote;
    if !opened && memchr::memchr3(quote, c.sep, b'\n', field).is_none() {
        return out.write_all(field);
    }
    out.write_all(&[quote])?;
    for (i, part) in field.split(|b| *b == quote).enumerate() {
        if i > 0 {
            out.write_all(&[quote, quote])?;
        }
        out.write_all(part)?;
    }
    out.write_all(&[quote])
}
