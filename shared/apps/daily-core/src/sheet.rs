//! A page of notes that does its own sums: one answer per line.
//!
//! `rent = 850` names a value, `Food: 320 + 45` ignores the words before the
//! colon, `total` and `average` cover the answers above it up to an empty line
//! or a heading, and `5 km in mi` converts. A line that is not a sum is a note.

use crate::calculator::{convert, evaluate, format_decimal, Category, Mode};
use rust_decimal::Decimal;
use std::collections::HashMap;
use std::io;
use std::path::Path;

pub const MAX_SHEET_LINES: usize = 2_000;
pub const MAX_SHEET_BYTES: usize = 256 * 1024;

const RESERVED: [&str; 10] = [
    "sqrt", "sin", "cos", "tan", "ln", "exp", "abs", "pi", "e", "ans",
];

/// The saved page, or `None` when there is none yet.
pub fn load(path: &Path) -> io::Result<Option<String>> {
    match std::fs::metadata(path) {
        Ok(file) if file.len() > MAX_SHEET_BYTES as u64 => {
            Err(io::Error::other("the saved page is too large"))
        }
        Ok(_) => std::fs::read_to_string(path).map(Some),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

pub fn save(path: &Path, text: &str) -> io::Result<()> {
    if text.len() > MAX_SHEET_BYTES {
        return Err(io::Error::other("the page is too long"));
    }
    crate::storage::atomic_write(path, text.as_bytes())
}

/// The answer beside each line, or `None` for a note or an empty line.
pub fn answers(text: &str) -> Vec<Option<String>> {
    let mut names = HashMap::new();
    let mut block: Vec<Decimal> = Vec::new();
    let mut last = None;
    text.lines()
        .take(MAX_SHEET_LINES)
        .map(|line| {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                block.clear();
                return None;
            }
            if line.starts_with("//") {
                return None;
            }
            let sums = match line.to_lowercase().as_str() {
                "total" | "sum" | "somme" => Some(sum(&block)),
                "average" | "moyenne" => Some(average(&block)),
                _ => None,
            };
            if let Some(value) = sums {
                last = value;
                return value.map(show);
            }
            if let Some((answer, unit)) = conversion(line, &names, last) {
                last = Some(answer);
                return Some(format!("{} {unit}", show(answer)));
            }
            let (name, expression) = split_name(line);
            let value = work_out(expression, &names, last)?;
            if let Some(name) = name {
                names.insert(name, value);
            }
            block.push(value);
            last = Some(value);
            Some(show(value))
        })
        .collect()
}

/// The answer to one line such as `5 km in mi`, and nothing else.
pub fn convert_line(line: &str) -> Option<String> {
    let (answer, unit) = conversion(line.trim(), &HashMap::new(), None)?;
    Some(format!("{} {unit}", show(answer)))
}

fn show(value: Decimal) -> String {
    format_decimal(value.round_dp(6))
}

fn sum(values: &[Decimal]) -> Option<Decimal> {
    values
        .iter()
        .try_fold(Decimal::ZERO, |sum, value| sum.checked_add(*value))
        .filter(|_| !values.is_empty())
}

fn average(values: &[Decimal]) -> Option<Decimal> {
    sum(values)?.checked_div(Decimal::from(values.len()))
}

/// `name = sum` or `Words: sum`. Only the first keeps the name for later lines.
fn split_name(line: &str) -> (Option<String>, &str) {
    if let Some((name, rest)) = line.split_once('=') {
        let name = name.trim().to_lowercase();
        let good = name.chars().next().is_some_and(char::is_alphabetic)
            && name.chars().all(|c| c.is_alphanumeric() || c == '_')
            && !RESERVED.contains(&name.as_str());
        // `2 + 2 =` is how many people type a sum.
        return if good {
            (Some(name), rest)
        } else if rest.trim().is_empty() {
            (None, line.trim_end().trim_end_matches('='))
        } else {
            (None, "")
        };
    }
    match line.rsplit_once(':') {
        Some((_, rest)) => (None, rest),
        None => (None, line),
    }
}

fn work_out(
    expression: &str,
    names: &HashMap<String, Decimal>,
    last: Option<Decimal>,
) -> Option<Decimal> {
    let mut ready = String::new();
    let mut rest = expression.trim();
    while let Some(first) = rest.chars().next() {
        let mut grouped = false;
        let length = if first.is_alphabetic() {
            let end = |c: char| !(c.is_alphanumeric() || c == '_');
            let word = &rest[..rest.find(end).unwrap_or(rest.len())];
            let lower = word.to_lowercase();
            let value = names
                .get(&lower)
                .copied()
                .or(if lower == "ans" { last } else { None });
            match value {
                Some(value) => ready.push_str(&format!("({value})")),
                None if RESERVED.contains(&lower.as_str()) => ready.push_str(&lower),
                None => return None,
            }
            word.len()
        } else if first.is_ascii_digit() || first == '.' || first == ',' {
            let end = |c: char| !(c.is_ascii_digit() || c == '.' || c == ',');
            let mut length = rest.find(end).unwrap_or(rest.len());
            // `1 250,50`: groups of three after a space are one number.
            while let Some(more) = group(&rest[length..]).filter(|_| length <= 3 || grouped) {
                grouped = true;
                length += more;
            }
            let number: String = rest[..length].split(char::is_whitespace).collect();
            ready.push_str(&plain_number(&number)?);
            length
        } else {
            match first {
                '€' | '$' | '£' => {}
                '×' => ready.push('*'),
                '÷' => ready.push('/'),
                '−' => ready.push('-'),
                c if c.is_whitespace() => ready.push(' '),
                c => ready.push(c),
            }
            first.len_utf8()
        };
        rest = &rest[length..];
    }
    evaluate(ready.trim(), Mode::ScientificDegrees).ok()
}

/// The length of ` 250` or ` 250,50` when that is what comes next.
fn group(rest: &str) -> Option<usize> {
    let space = rest
        .chars()
        .next()
        .filter(|c| c.is_whitespace())?
        .len_utf8();
    let digits = &rest[space..];
    let whole = digits.bytes().take_while(u8::is_ascii_digit).count();
    let decimals = digits[whole..]
        .bytes()
        .take_while(|b| b.is_ascii_digit() || *b == b',' || *b == b'.');
    (whole == 3).then(|| space + whole + decimals.count())
}

/// `1,250.50` and `1.250,50` are both 1250.50. A single comma is a decimal
/// comma unless exactly three digits follow it.
fn plain_number(number: &str) -> Option<String> {
    let commas = number.matches(',').count();
    let points = number.matches('.').count();
    let decimal = match (number.rfind(','), number.rfind('.')) {
        (Some(comma), Some(point)) => Some(comma.max(point)),
        (Some(comma), None) if commas == 1 && number.len() - comma != 4 => Some(comma),
        (None, Some(point)) if points == 1 => Some(point),
        (None, None) | (Some(_), None) => None,
        (None, Some(_)) => return None,
    };
    // `1,2,3.4.5` is not a number anyone means.
    if commas > 1 && points > 1 {
        return None;
    }
    let digits = |text: &str| text.replace([',', '.'], "");
    let number = match decimal {
        Some(at) => format!("{}.{}", digits(&number[..at]), &number[at + 1..]),
        None => digits(number),
    };
    Some(match number.strip_prefix('.') {
        Some(rest) => format!("0.{rest}"),
        None => number,
    })
}

/// `5 km in mi`, `rent kg to lb`, `3 h en min`.
fn conversion<'a>(
    line: &'a str,
    names: &HashMap<String, Decimal>,
    last: Option<Decimal>,
) -> Option<(Decimal, &'a str)> {
    let words: Vec<&str> = line.split_whitespace().collect();
    let [value @ .., from, link, to] = words.as_slice() else {
        return None;
    };
    if value.is_empty() || !["in", "to", "en"].contains(&link.to_lowercase().as_str()) {
        return None;
    }
    let value = work_out(&value.join(" "), names, last)?;
    use Category::*;
    [Length, Mass, Temperature, Time, Data, Speed, Volume]
        .into_iter()
        .find_map(|category| convert(category, value, from, to).ok())
        .map(|answer| (answer, *to))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(text: &str) -> Vec<String> {
        answers(text)
            .into_iter()
            .map(Option::unwrap_or_default)
            .collect()
    }

    #[test]
    fn names_labels_and_totals_work_down_the_page() {
        let text = "# January\nrent = 850\nFood: 320 + 45\npower = 60.50\ntotal\n\nrent / 2\ntotal";
        assert_eq!(
            page(text),
            ["", "850", "365", "60.5", "1275.5", "", "425", "425"]
        );
    }

    #[test]
    fn a_total_or_a_note_is_not_counted_again() {
        assert_eq!(
            page("10\n20\ntotal\nsum\nbuy milk\naverage"),
            ["10", "20", "30", "30", "", "15"]
        );
        assert_eq!(page("total\naverage"), ["", ""]);
    }

    #[test]
    fn both_ways_of_writing_numbers_are_read() {
        assert_eq!(
            page("1,250.50 €\n1.250,50 €\n12,5\n1,250\n$3 × 2\n.5 + 1"),
            ["1250.5", "1250.5", "12.5", "1250", "6", "1.5"]
        );
        assert_eq!(page("1.2.3\n1,2,3.4.5"), ["", ""]);
        assert_eq!(
            page("1 250,50 €\n12 345\u{a0}678 + 1\n1234 567\n5 10"),
            ["1250.5", "12345679", "", ""]
        );
    }

    #[test]
    fn percent_functions_and_the_last_answer() {
        assert_eq!(
            page("price = 200\nprice + 10%\nans * 2\nsqrt(16)\nsin(30)"),
            ["200", "220", "440", "4", "0.5"]
        );
        assert_eq!(page("2 + 2 =\nd = -3\nd ^ 2"), ["4", "-3", "9"]);
    }

    #[test]
    fn units_convert_and_stay_out_of_the_total() {
        assert_eq!(convert_line(" 5 km in m ").as_deref(), Some("5000 m"));
        assert_eq!(convert_line("meet in 5"), None);
        assert_eq!(
            page("7\n5 km in m\n0 C to F\n2 h en min\ntotal"),
            ["7", "5000 m", "32 F", "120 min", "7"]
        );
        assert_eq!(page("5 km in kg"), [""]);
    }

    #[test]
    fn the_page_is_saved_and_an_unreadable_one_is_reported() {
        let folder = std::env::temp_dir().join(format!("lyfeos-sheet-{}", std::process::id()));
        let path = folder.join("sums.txt");
        assert_eq!(load(&path).unwrap(), None);
        save(&path, "été = 2\r\n").unwrap();
        assert_eq!(load(&path).unwrap().as_deref(), Some("été = 2\r\n"));
        std::fs::write(&path, [0xff, 0xfe]).unwrap();
        assert!(load(&path).is_err());
        assert!(save(&path, &"1".repeat(MAX_SHEET_BYTES + 1)).is_err());
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn words_errors_and_reserved_names_give_no_answer() {
        assert_eq!(
            page("call mum at 5\n1 / 0\npi = 3\n3 = 3\nsay: hello\n// 1 + 1"),
            ["", "", "", "", "", ""]
        );
        assert!(answers(&"1\n".repeat(MAX_SHEET_LINES + 5)).len() == MAX_SHEET_LINES);
    }
}
