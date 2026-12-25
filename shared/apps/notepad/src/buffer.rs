//! Piece-table buffer with lazy, chunked loading of large files.
//!
//! A 100 MB file opens by reading only the first bytes (encoding detection)
//! plus the first chunk; the rest is decoded on demand in 64 KiB byte
//! chunks through the [`FsBackend`], so opening never freezes on file size.
//! Decoded chunks are kept in a bounded LRU cache; evicted chunks are
//! re-read and re-decoded deterministically from their recorded byte range.
//!
//! Edits happen in an in-memory add buffer and a piece table, so a
//! keystroke costs O(pieces) metadata work plus the inserted text, never a
//! file rewrite. Document positions are `char` indices. While the source
//! scan is incomplete the unscanned tail is tracked separately and edits
//! are accepted only inside the scanned region; [`Buffer::scan_step`]
//! advances the scan (the front-end calls it on idle) and [`Buffer::scan_all`]
//! finishes it for explicit whole-file operations (save, replace-all).

use crate::encoding::{detect_prefix, Detection, LineEnding, StreamDecoder};
use crate::fs::FsBackend;
use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Bytes read per chunk from disk.
pub const CHUNK_BYTES: u64 = 64 * 1024;
/// Maximum decoded chunks kept in memory (about 16 MB worst case).
pub const CHUNK_CACHE_CAPACITY: usize = 64;
/// Char-step used when extending the line index.
const LINE_INDEX_STEP: usize = 64 * 1024;

/// Errors from buffer operations.
#[derive(Debug)]
pub enum BufferError {
    Io(std::io::Error),
    Decode(crate::encoding::DecodeError),
    /// Position outside the scanned region or document.
    OutOfRange {
        pos: usize,
        len: usize,
    },
    /// Operation needs the whole file scanned first.
    NotFullyScanned,
}

impl fmt::Display for BufferError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "I/O error: {e}"),
            Self::Decode(e) => write!(f, "{e}"),
            Self::OutOfRange { pos, len } => {
                write!(f, "position {pos} out of range (scanned length {len})")
            }
            Self::NotFullyScanned => write!(f, "operation requires a full scan"),
        }
    }
}

impl std::error::Error for BufferError {}

impl From<std::io::Error> for BufferError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

impl From<crate::encoding::DecodeError> for BufferError {
    fn from(e: crate::encoding::DecodeError) -> Self {
        Self::Decode(e)
    }
}

/// Progress of a background scan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScanProgress {
    /// Original-source chars decoded so far.
    pub scanned_chars: usize,
    /// Total original chars, once known.
    pub total_chars: Option<usize>,
    pub complete: bool,
}

/// A lazily loaded original text.
pub trait TextSource {
    /// Total chars, `None` while the scan is incomplete.
    fn total_chars(&self) -> Option<usize>;
    /// Original chars decoded so far.
    fn scanned_chars(&self) -> usize;
    /// Decode up to `max_new_chunks` more chunks.
    fn scan_step(&mut self, max_new_chunks: usize) -> Result<ScanProgress, BufferError>;
    /// Decode the rest of the source; returns total chars.
    fn scan_all(&mut self) -> Result<usize, BufferError>;
    /// Char at original index `idx` (must be < scanned_chars).
    fn char_at(&mut self, idx: usize) -> Result<char, BufferError>;
    /// Original char range `[start, end)` (end <= scanned_chars).
    fn slice(&mut self, start: usize, end: usize) -> Result<String, BufferError>;
    /// Byte length of the underlying file, when there is one.
    fn byte_len(&self) -> Option<u64>;
    /// Path of the underlying file, when there is one.
    fn path(&self) -> Option<&Path>;
}

/// In-memory source for new buffers and tests.
pub struct MemorySource {
    text: Vec<char>,
}

impl MemorySource {
    pub fn new(text: &str) -> Self {
        Self {
            text: text.chars().collect(),
        }
    }
}

