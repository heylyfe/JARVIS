use daily_core::calculator::{convert_text, evaluate, evaluate_text, Category, Mode};
use rust_decimal::Decimal;
use std::str::FromStr;

fn dec(value: &str) -> Decimal {
    Decimal::from_str(value).unwrap()
}

#[test]
fn standard_arithmetic_is_decimal_exact() {
    assert_eq!(evaluate_text("0.1 + 0.2", Mode::Standard).unwrap(), "0.3");
    assert_eq!(
        evaluate_text(
            "0.1234567890123456789012345678 + 0.0000000000000000000000000001",
            Mode::Standard
        )
        .unwrap(),
        "0.1234567890123456789012345679"
    );
    assert_eq!(evaluate_text("1.005 * 2", Mode::Standard).unwrap(), "2.01");
    assert_eq!(
        evaluate_text("1 / 3", Mode::Standard).unwrap(),
        "0.3333333333333333333333333333"
    );
}

#[test]
fn precedence_parentheses_and_unary_minus_are_consistent() {
    assert_eq!(evaluate_text("50%", Mode::Standard).unwrap(), "0.5");
    for (expression, answer) in [
        ("200 + 10%", "220"),
        ("200 - 10%", "180"),
        ("200 + -10%", "180"),
        ("100 + 10% + 10%", "121"),
        ("200 * 10%", "20"),
        ("200 + 50 * 10%", "205"),
        ("200 + 10% * 2", "200.2"),
        ("200 + (10%)", "200.1"),
        ("(100 + 100) + (5 + 5)%", "220"),
        ("10% + 200", "200.1"),
    ] {
        assert_eq!(
            evaluate_text(expression, Mode::Standard).unwrap(),
            answer,
            "{expression}"
        );
    }
    assert_eq!(evaluate_text("2 + 3 * 4", Mode::Standard).unwrap(), "14");
    assert_eq!(evaluate_text("(2 + 3) * 4", Mode::Standard).unwrap(), "20");
    assert_eq!(evaluate_text("-2^2", Mode::Scientific).unwrap(), "-4");
    assert_eq!(evaluate_text("2^-2", Mode::Scientific).unwrap(), "0.25");
    assert_eq!(evaluate_text("2^2.0", Mode::Scientific).unwrap(), "4");
    assert_eq!(evaluate_text("2^3^2", Mode::Scientific).unwrap(), "512");
}

#[test]
fn scientific_functions_and_constants_work() {
    assert_eq!(evaluate_text("sqrt(9)", Mode::Scientific).unwrap(), "3");
    assert_eq!(
        evaluate_text("max(2, 7) + min(3, 4)", Mode::Scientific).unwrap(),
        "10"
    );
    assert_eq!(
        evaluate_text("floor(2.9) + ceil(2.1)", Mode::Scientific).unwrap(),
        "5"
    );
    assert_eq!(evaluate_text("abs(-3)", Mode::Scientific).unwrap(), "3");
    let pi = evaluate("pi", Mode::Scientific).unwrap();
    assert_eq!(pi, dec("3.1415926535897932384626433832"));
    let root_two = evaluate("2^0.5", Mode::Scientific).unwrap();
    assert!((root_two - dec("1.414213562373095")).abs() < dec("0.000000000000001"));
}

#[test]
fn scientific_domains_and_errors_are_explicit() {
    assert!(evaluate("sqrt(-1)", Mode::Scientific).is_err());
    assert!(evaluate("ln(0)", Mode::Scientific).is_err());
    assert!(evaluate("(-2)^0.5", Mode::Scientific).is_err());
    assert!(evaluate("1 / 0", Mode::Standard).is_err());
    assert!(evaluate("2^1001", Mode::Scientific).is_err());
    assert!(evaluate("unknown(2)", Mode::Scientific).is_err());
}

