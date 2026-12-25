mod common;

use common::{RefText, Rng};
use notepad::buffer::{Buffer, CHUNK_BYTES};
use notepad::fake::FakeFs;
use std::path::Path;
use std::sync::Arc;

fn big_file(fs: &Arc<FakeFs>, path: &Path, lines: usize) -> String {
    let mut content = String::new();
    for i in 0..lines {
        content.push_str(&format!(
            "line {i:06} with some text and more text to pad it out\n"
        ));
    }
    fs.put_file_direct(path, content.as_bytes());
    content
}

#[test]
fn insert_delete_slice_basics() {
    let mut buf = Buffer::from_text("hello world");
    buf.insert(5, ",").unwrap();
    assert_eq!(buf.slice(0, buf.scanned_len()).unwrap(), "hello, world");
    let deleted = buf.delete(5, 6).unwrap();
    assert_eq!(deleted, ",");
    assert_eq!(buf.slice(0, buf.scanned_len()).unwrap(), "hello world");
    buf.insert(11, "!").unwrap();
    assert_eq!(buf.slice(0, buf.scanned_len()).unwrap(), "hello world!");
}

#[test]
fn insert_at_boundaries() {
    let mut buf = Buffer::from_text("ab");
    buf.insert(0, "x").unwrap();
    buf.insert(3, "y").unwrap();
    buf.insert(2, "z").unwrap();
    assert_eq!(buf.slice(0, buf.scanned_len()).unwrap(), "xazby");
}

#[test]
fn delete_spans_multiple_pieces() {
    let mut buf = Buffer::from_text("abcdefgh");
    buf.insert(4, "XY").unwrap(); // abc d XY efgh
    let deleted = buf.delete(2, 8).unwrap();
    assert_eq!(deleted, "cdXYef");
    assert_eq!(buf.slice(0, buf.scanned_len()).unwrap(), "abgh");
}

#[test]
fn out_of_range_is_error() {
    let mut buf = Buffer::from_text("abc");
    assert!(buf.insert(4, "x").is_err());
    assert!(buf.delete(0, 4).is_err());
    assert!(buf.char_at(3).is_err());
    assert!(buf.slice(0, 4).is_err());
}

#[test]
fn multibyte_chars_are_single_positions() {
    let mut buf = Buffer::from_text("a🦊b");
    assert_eq!(buf.scanned_len(), 3);
    assert_eq!(buf.char_at(1).unwrap(), '🦊');
    buf.insert(2, "中").unwrap();
    assert_eq!(buf.slice(0, buf.scanned_len()).unwrap(), "a🦊中b");
    assert_eq!(buf.delete(1, 3).unwrap(), "🦊中");
    assert_eq!(buf.slice(0, buf.scanned_len()).unwrap(), "ab");
}

#[test]
fn property_random_edits_match_reference() {
    let mut rng = Rng::new(0xC0FF_EE01);
    for trial in 0..30 {
        let initial: String = (0..rng.below(40)).map(|_| rng.pick_char()).collect();
        let mut buf = Buffer::from_text(&initial);
        let mut reference = RefText::from_str(&initial);
        for _ in 0..120 {
            if rng.chance(1, 2) || reference.len() == 0 {
                let pos = rng.below(reference.len() + 1);
                let text = rng.pick_text(6);
                buf.insert(pos, &text).unwrap();
                reference.insert(pos, &text);
            } else {
                let start = rng.below(reference.len());
                let end = rng.range(start, reference.len() + 1);
                buf.delete(start, end).unwrap();
                reference.delete(start, end);
            }
            let expected = reference.text();
            let actual = buf.slice(0, buf.scanned_len()).unwrap();
            assert_eq!(actual, expected, "trial {trial} diverged");
            assert_eq!(buf.scanned_len(), reference.len());
        }
    }
}

#[test]
fn large_file_opens_lazily() {
    let fs = Arc::new(FakeFs::new());
    let path = Path::new("/big.txt");
    // ~5 MB, about 80 chunks of 64 KiB.
    let content = big_file(&fs, path, 80_000);
    assert!(content.len() > 4 * 1024 * 1024);

    fs.clear_read_log();
    let (mut buf, detection) = Buffer::open_file(fs.clone(), path).unwrap();
    assert_eq!(detection.encoding, notepad::Encoding::Utf8);
    // Opening read only the detection head, not the whole file.
    let read_after_open = fs.bytes_read();
    assert!(
        read_after_open <= 64 * 1024,
        "open read {read_after_open} bytes, expected <= 64 KiB"
    );
    assert!(!buf.is_fully_scanned());
    assert_eq!(buf.len(), None);

    // First chunk becomes readable with one scan step.
    buf.scan_step(1).unwrap();
    let head = buf.slice(0, 100).unwrap();
    assert_eq!(head, content[..100]);
    assert!(fs.bytes_read() < content.len() as u64 / 4);

    // Full scan yields the whole document.
    let total = buf.scan_all().unwrap();
    assert_eq!(total, content.chars().count());
    assert_eq!(buf.len(), Some(total));
    assert_eq!(buf.slice(0, total).unwrap(), content);
}

#[test]
fn evicted_chunks_rebuild_identically() {
    let fs = Arc::new(FakeFs::new());
    let path = Path::new("/big2.txt");
    let content = big_file(&fs, path, 80_000);
    let (mut buf, _) = Buffer::open_file(fs.clone(), path).unwrap();
    buf.scan_all().unwrap();
    let total = buf.scanned_len();
    // The cache holds only the last CHUNK_CACHE_CAPACITY chunks; chunk 0
    // was evicted. Reading it again must rebuild it from its byte range.
    let first = buf.slice(0, 500).unwrap();
    assert_eq!(first, content[..500]);
    let middle = total / 2;
    let mid = buf.slice(middle, middle + 500).unwrap();
    let expected_mid: String = content.chars().skip(middle).take(500).collect();
    assert_eq!(mid, expected_mid);
    let last = buf.slice(total - 500, total).unwrap();
    let expected_last: String = content.chars().skip(total - 500).collect();
    assert_eq!(last, expected_last);
}