impl TextSource for MemorySource {
    fn total_chars(&self) -> Option<usize> {
        Some(self.text.len())
    }
    fn scanned_chars(&self) -> usize {
        self.text.len()
    }
    fn scan_step(&mut self, _max_new_chunks: usize) -> Result<ScanProgress, BufferError> {
        Ok(ScanProgress {
            scanned_chars: self.text.len(),
            total_chars: Some(self.text.len()),
            complete: true,
        })
    }
    fn scan_all(&mut self) -> Result<usize, BufferError> {
        Ok(self.text.len())
    }
    fn char_at(&mut self, idx: usize) -> Result<char, BufferError> {
        self.text.get(idx).copied().ok_or(BufferError::OutOfRange {
            pos: idx,
            len: self.text.len(),
        })
    }
    fn slice(&mut self, start: usize, end: usize) -> Result<String, BufferError> {
        if end > self.text.len() || start > end {
            return Err(BufferError::OutOfRange {
                pos: end,
                len: self.text.len(),
            });
        }
        Ok(self.text[start..end].iter().collect())
    }
    fn byte_len(&self) -> Option<u64> {
        None
    }
    fn path(&self) -> Option<&Path> {
        None
    }
}

struct Chunk {
    chars: Vec<char>,
}

/// Lazy chunked file source. Chunk `i` covers the byte range
/// `[byte_starts[i], byte_starts[i+1])` and decodes deterministically from
/// `pending_at_start[i]` (at most 3 bytes), so evicted chunks rebuild
/// exactly.
pub struct ChunkedFileSource {
    fs: Arc<dyn FsBackend>,
    path: PathBuf,
    detection: Detection,
    byte_len: u64,
    byte_starts: Vec<u64>,
    pending_at_start: Vec<Vec<u8>>,
    char_starts: Vec<usize>,
    cache: HashMap<usize, Chunk>,
    lru: VecDeque<usize>,
    next_chunk: usize,
    byte_cursor: u64,
    complete: bool,
}

impl ChunkedFileSource {
    /// Open a file lazily: reads at most [`crate::encoding::DETECT_BYTES`]
    /// bytes for detection plus the first chunk on first access.
    pub fn open(fs: Arc<dyn FsBackend>, path: &Path) -> Result<(Self, Detection), BufferError> {
        let meta = fs.meta(path)?;
        let head_len = (meta.len_bytes as usize).min(crate::encoding::DETECT_BYTES);
        let head = fs.read_at(path, 0, head_len)?;
        let detection = detect_prefix(&head, meta.len_bytes > head_len as u64);
        let bom_len = if detection.bom {
            match detection.encoding {
                crate::encoding::Encoding::Utf8 => 3,
                _ => 2,
            }
        } else {
            0
        };
        let source = Self {
            fs,
            path: path.to_path_buf(),
            detection,
            byte_len: meta.len_bytes,
            byte_starts: vec![bom_len],
            pending_at_start: vec![Vec::new()],
            char_starts: vec![0],
            cache: HashMap::new(),
            lru: VecDeque::new(),
            next_chunk: 0,
            byte_cursor: bom_len,
            complete: meta.len_bytes == bom_len,
        };
        Ok((source, detection))
    }

    pub fn detection(&self) -> Detection {
        self.detection
    }

    fn cache_get(&mut self, idx: usize) -> Option<&Vec<char>> {
        if self.cache.contains_key(&idx) {
            self.lru.retain(|&i| i != idx);
            self.lru.push_back(idx);
            self.cache.get(&idx).map(|c| &c.chars)
        } else {
            None
        }
    }

    fn cache_put(&mut self, idx: usize, chars: Vec<char>) {
        if self.cache.len() >= CHUNK_CACHE_CAPACITY {
            if let Some(evict) = self.lru.pop_front() {
                self.cache.remove(&evict);
            }
        }
        self.lru.retain(|&i| i != idx);
        self.lru.push_back(idx);
        self.cache.insert(idx, Chunk { chars });
    }

    /// Decode chunk `idx` from its recorded byte range. Works both for
    /// never-scanned chunks (sequential build) and rebuilds after eviction.
    fn load_chunk(&mut self, idx: usize) -> Result<(), BufferError> {
        if self.cache.contains_key(&idx) {
            self.cache_get(idx);
            return Ok(());
        }
        if idx >= self.next_chunk {
            while self.next_chunk <= idx && !self.complete {
                self.build_next_chunk()?;
            }
            if self.cache.contains_key(&idx) {
                self.cache_get(idx);
                return Ok(());
            }
        }
        if idx >= self.next_chunk {
            return Err(BufferError::OutOfRange {
                pos: idx,
                len: self.next_chunk,
            });
        }
        let start = self.byte_starts[idx];
        let end = self.byte_starts[idx + 1];
        let pending = self.pending_at_start[idx].clone();
        let bytes = self.fs.read_at(&self.path, start, (end - start) as usize)?;
        let mut decoder = StreamDecoder::new(self.detection.encoding);
        decoder.set_pending(pending, start as usize);
        let mut text = String::new();
        decoder.feed(&bytes, &mut text)?;
        if end == self.byte_len {
            decoder.finish(&mut text)?;
        }
        self.cache_put(idx, text.chars().collect());
        Ok(())
    }