#[test]
fn standard_mode_rejects_scientific_only_syntax() {
    assert!(evaluate("sqrt(4)", Mode::Standard).is_err());
    assert!(evaluate("pi", Mode::Standard).is_err());
    assert!(evaluate("2^3", Mode::Standard).is_err());
}

#[test]
fn malformed_and_bounded_input_never_panics() {
    for expression in ["", "1 +", "(1 + 2", "1..2", "2(3)", "1 @ 2", "."] {
        assert!(
            evaluate(expression, Mode::Scientific).is_err(),
            "{expression}"
        );
    }
    let deep = format!("{}1{}", "(".repeat(65), ")".repeat(65));
    assert!(evaluate(&deep, Mode::Standard).is_err());
    assert!(evaluate(&"1".repeat(257), Mode::Standard).is_err());
}

#[test]
fn length_mass_and_volume_conversions_are_exact() {
    assert_eq!(
        convert_text(Category::Length, "10", "km", "mi").unwrap(),
        "6.2137119223733396961743418436"
    );
    assert_eq!(
        convert_text(Category::Length, "12", "in", "ft").unwrap(),
        "1"
    );
    assert_eq!(convert_text(Category::Mass, "1", "lb", "oz").unwrap(), "16");
    assert_eq!(
        convert_text(Category::Volume, "1", "us-gallon", "l").unwrap(),
        "3.785411784"
    );
    assert_eq!(
        convert_text(Category::Volume, "1", "tbsp", "tsp").unwrap(),
        "3"
    );
}

#[test]
fn time_data_and_speed_conversions_cover_decimal_and_binary_units() {
    assert_eq!(
        convert_text(Category::Time, "1.5", "h", "min").unwrap(),
        "90"
    );
    assert_eq!(
        convert_text(Category::Data, "1", "KiB", "B").unwrap(),
        "1024"
    );
    assert_eq!(
        convert_text(Category::Data, "1", "KB", "B").unwrap(),
        "1000"
    );
    assert_eq!(
        convert_text(Category::Speed, "36", "km/h", "m/s").unwrap(),
        "10"
    );
    assert_eq!(
        convert_text(Category::Speed, "1", "mph", "m/s").unwrap(),
        "0.44704"
    );
}

#[test]
fn temperature_conversion_checks_absolute_zero() {
    assert_eq!(
        convert_text(Category::Temperature, "0", "C", "F").unwrap(),
        "32"
    );
    assert_eq!(
        convert_text(Category::Temperature, "32", "F", "C").unwrap(),
        "0"
    );
    assert_eq!(
        convert_text(Category::Temperature, "0", "C", "K").unwrap(),
        "273.15"
    );
    assert!(convert_text(Category::Temperature, "-300", "C", "K").is_err());
    assert!(convert_text(Category::Temperature, "1", "C", "currency").is_err());
}

#[test]
fn unknown_units_and_currency_are_rejected() {
    assert!(Category::parse("currency").is_none());
    assert!(convert_text(Category::Length, "1", "m", "USD").is_err());
    assert!(convert_text(Category::Data, "not-a-number", "KB", "MB").is_err());
}

#[test]
fn degrees_are_exact_where_the_answer_is() {
    for (expression, answer) in [
        ("sin(30)", "0.5"),
        ("sin(180)", "0"),
        ("cos(60)", "0.5"),
        ("cos(-420)", "0.5"),
        ("tan(45)", "1"),
        ("asin(0.5)", "30"),
        ("acos(0)", "90"),
        ("atan(1)", "45"),
        ("sinh(0)", "0"),
    ] {
        assert_eq!(
            evaluate_text(expression, Mode::ScientificDegrees).unwrap(),
            answer,
            "{expression}"
        );
    }
    assert!(evaluate("tan(270)", Mode::ScientificDegrees).is_err());
    assert_eq!(evaluate_text("sin(0)", Mode::Scientific).unwrap(), "0");
    let small = evaluate_text("sin(0.0000001)", Mode::ScientificDegrees).unwrap();
    assert!(small.starts_with("0.0000000017453"), "{small}");
}
