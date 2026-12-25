//! Character encoding and line-ending detection, decode and encode.
//!
//! Supported encodings: UTF-8 (with or without BOM), UTF-16 LE/BE (with or
//! without BOM, detected heuristically when the BOM is missing) and
//! Windows-1252 as the legacy single-byte fallback (clean-room table, no
//! copied data). Detection never guesses silently at save time: the detected
//! encoding travels with the tab, is shown in the status model, and save
//! re-encodes with exactly that encoding. Characters that cannot be
//! represented in the tab's encoding fail the save with an explicit error
//! instead of being replaced.
//!
//! Line endings are preserved byte-for-byte: the buffer keeps the original
//! `\r\n`/`\n`/`\r` sequences, and only newly inserted newlines use the
//! tab's dominant ending.

use serde::{Deserialize, Serialize};
use std::fmt;

/// A character encoding the editor can load and save.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Encoding {
    Utf8,
    Utf16Le,
    Utf16Be,
    Windows1252,
}

impl Encoding {
    /// Short name for the visible encoding indicator.
    pub fn name(self) -> &'static str {
        match self {
            Self::Utf8 => "UTF-8",
            Self::Utf16Le => "UTF-16 LE",
            Self::Utf16Be => "UTF-16 BE",
            Self::Windows1252 => "Windows-1252",
        }
    }

    pub fn all() -> &'static [Encoding] {
        &[
            Encoding::Utf8,
            Encoding::Utf16Le,
            Encoding::Utf16Be,
            Encoding::Windows1252,
        ]
    }
}

impl fmt::Display for Encoding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// Line-ending style detected in a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LineEnding {
    Crlf,
    Lf,
    Cr,
    /// More than one style present. The dominant style is used for newly
    /// typed newlines; existing bytes are never rewritten.
    Mixed,
}

impl LineEnding {
    pub fn name(self) -> &'static str {
        match self {
            Self::Crlf => "CRLF",
            Self::Lf => "LF",
            Self::Cr => "CR",
            Self::Mixed => "mixed",
        }
    }

    /// The byte sequence inserted when the user presses Enter.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Crlf | Self::Mixed => "\r\n",
            Self::Lf => "\n",
            Self::Cr => "\r",
        }
    }

    /// Detect the line-ending style of decoded text.
    pub fn detect(text: &str) -> LineEnding {
        let counts = LineEndingCounts::count(text);
        counts.style()
    }

    /// The dominant style among the counted endings (ties break toward
    /// CRLF, then LF, then CR).
    pub fn dominant(self) -> LineEnding {
        match self {
            LineEnding::Mixed => LineEnding::Crlf,
            other => other,
        }
    }
}

/// Counts of each line-ending kind in a text.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LineEndingCounts {
    pub crlf: usize,
    pub lf: usize,
    pub cr: usize,
}

impl LineEndingCounts {
    pub fn count(text: &str) -> Self {
        let bytes = text.as_bytes();
        let mut counts = Self::default();
        let mut i = 0;
        while i < bytes.len() {
            match bytes[i] {
                b'\r' => {
                    if i + 1 < bytes.len() && bytes[i + 1] == b'\n' {
                        counts.crlf += 1;
                        i += 2;
                    } else {
                        counts.cr += 1;
                        i += 1;
                    }
                }
                b'\n' => {
                    counts.lf += 1;
                    i += 1;
                }
                _ => i += 1,
            }
        }
        counts
    }

    pub fn style(&self) -> LineEnding {
        let kinds = [self.crlf, self.lf, self.cr]
            .iter()
            .filter(|&&n| n > 0)
            .count();
        match kinds {
            0 => LineEnding::Lf,
            1 => {
                if self.crlf > 0 {
                    LineEnding::Crlf
                } else if self.lf > 0 {
                    LineEnding::Lf
                } else {
                    LineEnding::Cr
                }
            }
            _ => LineEnding::Mixed,
        }
    }

    /// The most frequent ending; ties break CRLF > LF > CR. Used as the
    /// ending for newly typed newlines in mixed files.
    pub fn dominant(&self) -> LineEnding {
        if self.crlf >= self.lf && self.crlf >= self.cr && self.crlf > 0 {
            LineEnding::Crlf
        } else if self.lf >= self.cr && self.lf > 0 {
            LineEnding::Lf
        } else if self.cr > 0 {
            LineEnding::Cr
        } else {
            LineEnding::Lf
        }
    }
}

/// Result of sniffing a file's first bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Detection {
    pub encoding: Encoding,
    pub bom: bool,
}

impl Detection {
    /// Label for the visible indicator, e.g. `UTF-16 LE (BOM)`.
    pub fn indicator(&self) -> String {
        if self.bom {
            format!("{} (BOM)", self.encoding.name())
        } else {
            self.encoding.name().to_string()
        }
    }
}

