use daily_core::programmer::{evaluate, evaluate_text, format, parse_value, Base};

#[test]
fn literals_and_bitwise_precedence_are_consistent() {
    assert_eq!(evaluate("0xF0 & 0b10110000").unwrap(), 0xB0);
    assert_eq!(evaluate("0o17 | 0x10").unwrap(), 0x1F);
    assert_eq!(evaluate("0xFF ^ 0x0F").unwrap(), 0xF0);
    assert_eq!(evaluate("~0x0").unwrap(), u64::MAX);
    assert_eq!(evaluate("1 | 2 & 4").unwrap(), 1);
    assert_eq!(evaluate("(1 | 2) & 3").unwrap(), 3);
    assert_eq!(evaluate("1 << 4 + 1").unwrap(), 32);
    assert_eq!(evaluate("0x80 >> 3").unwrap(), 16);
}

#[test]
fn arithmetic_is_checked_and_unsigned() {
    assert_eq!(evaluate("7 * 6 + 4 / 2").unwrap(), 44);
    assert_eq!(evaluate("7 % 4").unwrap(), 3);
    assert!(evaluate("0 - 1").is_err());
    assert!(evaluate("-1").is_err());
    assert!(evaluate("1 / 0").is_err());
    assert!(evaluate("1 << 64").is_err());
    assert!(evaluate("0xFFFFFFFFFFFFFFFF + 1").is_err());
}

#[test]
fn every_display_base_round_trips() {
    for (base, expected) in [
        (Base::Hex, "0xB0"),
        (Base::Decimal, "176"),
        (Base::Octal, "0o260"),
        (Base::Binary, "0b10110000"),
    ] {
        let text = format(0xB0, base);
        assert_eq!(text, expected);
        assert_eq!(parse_value(&text).unwrap(), 0xB0);
        assert_eq!(evaluate_text("0xB0", base).unwrap(), expected);
    }
    assert_eq!(Base::Hex.next(), Base::Decimal);
    assert_eq!(Base::Binary.next(), Base::Hex);
    assert_eq!(Base::parse("bin"), Some(Base::Binary));
    assert_eq!(Base::parse("currency"), None);
}

#[test]
fn malformed_and_bounded_input_never_panics() {
    for expression in ["", "0x", "1 +", "(1", "1 2", "0b102", "1 || 2"] {
        assert!(evaluate(expression).is_err(), "accepted {expression}");
    }
    assert!(evaluate(&"1".repeat(257)).is_err());
    let deep = "(~".repeat(70) + "1";
    assert!(evaluate(&deep).is_err());
}
