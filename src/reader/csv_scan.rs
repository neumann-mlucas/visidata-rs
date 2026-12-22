//! One read of a whole CSV before Polars parses it: the widest row, integers
//! with a leading zero past the rows types are inferred from, and blank lines.

use super::CsvShape;
use std::io::{self, BufRead, BufReader, Read, Seek};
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
        loop {
            let buf = r.fill_buf()?;
            if buf.is_empty() {
                return Ok(n);
            }
            n += memchr::memchr_iter(c.quote, buf).count();
            let used = buf.len();
            r.consume(used);
        }
    })?;
    let mut starts = vec![0];
    let mut quoted = false;
    for (k, &at) in offsets.iter().enumerate().skip(1) {
        quoted ^= quotes[k - 1] % 2 == 1;
        // the chunk before may have started past this offset already
        starts.push(line_start(path, at, c.quote, quoted)?.max(starts[k - 1]));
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
fn line_start(path: &Path, at: u64, quote: u8, mut quoted: bool) -> io::Result<u64> {
    let mut file = std::fs::File::open(path)?;
    file.seek(io::SeekFrom::Start(at))?;
    let mut pos = at;
    for b in BufReader::new(file).bytes() {
        let b = b?;
        pos += 1;
        if b == quote {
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
        self.field_empty = true;
    }

    /// `text` is part of the field.
    fn feed(&mut self, text: &[u8]) {
        (self.line_empty, self.field_empty) = (false, false);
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

    fn end_field(&mut self) {
        self.line_empty = false;
        self.fields += 1;
        self.start_field();
    }

    fn end_line(&mut self) {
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
    let mut at =
        Cursor { scan, ints, fields: 1, lead: Lead::Done, line_empty: true, field_empty: true };
    at.start_field();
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
                true => memchr::memchr(c.quote, rest),
                false => memchr::memchr3(c.sep, c.quote, b'\n', rest),
            };
            let (text, after) = rest.split_at(stop.unwrap_or(rest.len()));
            // a `\r` before the line break is no content
            if !text.is_empty() {
                closed = false;
                if quoted || text != b"\r" {
                    at.feed(text);
                }
            }
            let Some((&b, after)) = after.split_first() else { break };
            rest = after;
            if quoted {
                (quoted, closed) = (false, true);
            } else if b == c.quote {
                quoted = at.field_empty || closed;
                closed = false;
                at.scan.stray |= !quoted;
                at.feed(if quoted { b"" } else { std::slice::from_ref(&b) });
            } else {
                closed = false;
                if b == b'\n' { at.end_line() } else { at.end_field() }
            }
        }
        let used = buf.len();
        r.consume(used);
    }
    if at.scan.skip == 0 && !at.line_empty {
        at.scan.content_line(at.fields);
    }
    Ok(at.scan)
}