/// How many bytes encoding detection inspects at most.
pub const DETECT_BYTES: usize = 64 * 1024;

/// Detect the encoding from the first bytes of a file.
///
/// Order: BOMs first, then a UTF-16 heuristic for BOM-less UTF-16 text
/// (many NUL bytes on one side), then strict UTF-8 validation, then
/// Windows-1252 as the legacy fallback.
pub fn detect(bytes: &[u8]) -> Detection {
    detect_impl(bytes, false)
}

/// Detect from a prefix of a larger file. When `more_follows` is set, a
/// sample that ends mid-UTF-8-sequence still counts as UTF-8 (the sequence
/// continues in the next bytes); a short sample that ends mid-sequence is
/// genuinely truncated and falls back to Windows-1252.
pub fn detect_prefix(bytes: &[u8], more_follows: bool) -> Detection {
    detect_impl(bytes, more_follows)
}

fn detect_impl(bytes: &[u8], more_follows: bool) -> Detection {
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return Detection {
            encoding: Encoding::Utf8,
            bom: true,
        };
    }
    if bytes.starts_with(&[0xFF, 0xFE]) {
        return Detection {
            encoding: Encoding::Utf16Le,
            bom: true,
        };
    }
    if bytes.starts_with(&[0xFE, 0xFF]) {
        return Detection {
            encoding: Encoding::Utf16Be,
            bom: true,
        };
    }
    if looks_like_utf16(bytes) == Some(Encoding::Utf16Le) {
        return Detection {
            encoding: Encoding::Utf16Le,
            bom: false,
        };
    }
    if looks_like_utf16(bytes) == Some(Encoding::Utf16Be) {
        return Detection {
            encoding: Encoding::Utf16Be,
            bom: false,
        };
    }
    match std::str::from_utf8(bytes) {
        Ok(_) => {
            return Detection {
                encoding: Encoding::Utf8,
                bom: false,
            };
        }
        Err(e) if more_follows && e.error_len().is_none() && e.valid_up_to() > 0 => {
            // The sample was cut mid-sequence; the rest of the file
            // continues it. Still UTF-8.
            return Detection {
                encoding: Encoding::Utf8,
                bom: false,
            };
        }
        Err(_) => {}
    }
    Detection {
        encoding: Encoding::Windows1252,
        bom: false,
    }
}

/// Heuristic: BOM-less UTF-16 text of ASCII content has NUL bytes on every
/// other position. Require a meaningful sample and a strong majority.
fn looks_like_utf16(bytes: &[u8]) -> Option<Encoding> {
    let sample = &bytes[..bytes.len().min(DETECT_BYTES)];
    if sample.len() < 32 {
        return None;
    }
    let mut even_nuls = 0usize;
    let mut odd_nuls = 0usize;
    for (i, b) in sample.iter().enumerate() {
        if *b == 0 {
            if i % 2 == 0 {
                even_nuls += 1;
            } else {
                odd_nuls += 1;
            }
        }
    }
    let pairs = sample.len() / 2;
    let threshold = pairs / 4; // at least 25% of positions NUL on one side
    if odd_nuls > threshold && odd_nuls > even_nuls * 4 {
        Some(Encoding::Utf16Le)
    } else if even_nuls > threshold && even_nuls > odd_nuls * 4 {
        Some(Encoding::Utf16Be)
    } else {
        None
    }
}

/// Errors from decoding. Decoding is strict: invalid input is an error,
/// never a silent replacement character.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodeError {
    pub byte_offset: usize,
    pub message: String,
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "decode error at byte {}: {}",
            self.byte_offset, self.message
        )
    }
}

impl std::error::Error for DecodeError {}

/// A character that cannot be represented in the target encoding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnmappableChar {
    pub char_index: usize,
    pub ch: char,
}

/// Errors from encoding. Save fails explicitly rather than replacing
/// characters silently.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncodeError {
    pub unmappable: Vec<UnmappableChar>,
}

impl fmt::Display for EncodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.unmappable.first() {
            Some(first) => write!(
                f,
                "{} character(s) cannot be saved as {}: first is {:?} at char {}",
                self.unmappable.len(),
                Encoding::Windows1252,
                first.ch,
                first.char_index
            ),
            None => write!(f, "encode error"),
        }
    }
}

impl std::error::Error for EncodeError {}

/// Decode a whole byte buffer. `bom` says whether a BOM is expected and
/// stripped; the BOM is never part of the returned text.
pub fn decode(detection: Detection, bytes: &[u8]) -> Result<String, DecodeError> {
    let body = if detection.bom {
        match detection.encoding {
            Encoding::Utf8 => &bytes[3..],
            Encoding::Utf16Le | Encoding::Utf16Be => &bytes[2..],
            Encoding::Windows1252 => bytes,
        }
    } else {
        bytes
    };
    let mut decoder = StreamDecoder::new(detection.encoding);
    let mut out = String::new();
    decoder.feed(body, &mut out)?;
    decoder.finish(&mut out)?;
    Ok(out)
}