#[test]
fn lazy_tail_integrates_edits_correctly() {
    let fs = Arc::new(FakeFs::new());
    let path = Path::new("/big3.txt");
    let content = big_file(&fs, path, 80_000);
    let (mut buf, _) = Buffer::open_file(fs.clone(), path).unwrap();
    buf.scan_step(2).unwrap();
    let scanned = buf.scanned_len();
    // Type at the end of the scanned region, then scan more: the typed
    // text must stay before the newly revealed original text.
    buf.insert(scanned, "TYPED").unwrap();
    buf.scan_all().unwrap();
    let total = buf.scanned_len();
    let text = buf.slice(0, total).unwrap();
    let expected: String = format!(
        "{}TYPED{}",
        content.chars().take(scanned).collect::<String>(),
        content.chars().skip(scanned).collect::<String>()
    );
    assert_eq!(text, expected);
}

#[test]
fn lazy_delete_in_scanned_region_survives_scan() {
    let fs = Arc::new(FakeFs::new());
    let path = Path::new("/big4.txt");
    let content = big_file(&fs, path, 80_000);
    let (mut buf, _) = Buffer::open_file(fs.clone(), path).unwrap();
    buf.scan_step(2).unwrap();
    buf.delete(10, 20).unwrap();
    buf.scan_all().unwrap();
    let total = buf.scanned_len();
    let text = buf.slice(0, total).unwrap();
    let expected: String = format!(
        "{}{}",
        content.chars().take(10).collect::<String>(),
        content.chars().skip(20).collect::<String>()
    );
    assert_eq!(text, expected);
}

#[test]
fn line_index_handles_all_ending_styles() {
    // chars: a(0) \n(1) b(2) \r(3) \n(4) c(5) \r(6) d(7)
    let mut buf = Buffer::from_text("a\nb\r\nc\rd");
    assert_eq!(buf.line_count().unwrap(), 4);
    assert_eq!(buf.line_start(0).unwrap(), Some(0));
    assert_eq!(buf.line_start(1).unwrap(), Some(2));
    assert_eq!(buf.line_start(2).unwrap(), Some(5));
    assert_eq!(buf.line_start(3).unwrap(), Some(7));
    assert_eq!(buf.line_start(4).unwrap(), None);
    assert_eq!(buf.line_col(0).unwrap(), (1, 1));
    assert_eq!(buf.line_col(2).unwrap(), (2, 1));
    assert_eq!(buf.line_col(3).unwrap(), (2, 2));
    assert_eq!(buf.line_col(5).unwrap(), (3, 1));
    assert_eq!(buf.line_col(7).unwrap(), (4, 1));
}

#[test]
fn trailing_newline_creates_empty_last_line() {
    let mut buf = Buffer::from_text("a\n");
    assert_eq!(buf.line_count().unwrap(), 2);
    let mut buf = Buffer::from_text("a\r\n");
    assert_eq!(buf.line_count().unwrap(), 2);
    let mut buf = Buffer::from_text("");
    assert_eq!(buf.line_count().unwrap(), 1);
}

#[test]
fn line_index_on_large_lazy_file() {
    let fs = Arc::new(FakeFs::new());
    let path = Path::new("/big5.txt");
    let content = big_file(&fs, path, 80_000);
    let (mut buf, _) = Buffer::open_file(fs.clone(), path).unwrap();
    // Line 70_000 requires scanning deep into the file lazily.
    let start = buf.line_start(70_000).unwrap().expect("line exists");
    let expected: usize = content
        .lines()
        .take(70_000)
        .map(|l| l.chars().count() + 1)
        .sum();
    assert_eq!(start, expected);
    assert_eq!(buf.line_col(start).unwrap(), (70_001, 1));
}

#[test]
fn chunk_boundaries_preserve_multibyte_sequences() {
    // Build content whose multibyte chars straddle 64 KiB chunk boundaries.
    let fs = Arc::new(FakeFs::new());
    let path = Path::new("/utf8.txt");
    let mut content = String::new();
    while content.len() < (CHUNK_BYTES as usize) * 3 {
        content.push('é'); // 2 bytes
        content.push('中'); // 3 bytes
        content.push('🦊'); // 4 bytes
    }
    fs.put_file_direct(path, content.as_bytes());
    let (mut buf, detection) = Buffer::open_file(fs.clone(), path).unwrap();
    assert_eq!(detection.encoding, notepad::Encoding::Utf8);
    buf.scan_all().unwrap();
    let total = buf.scanned_len();
    assert_eq!(total, content.chars().count());
    assert_eq!(buf.slice(0, total).unwrap(), content);
}

#[test]
fn utf16_file_loads_lazily_and_round_trips() {
    let fs = Arc::new(FakeFs::new());
    let path = Path::new("/utf16.txt");
    let mut content = String::new();
    for i in 0..50_000 {
        content.push_str(&format!("utf16 line {i} with emoji 🦊 and accents éè\r\n"));
    }
    let bytes = notepad::encoding::encode(notepad::Encoding::Utf16Le, true, &content).unwrap();
    fs.put_file_direct(path, &bytes);
    let (mut buf, detection) = Buffer::open_file(fs.clone(), path).unwrap();
    assert_eq!(detection.encoding, notepad::Encoding::Utf16Le);
    assert!(detection.bom);
    buf.scan_all().unwrap();
    let total = buf.scanned_len();
    assert_eq!(buf.slice(0, total).unwrap(), content);
}