    /// Read the next byte block and record it as a new chunk.
    fn build_next_chunk(&mut self) -> Result<(), BufferError> {
        let idx = self.next_chunk;
        let start = self.byte_cursor;
        let want = CHUNK_BYTES.min(self.byte_len - start);
        let bytes = self.fs.read_at(&self.path, start, want as usize)?;
        if bytes.is_empty() {
            self.complete = true;
            return Ok(());
        }
        let pending = self.pending_at_start[idx].clone();
        let mut decoder = StreamDecoder::new(self.detection.encoding);
        decoder.set_pending(pending, start as usize);
        let mut text = String::new();
        decoder.feed(&bytes, &mut text)?;
        let end = start + bytes.len() as u64;
        let at_eof = end >= self.byte_len;
        if at_eof {
            decoder.finish(&mut text)?;
        }
        let chars: Vec<char> = text.chars().collect();
        // Decoder state after this block becomes the next chunk's pending.
        let next_pending = decoder.pending_bytes();
        self.byte_cursor = end;
        self.byte_starts.push(end);
        self.pending_at_start.push(next_pending);
        self.char_starts.push(self.char_starts[idx] + chars.len());
        self.cache_put(idx, chars);
        self.next_chunk += 1;
        if at_eof {
            self.complete = true;
        }
        Ok(())
    }

    fn chunk_of(&self, char_idx: usize) -> Option<usize> {
        if char_idx >= self.scanned_chars() {
            return None;
        }
        // Last chunk whose char_start <= char_idx.
        let idx = self.char_starts.partition_point(|&s| s <= char_idx) - 1;
        Some(idx)
    }
}

impl TextSource for ChunkedFileSource {
    fn total_chars(&self) -> Option<usize> {
        if self.complete {
            Some(self.scanned_chars())
        } else {
            None
        }
    }

    fn scanned_chars(&self) -> usize {
        self.char_starts[self.next_chunk]
    }

    fn scan_step(&mut self, max_new_chunks: usize) -> Result<ScanProgress, BufferError> {
        let mut built = 0;
        while built < max_new_chunks && !self.complete {
            self.build_next_chunk()?;
            built += 1;
        }
        Ok(ScanProgress {
            scanned_chars: self.scanned_chars(),
            total_chars: self.total_chars(),
            complete: self.complete,
        })
    }

    fn scan_all(&mut self) -> Result<usize, BufferError> {
        while !self.complete {
            self.build_next_chunk()?;
        }
        Ok(self.scanned_chars())
    }

    fn char_at(&mut self, idx: usize) -> Result<char, BufferError> {
        let chunk_idx = self.chunk_of(idx).ok_or(BufferError::OutOfRange {
            pos: idx,
            len: self.scanned_chars(),
        })?;
        self.load_chunk(chunk_idx)?;
        let offset = idx - self.char_starts[chunk_idx];
        let chars = self.cache_get(chunk_idx).expect("chunk loaded");
        chars.get(offset).copied().ok_or(BufferError::OutOfRange {
            pos: idx,
            len: self.scanned_chars(),
        })
    }

    fn slice(&mut self, start: usize, end: usize) -> Result<String, BufferError> {
        if start > end || end > self.scanned_chars() {
            return Err(BufferError::OutOfRange {
                pos: end,
                len: self.scanned_chars(),
            });
        }
        if start == end {
            return Ok(String::new());
        }
        let first = self.chunk_of(start).expect("start in range");
        let last = self.chunk_of(end - 1).expect("end in range");
        let mut out = String::new();
        for idx in first..=last {
            self.load_chunk(idx)?;
            let chunk_start = self.char_starts[idx];
            let chars = self.cache_get(idx).expect("chunk loaded");
            let from = start.saturating_sub(chunk_start);
            let to = (end - chunk_start).min(chars.len());
            out.extend(chars[from..to].iter());
        }
        Ok(out)
    }