/// Encode text back to bytes with the tab's encoding, adding the BOM when
/// the file had one. Fails with [`EncodeError`] listing every unmappable
/// character instead of replacing them.
pub fn encode(encoding: Encoding, bom: bool, text: &str) -> Result<Vec<u8>, EncodeError> {
    let mut out = Vec::with_capacity(text.len() + 3);
    if bom {
        match encoding {
            Encoding::Utf8 => out.extend_from_slice(&[0xEF, 0xBB, 0xBF]),
            Encoding::Utf16Le => out.extend_from_slice(&[0xFF, 0xFE]),
            Encoding::Utf16Be => out.extend_from_slice(&[0xFE, 0xFF]),
            Encoding::Windows1252 => {}
        }
    }
    match encoding {
        Encoding::Utf8 => out.extend_from_slice(text.as_bytes()),
        Encoding::Utf16Le | Encoding::Utf16Be => {
            let mut units: Vec<u16> = text.encode_utf16().collect();
            if encoding == Encoding::Utf16Be {
                for u in units.iter_mut() {
                    *u = u.swap_bytes();
                }
            }
            for u in units {
                out.extend_from_slice(&u.to_le_bytes());
            }
        }
        Encoding::Windows1252 => {
            let mut unmappable = Vec::new();
            for (idx, ch) in text.chars().enumerate() {
                match encode_1252_char(ch) {
                    Some(b) => out.push(b),
                    None => unmappable.push(UnmappableChar {
                        char_index: idx,
                        ch,
                    }),
                }
            }
            if !unmappable.is_empty() {
                return Err(EncodeError { unmappable });
            }
        }
    }
    Ok(out)
}

/// Incremental decoder used by the chunked lazy file source. Incomplete
/// trailing code units are kept in `pending` between `feed` calls.
pub struct StreamDecoder {
    encoding: Encoding,
    pending: Vec<u8>,
    /// Absolute byte offset of the next byte that will be fed.
    next_offset: usize,
    /// Absolute byte offset of the buffer currently being decoded.
    base_offset: usize,
}

impl StreamDecoder {
    pub fn new(encoding: Encoding) -> Self {
        Self {
            encoding,
            pending: Vec::new(),
            next_offset: 0,
            base_offset: 0,
        }
    }

    /// Seed the decoder with pending bytes whose first byte sits at
    /// absolute `offset`. Used to rebuild a chunk from its byte range.
    pub fn set_pending(&mut self, pending: Vec<u8>, offset: usize) {
        self.next_offset = offset + pending.len();
        self.pending = pending;
    }

    /// The pending (undecoded) bytes after the last `feed`.
    pub fn pending_bytes(&self) -> Vec<u8> {
        self.pending.clone()
    }

    /// Feed the next byte chunk. Appends decoded text to `out`.
    pub fn feed(&mut self, bytes: &[u8], out: &mut String) -> Result<(), DecodeError> {
        let mut buf = std::mem::take(&mut self.pending);
        self.base_offset = self.next_offset - buf.len();
        buf.extend_from_slice(bytes);
        self.next_offset += bytes.len();
        let consumed = match self.encoding {
            Encoding::Utf8 => self.feed_utf8(&buf, out)?,
            Encoding::Utf16Le | Encoding::Utf16Be => {
                self.feed_utf16(&buf, out, self.encoding == Encoding::Utf16Be)?
            }
            Encoding::Windows1252 => {
                for &b in &buf {
                    out.push(decode_1252_byte(b));
                }
                buf.len()
            }
        };
        self.pending = buf[consumed..].to_vec();
        Ok(())
    }

    /// Flush at end of file. An incomplete trailing unit is an error.
    pub fn finish(&mut self, out: &mut String) -> Result<(), DecodeError> {
        if self.pending.is_empty() {
            return Ok(());
        }
        let buf = std::mem::take(&mut self.pending);
        match self.encoding {
            Encoding::Windows1252 => {
                for &b in &buf {
                    out.push(decode_1252_byte(b));
                }
                Ok(())
            }
            _ => Err(DecodeError {
                byte_offset: self.next_offset - buf.len(),
                message: format!(
                    "truncated {} sequence at end of input",
                    self.encoding.name()
                ),
            }),
        }
    }

