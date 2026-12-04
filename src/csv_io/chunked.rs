//! Reads one CSV input on several threads. Everything after the header is split into chunks of
//! about a set size, each moved forward to end just after a line break so that no row is cut in
//! two. Worker threads parse the chunks in parallel, and the rows still come out one at a time,
//! in input order, with the line numbers [`TransactionReader`] would give them.
//!
//! Only parsing is parallel. Applying the transactions has to happen in input order, on one
//! engine: whether a withdrawal is accepted, whether an account is locked, whether an ID was
//! used and what a dispute refers to all depend on every row before it, in any chunk.
//!
//! A line break inside a quoted field could fall on a chunk boundary and cut that row in two.
//! No valid row has one; such a row is skipped either way, but perhaps with a different reason.

use std::io::{self, BufReader, Read, Seek, SeekFrom};
use std::num::NonZeroUsize;
use std::ops::Range;
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::sync::Arc;
use std::thread;
use std::vec;

use super::input::{Header, InputError, Row, TransactionReader};

/// Bytes per chunk, before its end moves to a line break: small enough that the chunks parsed
/// ahead of the reader take little memory, large enough that handing them over costs little.
pub const CHUNK_SIZE: u64 = 1 << 20;

/// Parsed chunks each worker can have waiting before it waits too.
const CHUNKS_AHEAD: usize = 2;

/// Yields the same items as [`TransactionReader`] on the same input, in the same order.
pub struct ChunkedReader {
    /// One per worker. With `n` workers, worker `w` parses chunks `w`, `w + n`, `w + 2n`... in
    /// that order, so chunk `i` always comes from `receivers[i % n]`.
    receivers: Vec<Receiver<Chunk>>,
    chunk_count: usize,
    next_chunk: usize,
    /// The rows of the chunk being read.
    rows: vec::IntoIter<Result<Row, InputError>>,
    /// Line breaks in the input before the chunk being read, and before the next one.
    lines_before: u64,
    lines_before_next: u64,
}

/// A parsed chunk, its line numbers counted from its own start.
struct Chunk {
    rows: Vec<Result<Row, InputError>>,
    line_breaks: u64,
}

impl ChunkedReader {
    /// Checks the header of `input`, splits the rest into chunks of about `chunk_size` bytes and
    /// starts up to `workers` threads parsing them. `open` opens the same input again from its
    /// start: each worker reads through its own handle.
    pub fn new<R, F>(
        mut input: R,
        open: F,
        workers: NonZeroUsize,
        chunk_size: u64,
    ) -> Result<Self, InputError>
    where
        R: Read + Seek + 'static,
        F: Fn() -> io::Result<R> + Send + Sync + 'static,
    {
        let (header, start) = {
            let reader = TransactionReader::new(&mut input)?;
            (reader.header(), reader.position())
        };
        let end = input.seek(SeekFrom::End(0)).map_err(read_error)?;
        let chunks = split(&mut input, start.byte..end, chunk_size).map_err(read_error)?;

        let open = Arc::new(open);
        let worker_count = workers.get().min(chunks.len());
        let mut receivers = Vec::with_capacity(worker_count);
        for worker in 0..worker_count {
            let own: Vec<_> = chunks
                .iter()
                .skip(worker)
                .step_by(worker_count)
                .cloned()
                .collect();
            let (open, header) = (Arc::clone(&open), header.clone());
            let (sender, receiver) = mpsc::sync_channel(CHUNKS_AHEAD);
            thread::Builder::new()
                .name(format!("reader-{worker}"))
                .spawn(move || parse_chunks(&*open, own, &header, &sender))
                .map_err(read_error)?;
            receivers.push(receiver);
        }
        Ok(Self {
            receivers,
            chunk_count: chunks.len(),
            next_chunk: 0,
            rows: Vec::new().into_iter(),
            lines_before: 0,
            lines_before_next: start.line.saturating_sub(1),
        })
    }

