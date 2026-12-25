mod common;

use common::Rng;
use notepad::encoding::{
    decode, detect, encode, Encoding, LineEnding, LineEndingCounts, StreamDecoder,
};

#[test]
fn detects_utf8_bom() {
    let d = detect(&[0xEF, 0xBB, 0xBF, b'h', b'i']);
    assert_eq!(d.encoding, Encoding::Utf8);
    assert!(d.bom);
    assert_eq!(d.indicator(), "UTF-8 (BOM)");
}

#[test]
fn detects_utf16_boms() {
    let le = detect(&[0xFF, 0xFE, b'h', 0]);
    assert_eq!(le.encoding, Encoding::Utf16Le);
    assert!(le.bom);
    let be = detect(&[0xFE, 0xFF, 0, b'h']);
    assert_eq!(be.encoding, Encoding::Utf16Be);
    assert!(be.bom);
}

#[test]
fn detects_bomless_utf16_heuristically() {
    let text = "hello world this is ascii text encoded as utf16 without a bom";
    let mut le_bytes = Vec::new();
    for u in text.encode_utf16() {
        le_bytes.extend_from_slice(&u.to_le_bytes());
    }
    let d = detect(&le_bytes);
    assert_eq!(d.encoding, Encoding::Utf16Le);
    assert!(!d.bom);

    let mut be_bytes = Vec::new();
    for u in text.encode_utf16() {
        be_bytes.extend_from_slice(&u.to_be_bytes());
    }
    let d = detect(&be_bytes);
    assert_eq!(d.encoding, Encoding::Utf16Be);
}

#[test]
fn plain_ascii_is_utf8() {
    let d = detect(b"plain ascii text\nwith lines\n");
    assert_eq!(d.encoding, Encoding::Utf8);
    assert!(!d.bom);
}

#[test]
fn invalid_utf8_falls_back_to_windows_1252() {
    // 0xE9 alone is invalid UTF-8 but valid Windows-1252 (é).
    let d = detect(&[b'c', b'a', b'f', 0xE9]);
    assert_eq!(d.encoding, Encoding::Windows1252);
    let text = decode(d, &[b'c', b'a', b'f', 0xE9]).unwrap();
    assert_eq!(text, "café");
}

#[test]
fn short_sample_does_not_trigger_utf16_heuristic() {
    let d = detect(&[0, b'a', 0, b'b']);
    assert_eq!(d.encoding, Encoding::Utf8); // too short for the heuristic; NULs are valid UTF-8
}

#[test]
fn decode_strips_bom() {
    let bytes = [0xEF, 0xBB, 0xBF, b'h', b'i'];
    let text = decode(detect(&bytes), &bytes).unwrap();
    assert_eq!(text, "hi");
}

#[test]
fn utf16_surrogate_pairs_round_trip() {
    let text = "emoji 🦊🎉 and BMP é中";
    for encoding in [Encoding::Utf16Le, Encoding::Utf16Be] {
        for bom in [false, true] {
            let bytes = encode(encoding, bom, text).unwrap();
            let d = detect(&bytes);
            // BOM-less UTF-16 with mostly non-ASCII may not trigger the
            // heuristic; decode with the known encoding instead.
            let decoded = decode(notepad::encoding::Detection { encoding, bom }, &bytes).unwrap();
            assert_eq!(decoded, text);
            let _ = d;
        }
    }
}

#[test]
fn all_256_windows_1252_bytes_round_trip() {
    let bytes: Vec<u8> = (0..=255).collect();
    let d = notepad::encoding::Detection {
        encoding: Encoding::Windows1252,
        bom: false,
    };
    let text = decode(d, &bytes).unwrap();
    let encoded = encode(Encoding::Windows1252, false, &text).unwrap();
    assert_eq!(encoded, bytes);
}

#[test]
fn windows_1252_special_characters() {
    let d = notepad::encoding::Detection {
        encoding: Encoding::Windows1252,
        bom: false,
    };
    // 0x80 = €, 0x93/0x94 = curly quotes, 0x96 = en dash.
    let text = decode(d, &[0x80, 0x93, 0x94, 0x96]).unwrap();
    assert_eq!(text, "€“”–");
    let encoded = encode(Encoding::Windows1252, false, &text).unwrap();
    assert_eq!(encoded, vec![0x80, 0x93, 0x94, 0x96]);
}

#[test]
fn unmappable_characters_fail_explicitly() {
    let err = encode(Encoding::Windows1252, false, "price → 100").unwrap_err();
    assert_eq!(err.unmappable.len(), 1);
    assert_eq!(err.unmappable[0].ch, '→');
    assert_eq!(err.unmappable[0].char_index, 6);
    // The euro sign IS mappable.
    assert!(encode(Encoding::Windows1252, false, "100 €").is_ok());
}