    /// Decode as much UTF-8 as possible; return bytes consumed. An invalid
    /// (not merely incomplete) sequence is an error.
    fn feed_utf8(&self, buf: &[u8], out: &mut String) -> Result<usize, DecodeError> {
        match std::str::from_utf8(buf) {
            Ok(s) => {
                out.push_str(s);
                Ok(buf.len())
            }
            Err(e) => {
                let valid = e.valid_up_to();
                if valid > 0 {
                    // SAFETY: from_utf8 reported this prefix as valid.
                    out.push_str(unsafe { std::str::from_utf8_unchecked(&buf[..valid]) });
                }
                match e.error_len() {
                    Some(len) => Err(DecodeError {
                        byte_offset: self.base_offset + valid,
                        message: format!("invalid UTF-8 sequence of {len} byte(s)"),
                    }),
                    None => Ok(valid), // incomplete tail stays pending
                }
            }
        }
    }

    /// Decode complete UTF-16 units; keep an odd trailing byte or a lone
    /// high surrogate pending. Unpaired surrogates are an error.
    fn feed_utf16(
        &self,
        buf: &[u8],
        out: &mut String,
        big_endian: bool,
    ) -> Result<usize, DecodeError> {
        let complete = buf.len() / 2 * 2;
        let mut units: Vec<u16> = Vec::with_capacity(complete / 2);
        for pair in buf[..complete].chunks_exact(2) {
            let u = if big_endian {
                u16::from_be_bytes([pair[0], pair[1]])
            } else {
                u16::from_le_bytes([pair[0], pair[1]])
            };
            units.push(u);
        }
        // Hold back a trailing high surrogate: its pair may be in the next
        // chunk.
        let mut usable = units.len();
        if let Some(&last) = units.last() {
            if (0xD800..0xDC00).contains(&last) {
                usable -= 1;
            }
        }
        let mut consumed_units = 0usize;
        while consumed_units < usable {
            let u = units[consumed_units];
            if (0xD800..0xDC00).contains(&u) {
                if consumed_units + 1 < usable {
                    let lo = units[consumed_units + 1];
                    if (0xDC00..0xE000).contains(&lo) {
                        let c = 0x10000 + (((u as u32 - 0xD800) << 10) | (lo as u32 - 0xDC00));
                        out.push(char::from_u32(c).ok_or(DecodeError {
                            byte_offset: self.base_offset + consumed_units * 2,
                            message: "invalid surrogate pair".to_string(),
                        })?);
                        consumed_units += 2;
                        continue;
                    }
                    return Err(DecodeError {
                        byte_offset: self.base_offset + consumed_units * 2,
                        message: "high surrogate not followed by low surrogate".to_string(),
                    });
                }
                break;
            }
            if (0xDC00..0xE000).contains(&u) {
                return Err(DecodeError {
                    byte_offset: self.base_offset + consumed_units * 2,
                    message: "unpaired low surrogate".to_string(),
                });
            }
            out.push(char::from_u32(u as u32).ok_or(DecodeError {
                byte_offset: self.base_offset + consumed_units * 2,
                message: "invalid UTF-16 unit".to_string(),
            })?);
            consumed_units += 1;
        }
        Ok(consumed_units * 2)
    }
}

/// Windows-1252 high half (0x80..=0x9F). Undefined bytes map to the
/// corresponding C1 control, matching the WHATWG encoding standard.
/// Lower bytes map to the same code point.
const CP1252_HIGH: [char; 32] = [
    '\u{20AC}', '\u{0081}', '\u{201A}', '\u{0192}', '\u{201E}', '\u{2026}', '\u{2020}', '\u{2021}',
    '\u{02C6}', '\u{2030}', '\u{0160}', '\u{2039}', '\u{0152}', '\u{008D}', '\u{017D}', '\u{008F}',
    '\u{0090}', '\u{2018}', '\u{2019}', '\u{201C}', '\u{201D}', '\u{2022}', '\u{2013}', '\u{2014}',
    '\u{02DC}', '\u{2122}', '\u{0161}', '\u{203A}', '\u{0153}', '\u{009D}', '\u{017E}', '\u{0178}',
];

pub fn decode_1252_byte(b: u8) -> char {
    match b {
        0x80..=0x9F => CP1252_HIGH[(b - 0x80) as usize],
        _ => b as char,
    }
}

pub fn encode_1252_char(ch: char) -> Option<u8> {
    let cp = ch as u32;
    if cp <= 0x7F || (0xA0..=0xFF).contains(&cp) {
        return Some(cp as u8);
    }
    // Reverse table lookup only. The five undefined bytes (0x81, 0x8D,
    // 0x8F, 0x90, 0x9D) decode to their C1 control and encode back through
    // the table; other C1 controls are unmappable and fail the save
    // explicitly, matching the WHATWG encoding standard.
    CP1252_HIGH
        .iter()
        .position(|&c| c == ch)
        .map(|i| 0x80 + i as u8)
}