    /// Waits for the next chunk in input order and makes it the one being read.
    fn start_next_chunk(&mut self) -> Result<(), InputError> {
        let chunk = self
            .next_chunk
            .checked_rem(self.receivers.len())
            .and_then(|worker| self.receivers.get(worker))
            .and_then(|receiver| receiver.recv().ok())
            .ok_or(InputError::ReaderStopped)?;
        self.next_chunk = self.next_chunk.saturating_add(1);
        self.lines_before = self.lines_before_next;
        self.lines_before_next = self.lines_before_next.saturating_add(chunk.line_breaks);
        self.rows = chunk.rows.into_iter();
        Ok(())
    }
}

impl Iterator for ChunkedReader {
    type Item = Result<Row, InputError>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if let Some(item) = self.rows.next() {
                return Some(shift_lines(item, self.lines_before));
            }
            if self.next_chunk >= self.chunk_count {
                return None;
            }
            if let Err(error) = self.start_next_chunk() {
                self.chunk_count = self.next_chunk;
                return Some(Err(error));
            }
        }
    }
}

/// Splits `range` of `input` into chunks of about `chunk_size` bytes, each ending where
/// [`TransactionReader`] would start reading the next row, or at the end of the range.
fn split(
    input: &mut (impl Read + Seek),
    range: Range<u64>,
    chunk_size: u64,
) -> io::Result<Vec<Range<u64>>> {
    let mut input = BufReader::new(input);
    let mut chunks = Vec::new();
    let mut start = range.start;
    while start < range.end {
        let target = start.saturating_add(chunk_size.max(1));
        let end = if target < range.end {
            chunk_end(&mut input, start, target, range.end)?
        } else {
            range.end
        };
        chunks.push(start..end);
        start = end;
    }
    Ok(chunks)
}

/// The end of the chunk starting at `start`: where the first row ending at or after `target`
/// is followed by the next. The reader numbers a row from where it starts reading it, so for
/// the line numbers to come out the same as in one piece:
///
/// - a row ending in `\r\n` ends after the `\r`: the `\n` is only read with the next row;
/// - a blank line never ends a chunk: the reader skips it while reading the row after it.
fn chunk_end(
    input: &mut BufReader<impl Read + Seek>,
    start: u64,
    target: u64,
    end: u64,
) -> io::Result<u64> {
    // Two bytes before the earliest line break that can count, to see what line it ends.
    let from = target.saturating_sub(3);
    input.seek(SeekFrom::Start(from))?;
    let (mut before_that, mut before) = (0, 0);
    let mut position = from;
    for byte in input.bytes() {
        let byte = byte?;
        let after = position.saturating_add(1);
        if byte == b'\n' && after >= target {
            let next_row_starts = match (before_that, before) {
                (_, b'\n') | (b'\n', b'\r') => None,
                (_, b'\r') => Some(position),
                _ => Some(after),
            };
            if let Some(boundary) = next_row_starts.filter(|boundary| *boundary > start) {
                return Ok(boundary.min(end));
            }
        }
        (before_that, before) = (before, byte);
        position = after;
    }
    Ok(end)
}

/// A worker: parses its chunks in order and sends each one on, stopping after one that failed
/// to read, or once nobody is receiving.
fn parse_chunks<R: Read + Seek>(
    open: &dyn Fn() -> io::Result<R>,
    chunks: Vec<Range<u64>>,
    header: &Header,
    sender: &SyncSender<Chunk>,
) {
    let mut input = match open() {
        Ok(input) => input,
        Err(error) => {
            let _ = sender.send(Chunk::failed(read_error(error)));
            return;
        }
    };
    for range in chunks {
        let chunk = parse_chunk(&mut input, range, header);
        let failed = chunk.rows.last().is_some_and(is_fatal);
        if sender.send(chunk).is_err() || failed {
            return;
        }
    }
}

fn parse_chunk<R: Read + Seek>(input: &mut R, range: Range<u64>, header: &Header) -> Chunk {
    if let Err(error) = input.seek(SeekFrom::Start(range.start)) {
        return Chunk::failed(read_error(error));
    }
    let length = range.end.saturating_sub(range.start);
    let mut reader = TransactionReader::with_header(input.take(length), header);
    let mut rows = Vec::new();
    for row in reader.by_ref() {
        let fatal = is_fatal(&row);
        rows.push(row);
        if fatal {
            break;
        }
    }
    Chunk {
        rows,
        line_breaks: reader.position().line.saturating_sub(1),
    }
}