    fn byte_len(&self) -> Option<u64> {
        Some(self.byte_len)
    }

    fn path(&self) -> Option<&Path> {
        Some(&self.path)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PieceSrc {
    Original,
    Add,
}

#[derive(Debug, Clone, Copy)]
struct Piece {
    src: PieceSrc,
    start: usize,
    len: usize,
}

/// A piece-table text buffer over a lazy source.
pub struct Buffer {
    source: Box<dyn TextSource>,
    pieces: Vec<Piece>,
    add_buffer: Vec<char>,
    /// Original char offset where the unscanned tail begins. `None` when
    /// the source is fully scanned.
    tail_start: Option<usize>,
    line_starts: Vec<usize>,
    line_indexed_up_to: usize,
    line_pending_cr: Option<usize>,
    line_index_complete: bool,
}

impl Buffer {
    /// Open a file lazily. Returns the buffer and the detected encoding.
    pub fn open_file(
        fs: Arc<dyn FsBackend>,
        path: &Path,
    ) -> Result<(Self, Detection), BufferError> {
        let (source, detection) = ChunkedFileSource::open(fs, path)?;
        let scanned = source.scanned_chars();
        let complete = source.total_chars().is_some();
        let mut buffer = Self {
            source: Box::new(source),
            pieces: Vec::new(),
            add_buffer: Vec::new(),
            tail_start: if complete { None } else { Some(scanned) },
            line_starts: vec![0],
            line_indexed_up_to: 0,
            line_pending_cr: None,
            line_index_complete: false,
        };
        if complete {
            let total = buffer.source.total_chars().unwrap_or(0);
            if total > 0 {
                buffer.pieces.push(Piece {
                    src: PieceSrc::Original,
                    start: 0,
                    len: total,
                });
            }
            buffer.line_index_complete = total == 0;
        }
        Ok((buffer, detection))
    }

    /// A buffer from in-memory text (new files, tests).
    pub fn from_text(text: &str) -> Self {
        let len = text.chars().count();
        let mut pieces = Vec::new();
        if len > 0 {
            pieces.push(Piece {
                src: PieceSrc::Original,
                start: 0,
                len,
            });
        }
        Self {
            source: Box::new(MemorySource::new(text)),
            pieces,
            add_buffer: Vec::new(),
            tail_start: None,
            line_starts: vec![0],
            line_indexed_up_to: 0,
            line_pending_cr: None,
            line_index_complete: len == 0,
        }
    }

    /// Total document chars, `None` while the tail is unscanned.
    pub fn len(&self) -> Option<usize> {
        if self.tail_start.is_some() {
            None
        } else {
            Some(self.scanned_len())
        }
    }

    /// Whether the document is fully scanned and contains no characters.
    pub fn is_empty(&self) -> bool {
        self.len() == Some(0)
    }

    /// Document chars available right now (scanned region).
    pub fn scanned_len(&self) -> usize {
        self.pieces.iter().map(|p| p.len).sum()
    }

    pub fn is_fully_scanned(&self) -> bool {
        self.tail_start.is_none()
    }

    pub fn source_byte_len(&self) -> Option<u64> {
        self.source.byte_len()
    }

    pub fn source_path(&self) -> Option<&Path> {
        self.source.path()
    }

    /// Advance the background scan and integrate newly scanned original
    /// text into the piece table ahead of the tail.
    pub fn scan_step(&mut self, max_new_chunks: usize) -> Result<ScanProgress, BufferError> {
        let progress = self.source.scan_step(max_new_chunks)?;
        self.integrate_scan();
        Ok(progress)
    }

    /// Scan the whole source and integrate it.
    pub fn scan_all(&mut self) -> Result<usize, BufferError> {
        let total = self.source.scan_all()?;
        self.integrate_scan();
        Ok(total)
    }

    /// Move newly scanned original chars from the tail into a piece.
    fn integrate_scan(&mut self) {
        let scanned = self.source.scanned_chars();
        let complete = self.source.total_chars().is_some();
        let Some(tail) = self.tail_start else {
            return;
        };
        if scanned > tail {
            let new_len = scanned - tail;
            let extend = self
                .pieces
                .last()
                .is_some_and(|p| p.src == PieceSrc::Original && p.start + p.len == tail);
            if extend {
                if let Some(last) = self.pieces.last_mut() {
                    last.len += new_len;
                }
            } else {
                self.pieces.push(Piece {
                    src: PieceSrc::Original,
                    start: tail,
                    len: new_len,
                });
            }
        }
        if complete {
            self.tail_start = None;
        } else {
            self.tail_start = Some(scanned);
        }
    }

    fn check_scanned(&self, pos: usize) -> Result<(), BufferError> {
        let len = self.scanned_len();
        if pos > len {
            Err(BufferError::OutOfRange { pos, len })
        } else {
            Ok(())
        }
    }

    /// Locate the piece containing document position `pos` (pos may equal
    /// scanned_len, yielding the insertion point at the end).
    fn locate(&self, pos: usize) -> (usize, usize) {
        let mut acc = 0;
        for (i, p) in self.pieces.iter().enumerate() {
            if pos < acc + p.len {
                return (i, pos - acc);
            }
            acc += p.len;
        }
        (self.pieces.len(), pos - acc)
    }

    /// Split the piece at `idx` so that `offset` starts a new piece.
    fn split_at(&mut self, idx: usize, offset: usize) {
        if idx >= self.pieces.len() {
            return;
        }
        let p = self.pieces[idx];
        if offset == 0 || offset >= p.len {
            return;
        }
        let right = Piece {
            src: p.src,
            start: p.start + offset,
            len: p.len - offset,
        };
        self.pieces[idx].len = offset;
        self.pieces.insert(idx + 1, right);
    }

    /// Insert text at document char position `pos`.
    pub fn insert(&mut self, pos: usize, text: &str) -> Result<(), BufferError> {
        self.check_scanned(pos)?;
        if text.is_empty() {
            return Ok(());
        }
        let (idx, offset) = self.locate(pos);
        self.split_at(idx, offset);
        let start = self.add_buffer.len();
        let len = text.chars().count();
        self.add_buffer.extend(text.chars());
        self.pieces.insert(
            idx + usize::from(offset > 0),
            Piece {
                src: PieceSrc::Add,
                start,
                len,
            },
        );
        self.line_index_complete = false;
        Ok(())
    }

    /// Delete document char range `[start, end)`, returning the deleted
    /// text.
    pub fn delete(&mut self, start: usize, end: usize) -> Result<String, BufferError> {
        self.check_scanned(end)?;
        if start > end {
            return Err(BufferError::OutOfRange {
                pos: start,
                len: self.scanned_len(),
            });
        }
        if start == end {
            return Ok(String::new());
        }
        let deleted = self.slice(start, end)?;
        let (start_idx, start_off) = self.locate(start);
        self.split_at(start_idx, start_off);
        let (end_idx, end_off) = self.locate(end);
        self.split_at(end_idx, end_off);
        // Pieces strictly between the split points are fully deleted.
        let from = start_idx + usize::from(start_off > 0);
        let to = end_idx + usize::from(end_off > 0);
        self.pieces.drain(from..to);
        self.merge_adjacent();
        self.line_index_complete = false;
        Ok(deleted)
    }

    fn merge_adjacent(&mut self) {
        let mut merged: Vec<Piece> = Vec::with_capacity(self.pieces.len());
        for p in self.pieces.drain(..) {
            if let Some(last) = merged.last_mut() {
                if last.src == p.src && last.start + last.len == p.start {
                    last.len += p.len;
                    continue;
                }
            }
            merged.push(p);
        }
        self.pieces = merged;
    }

    /// Char at document position `idx`.
    pub fn char_at(&mut self, idx: usize) -> Result<char, BufferError> {
        self.check_scanned(idx + 1)?;
        let (piece_idx, offset) = self.locate(idx);
        let piece = *self.pieces.get(piece_idx).ok_or(BufferError::OutOfRange {
            pos: idx,
            len: self.scanned_len(),
        })?;
        match piece.src {
            PieceSrc::Original => self.source.char_at(piece.start + offset),
            PieceSrc::Add => Ok(self.add_buffer[piece.start + offset]),
        }
    }

    /// Document char range `[start, end)` as a String.
    pub fn slice(&mut self, start: usize, end: usize) -> Result<String, BufferError> {
        self.check_scanned(end)?;
        if start > end {
            return Err(BufferError::OutOfRange {
                pos: start,
                len: self.scanned_len(),
            });
        }
        let mut out = String::new();
        let mut acc = 0;
        for p in &self.pieces {
            let piece_start = acc;
            let piece_end = acc + p.len;
            acc = piece_end;
            if piece_end <= start || piece_start >= end {
                continue;
            }
            let from = start.max(piece_start) - piece_start;
            let to = end.min(piece_end) - piece_start;
            match p.src {
                PieceSrc::Original => {
                    out.push_str(&self.source.slice(p.start + from, p.start + to)?);
                }
                PieceSrc::Add => {
                    out.extend(self.add_buffer[p.start + from..p.start + to].iter());
                }
            }
        }
        Ok(out)
    }

    /// The whole document text. Scans the source fully first.
    pub fn text(&mut self) -> Result<String, BufferError> {
        self.scan_all()?;
        let len = self.scanned_len();
        self.slice(0, len)
    }

    /// Ensure the line index covers document position `pos`, scanning the
    /// source as needed. Returns the number of known line starts.
    pub fn ensure_line_index(&mut self, pos: usize) -> Result<usize, BufferError> {
        loop {
            if self.line_indexed_up_to >= pos || self.line_index_complete {
                return Ok(self.line_starts.len());
            }
            if self.line_indexed_up_to >= self.scanned_len() && !self.is_fully_scanned() {
                self.scan_step(4)?;
                continue;
            }
            let to = (self.line_indexed_up_to + LINE_INDEX_STEP).min(self.scanned_len());
            if to == self.line_indexed_up_to {
                self.line_index_complete = self.is_fully_scanned();
                if self.line_index_complete {
                    if let Some(pending) = self.line_pending_cr.take() {
                        self.line_starts.push(pending);
                    }
                    return Ok(self.line_starts.len());
                }
                continue;
            }
            let text = self.slice(self.line_indexed_up_to, to)?;
            self.index_line_breaks(&text, self.line_indexed_up_to);
            self.line_indexed_up_to = to;
            if to >= self.scanned_len() && self.is_fully_scanned() {
                self.line_index_complete = true;
                if let Some(pending) = self.line_pending_cr.take() {
                    self.line_starts.push(pending);
                }
            }
        }
    }

    fn index_line_breaks(&mut self, text: &str, base: usize) {
        for (i, c) in text.chars().enumerate() {
            let p = base + i;
            if let Some(pending) = self.line_pending_cr.take() {
                if c == '\n' {
                    // CRLF: one break consuming both chars.
                    self.line_starts.push(p + 1);
                    continue;
                }
                // Lone CR: the break ended where the next char starts.
                self.line_starts.push(pending);
            }
            match c {
                '\r' => self.line_pending_cr = Some(p + 1),
                '\n' => self.line_starts.push(p + 1),
                _ => {}
            }
        }
    }

    /// 0-based char offset of the start of `line` (0-based), scanning as
    /// needed. `None` when the line does not exist.
    pub fn line_start(&mut self, line: usize) -> Result<Option<usize>, BufferError> {
        loop {
            if line < self.line_starts.len() {
                return Ok(Some(self.line_starts[line]));
            }
            if self.line_index_complete {
                return Ok(None);
            }
            let before = self.line_starts.len();
            let target = self
                .line_starts
                .last()
                .copied()
                .unwrap_or(0)
                .max(self.line_indexed_up_to);
            self.ensure_line_index(target + LINE_INDEX_STEP)?;
            if self.line_starts.len() == before && self.line_index_complete {
                return Ok(None);
            }
        }
    }

    /// Total line count. Scans the whole document.
    pub fn line_count(&mut self) -> Result<usize, BufferError> {
        self.scan_all()?;
        let len = self.scanned_len();
        self.ensure_line_index(len)?;
        Ok(self.line_starts.len())
    }

    /// 1-based (line, column) for document position `pos`.
    pub fn line_col(&mut self, pos: usize) -> Result<(usize, usize), BufferError> {
        self.check_scanned(pos)?;
        self.ensure_line_index(pos)?;
        let line = self.line_starts.partition_point(|&s| s <= pos) - 1;
        let col = pos - self.line_starts[line];
        Ok((line + 1, col + 1))
    }

    /// Detected line-ending style of the scanned text so far.
    pub fn detect_line_ending(&mut self) -> Result<LineEnding, BufferError> {
        let len = self.scanned_len();
        let sample_len = len.min(64 * 1024);
        let text = self.slice(0, sample_len)?;
        Ok(LineEnding::detect(&text))
    }
}