#[test]
fn property_utf8_round_trip_random_text() {
    let mut rng = Rng::new(0x7F8);
    for _ in 0..50 {
        let text = rng.pick_text(200);
        let bytes = encode(Encoding::Utf8, false, &text).unwrap();
        let decoded = decode(
            notepad::encoding::Detection {
                encoding: Encoding::Utf8,
                bom: false,
            },
            &bytes,
        )
        .unwrap();
        assert_eq!(decoded, text);
    }
}

#[test]
fn property_windows_1252_round_trip_random_bytes() {
    let mut rng = Rng::new(0x1252);
    for _ in 0..50 {
        let bytes: Vec<u8> = (0..rng.below(300)).map(|_| rng.next() as u8).collect();
        let d = notepad::encoding::Detection {
            encoding: Encoding::Windows1252,
            bom: false,
        };
        let text = decode(d, &bytes).unwrap();
        let encoded = encode(Encoding::Windows1252, false, &text).unwrap();
        assert_eq!(encoded, bytes);
    }
}

#[test]
fn streaming_decoder_matches_one_shot_at_any_split() {
    let text = "aé中🦊b\r\nç€d";
    let bytes = encode(Encoding::Utf8, false, text).unwrap();
    for split in 0..=bytes.len() {
        let mut decoder = StreamDecoder::new(Encoding::Utf8);
        let mut out = String::new();
        decoder.feed(&bytes[..split], &mut out).unwrap();
        decoder.feed(&bytes[split..], &mut out).unwrap();
        decoder.finish(&mut out).unwrap();
        assert_eq!(out, text, "split at {split}");
    }
}

#[test]
fn streaming_utf16_handles_split_surrogates() {
    let text = "x🦊y";
    let bytes = encode(Encoding::Utf16Le, false, text).unwrap();
    for split in 0..=bytes.len() {
        let mut decoder = StreamDecoder::new(Encoding::Utf16Le);
        let mut out = String::new();
        decoder.feed(&bytes[..split], &mut out).unwrap();
        decoder.feed(&bytes[split..], &mut out).unwrap();
        decoder.finish(&mut out).unwrap();
        assert_eq!(out, text, "split at {split}");
    }
}

#[test]
fn truncated_sequence_at_eof_is_error() {
    let bytes = [b'a', 0xC3]; // 0xC3 starts a 2-byte sequence
    let mut decoder = StreamDecoder::new(Encoding::Utf8);
    let mut out = String::new();
    decoder.feed(&bytes, &mut out).unwrap();
    assert!(decoder.finish(&mut out).is_err());
}

#[test]
fn invalid_utf8_is_error_not_replacement() {
    let bytes = [0xFF, 0xFE, 0x41]; // invalid UTF-8 start bytes
    let mut decoder = StreamDecoder::new(Encoding::Utf8);
    let mut out = String::new();
    assert!(decoder.feed(&bytes, &mut out).is_err());
}

#[test]
fn line_ending_detection() {
    assert_eq!(LineEnding::detect("a\r\nb\r\n"), LineEnding::Crlf);
    assert_eq!(LineEnding::detect("a\nb\n"), LineEnding::Lf);
    assert_eq!(LineEnding::detect("a\rb\r"), LineEnding::Cr);
    assert_eq!(LineEnding::detect("a\r\nb\n"), LineEnding::Mixed);
    assert_eq!(LineEnding::detect(""), LineEnding::Lf);
}

#[test]
fn line_ending_counts_and_dominant() {
    let counts = LineEndingCounts::count("a\r\nb\r\nc\nd");
    assert_eq!(counts.crlf, 2);
    assert_eq!(counts.lf, 1);
    assert_eq!(counts.cr, 0);
    assert_eq!(counts.style(), LineEnding::Mixed);
    assert_eq!(counts.dominant(), LineEnding::Crlf);
    assert_eq!(LineEnding::Crlf.as_str(), "\r\n");
    assert_eq!(LineEnding::Lf.as_str(), "\n");
}

#[test]
fn encode_adds_bom_when_present() {
    let bytes = encode(Encoding::Utf8, true, "hi").unwrap();
    assert_eq!(&bytes[..3], &[0xEF, 0xBB, 0xBF]);
    let bytes = encode(Encoding::Utf16Le, true, "hi").unwrap();
    assert_eq!(&bytes[..2], &[0xFF, 0xFE]);
    let bytes = encode(Encoding::Utf16Be, true, "hi").unwrap();
    assert_eq!(&bytes[..2], &[0xFE, 0xFF]);
}
