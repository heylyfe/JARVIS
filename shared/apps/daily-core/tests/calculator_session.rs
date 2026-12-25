use daily_core::calculator_session::{CalculatorSession, SessionMode};
use daily_core::programmer::Base;
use rust_decimal::Decimal;

#[test]
fn keypad_memory_history_and_sign_are_headless() {
    let mut session = CalculatorSession::default();
    for key in ["1", "+", "2", "*", "3"] {
        session.push(key).unwrap();
    }
    assert_eq!(session.evaluate().unwrap(), "7");
    assert_eq!(session.history()[0].expression, "1+2*3");

    session.memory_add(false).unwrap();
    session.clear();
    session.push("2").unwrap();
    session.memory_add(true).unwrap();
    assert_eq!(session.memory(), Decimal::from(5));
    session.memory_recall().unwrap();
    assert_eq!(session.expression(), "5");

    session.toggle_sign();
    assert_eq!(session.expression(), "-(5)");
    session.toggle_sign();
    assert_eq!(session.expression(), "5");
    session.backspace();
    assert_eq!(session.expression(), "");

    session.recall(0).unwrap();
    assert_eq!(session.expression(), "1+2*3");
    session.set_mode(SessionMode::Scientific);
    session.clear();
    session.push("sqrt(9)").unwrap();
    assert_eq!(session.evaluate().unwrap(), "3");
}

#[test]
fn typed_unit_conversions_use_the_same_history() {
    let mut session = CalculatorSession::default();
    session.push("convert length 10 km mi").unwrap();
    assert_eq!(
        session.evaluate().unwrap(),
        "6.2137119223733396961743418436"
    );
    assert_eq!(session.history()[0].expression, "convert length 10 km mi");
    session.recall(0).unwrap();
    assert_eq!(session.expression(), "convert length 10 km mi");
    session.clear();
    session.push("convert currency 1 USD EUR").unwrap();
    assert!(session.evaluate().is_err());
}

#[test]
fn programmer_mode_preserves_history_and_formats_results() {
    let mut session = CalculatorSession::default();
    session.set_mode(SessionMode::Programmer);
    session.push("0xF0 & 0b10110000").unwrap();
    assert_eq!(session.evaluate().unwrap(), "0xB0");
    assert_eq!(session.last_result(), Some("0xB0"));
    session.cycle_base();
    assert_eq!(session.base(), Base::Decimal);
    assert_eq!(session.expression(), "176");
    assert_eq!(session.last_result(), Some("176"));
    assert_eq!(session.history()[0].result, "0xB0");
    session.memory_add(false).unwrap();
    session.clear();
    session.memory_recall().unwrap();
    assert_eq!(session.expression(), "176");
}

#[test]
fn input_and_history_are_bounded() {
    let mut session = CalculatorSession::default();
    assert!(session.push("1".repeat(257).as_str()).is_err());
    assert!(session.push("not ascii: 日本").is_err());
    for index in 0..40 {
        session.clear();
        session.push(&index.to_string()).unwrap();
        session.evaluate().unwrap();
    }
    assert_eq!(session.history().len(), 32);
    assert_eq!(session.history()[0].expression, "8");
    assert!(session.recall(32).is_err());
}

#[test]
fn scientific_uses_degrees_until_told_otherwise() {
    let mut session = CalculatorSession::default();
    session.set_mode(SessionMode::Scientific);
    session.push("sin(90)").unwrap();
    assert_eq!(session.evaluate().unwrap(), "1");
    session.set_degrees(false);
    session.clear();
    session.push("cos(pi)").unwrap();
    assert_eq!(session.evaluate().unwrap(), "-1");
}

#[test]
fn a_number_after_an_answer_starts_over_and_a_sign_goes_on() {
    let mut session = CalculatorSession::default();
    session.push("2+3").unwrap();
    assert_eq!(session.preview().as_deref(), Some("5"));
    assert_eq!(session.expression(), "2+3");
    session.evaluate().unwrap();
    session.push("*").unwrap();
    session.push("4").unwrap();
    assert_eq!(session.expression(), "5*4");
    assert_eq!(session.evaluate().unwrap(), "20");
    session.push("7").unwrap();
    assert_eq!(session.expression(), "7");
    session.push("+").unwrap();
    assert_eq!(session.preview(), None);
}

#[test]
fn long_answers_are_shown_short() {
    use daily_core::calculator::short_answer;
    assert_eq!(
        short_answer("171.42857142857142857142857143"),
        "171.4285714286"
    );
    assert_eq!(short_answer("1.0000000000000034665178958722"), "1");
    assert_eq!(short_answer("0.0000000000001"), "0.0000000000001");
    assert_eq!(short_answer("15330"), "15330");
    assert_eq!(short_answer("0xFF0"), "0xFF0");
}

#[test]
fn the_sign_key_negates_the_whole_expression() {
    let value = |start: &str| {
        let mut session = CalculatorSession::default();
        session.push(start).unwrap();
        session.toggle_sign();
        session.evaluate().unwrap()
    };
    assert_eq!(value("-5"), "5");
    assert_eq!(value("-5+3"), "2");
    assert_eq!(value("-(1)+(2)"), "-1");
    assert_eq!(value("-(1+2)"), "3");
}

#[test]
fn memory_recall_goes_on_from_an_unfinished_sum() {
    let mut session = CalculatorSession::default();
    session.push("7").unwrap();
    session.memory_add(false).unwrap();
    session.push("+").unwrap();
    session.memory_recall().unwrap();
    assert_eq!(session.expression(), "7+7");
    assert_eq!(session.evaluate().unwrap(), "14");
    session.memory_recall().unwrap();
    assert_eq!(session.expression(), "7");
}

#[test]
fn changing_base_or_mode_keeps_what_is_being_typed() {
    let mut session = CalculatorSession::default();
    session.set_mode(SessionMode::Programmer);
    session.push("255").unwrap();
    assert_eq!(session.evaluate().unwrap(), "0xFF");
    session.set_mode(SessionMode::Standard);
    assert_eq!(session.expression(), "255");
    session.set_mode(SessionMode::Programmer);
    session.push("12").unwrap();
    session.cycle_base();
    assert_eq!(session.expression(), "12");
}

#[test]
fn a_huge_temperature_is_an_error() {
    let mut session = CalculatorSession::default();
    session
        .push("convert temperature -79228162514264337593543950335 F C")
        .unwrap();
    assert!(session.evaluate().is_err());
}

#[test]
fn written_numbers_are_understood_as_typed_and_as_pasted() {
    let read = |parts: &[&str], comma: bool| {
        let mut session = CalculatorSession::default();
        for part in parts {
            session.push_written(part, comma).unwrap();
        }
        session.expression().to_owned()
    };
    assert_eq!(read(&["3", ",", "5"], true), "3.5");
    assert_eq!(read(&["3", ",", "5"], false), "3,5");
    assert_eq!(read(&[" 1.234,50\r\n"], true), "1234.50");
    assert_eq!(read(&["1,234.50"], false), "1234.50");
    assert_eq!(read(&["12\u{a0}000 \u{d7} 2"], true), "12000 * 2");
    assert_eq!(read(&["min(", "1", ",", "2"], true), "min(1,2");
}