impl Chunk {
    fn failed(error: InputError) -> Self {
        Self {
            rows: vec![Err(error)],
            line_breaks: 0,
        }
    }
}

/// `item` with its line counted from the start of the input rather than of its chunk.
fn shift_lines(item: Result<Row, InputError>, lines_before: u64) -> Result<Row, InputError> {
    match item {
        Ok(row) => Ok(Row {
            line: row.line.saturating_add(lines_before),
            ..row
        }),
        Err(InputError::InvalidRow { line, reason }) => Err(InputError::InvalidRow {
            line: line.saturating_add(lines_before),
            reason,
        }),
        Err(error) => Err(error),
    }
}

/// Whether reading stops here: any error but a skipped row.
fn is_fatal(row: &Result<Row, InputError>) -> bool {
    matches!(row, Err(error) if !matches!(error, InputError::InvalidRow { .. }))
}

fn read_error(error: io::Error) -> InputError {
    InputError::Read(error.into())
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::io::Cursor;
    use std::path::Path;

    use super::*;

    /// Every item as `TransactionReader` gives it, errors as text.
    fn read_in_one_piece(input: &[u8]) -> Vec<Result<Row, String>> {
        match TransactionReader::new(input) {
            Ok(reader) => reader
                .map(|row| row.map_err(|error| error.to_string()))
                .collect(),
            Err(error) => vec![Err(error.to_string())],
        }
    }

    /// Every item as `ChunkedReader` gives it, errors as text.
    fn read_in_chunks(input: &[u8], workers: usize, chunk_size: u64) -> Vec<Result<Row, String>> {
        let bytes = input.to_vec();
        let open = move || Ok(Cursor::new(bytes.clone()));
        let workers = NonZeroUsize::new(workers).unwrap();
        match ChunkedReader::new(open().unwrap(), open, workers, chunk_size) {
            Ok(reader) => reader
                .map(|row| row.map_err(|error| error.to_string()))
                .collect(),
            Err(error) => vec![Err(error.to_string())],
        }
    }

    fn sample_inputs() -> Vec<(String, Vec<u8>)> {
        let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data");
        let mut inputs: Vec<_> = fs::read_dir(directory)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| !path.to_string_lossy().ends_with(".expected.csv"))
            .map(|path| (path.display().to_string(), fs::read(&path).unwrap()))
            .collect();
        inputs.sort();
        inputs
    }

    #[test]
    fn gives_the_same_rows_lines_and_errors_as_reading_in_one_piece() {
        for (name, input) in sample_inputs() {
            let expected = read_in_one_piece(&input);
            for chunk_size in [1, 2, 7, 16, 64, 1 << 20] {
                for workers in [1, 2, 3, 8] {
                    assert_eq!(
                        read_in_chunks(&input, workers, chunk_size),
                        expected,
                        "{name}, chunk size {chunk_size}, {workers} workers"
                    );
                }
            }
        }
    }

    #[test]
    #[allow(clippy::single_range_in_vec_init)] // one chunk is the point
    fn splits_just_after_line_breaks() {
        let input = b"aaaa\nbb\ncccccc\nd";
        let split = |chunk_size| split(&mut Cursor::new(input), 0..16, chunk_size).unwrap();
        assert_eq!(split(1), [0..5, 5..8, 8..15, 15..16]);
        assert_eq!(split(5), [0..5, 5..15, 15..16]);
        assert_eq!(split(6), [0..8, 8..15, 15..16]);
        assert_eq!(split(100), [0..16]);
        assert_eq!(split(15), [0..15, 15..16]);
    }

    #[test]
    fn splits_where_the_next_row_starts() {
        // Rows end after `\n`, but after the `\r` of `\r\n`; blank lines go with the next row.
        let input = b"aa\n\nbb\r\ncc\r\n\r\ndd";
        let chunks = split(&mut Cursor::new(input), 0..16, 1).unwrap();
        assert_eq!(chunks, [0..3, 3..7, 7..11, 11..16]);
    }
}
