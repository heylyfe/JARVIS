use crate::calculator::{
    convert_text, evaluate, evaluate_text, format_decimal, CalculatorError, Category, Mode,
};
use crate::programmer::{self, Base};
use rust_decimal::prelude::ToPrimitive;
use rust_decimal::Decimal;

const MAX_EXPRESSION_CHARS: usize = 256;
const MAX_HISTORY: usize = 32;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SessionMode {
    #[default]
    Standard,
    Scientific,
    Programmer,
}

impl SessionMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Standard => "Standard",
            Self::Scientific => "Scientific",
            Self::Programmer => "Programmer",
        }
    }

    fn next(self) -> Self {
        match self {
            Self::Standard => Self::Scientific,
            Self::Scientific => Self::Programmer,
            Self::Programmer => Self::Standard,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryEntry {
    pub expression: String,
    pub result: String,
}

#[derive(Clone, Debug)]
pub struct CalculatorSession {
    expression: String,
    mode: SessionMode,
    base: Base,
    degrees: bool,
    memory: Decimal,
    history: Vec<HistoryEntry>,
    last_result: Option<String>,
    /// The expression is an answer: a new number replaces it, a sign goes on from it.
    answered: bool,
}

impl Default for CalculatorSession {
    fn default() -> Self {
        Self {
            expression: String::new(),
            mode: SessionMode::Standard,
            base: Base::Hex,
            degrees: true,
            memory: Decimal::ZERO,
            history: Vec::new(),
            last_result: None,
            answered: false,
        }
    }
}

impl CalculatorSession {
    pub fn expression(&self) -> &str {
        &self.expression
    }

    pub fn mode(&self) -> SessionMode {
        self.mode
    }

    pub fn base(&self) -> Base {
        self.base
    }

    pub fn degrees(&self) -> bool {
        self.degrees
    }

    pub fn set_degrees(&mut self, degrees: bool) {
        self.degrees = degrees;
    }

    pub fn memory(&self) -> Decimal {
        self.memory
    }

    pub fn history(&self) -> &[HistoryEntry] {
        &self.history
    }

    pub fn last_result(&self) -> Option<&str> {
        self.last_result.as_deref()
    }

    pub fn set_mode(&mut self, mode: SessionMode) {
        // Only Programmer reads an answer such as 0xFF.
        if self.answered && self.mode == SessionMode::Programmer && mode != self.mode {
            self.set_base(Base::Decimal);
        }
        self.mode = mode;
    }

    pub fn toggle_mode(&mut self) {
        self.set_mode(self.mode.next());
    }

    pub fn set_base(&mut self, base: Base) {
        self.base = base;
        if self.mode == SessionMode::Programmer && self.answered {
            if let Some(value) = self
                .last_result
                .as_deref()
                .and_then(|result| programmer::parse_value(result).ok())
            {
                let formatted = programmer::format(value, base);
                self.expression = formatted.clone();
                self.last_result = Some(formatted);
            }
        }
    }

    pub fn cycle_base(&mut self) {
        self.set_base(self.base.next());
    }

    pub fn answered(&self) -> bool {
        self.answered
    }

    /// The answer so far, or `None` while the expression is unfinished.
    pub fn preview(&self) -> Option<String> {
        self.clone().evaluate().ok()
    }

    pub fn clear(&mut self) {
        self.answered = false;
        self.expression.clear();
    }

    pub fn backspace(&mut self) {
        self.answered = false;
        self.expression.pop();
    }

    pub fn push(&mut self, text: &str) -> Result<(), CalculatorError> {
        let starts = |letter: char| letter.is_ascii_alphanumeric() || ".(~".contains(letter);
        if self.answered && text.starts_with(starts) {
            self.expression.clear();
        }
        self.answered = false;
        if text.is_empty()
            || !text.is_ascii()
            || text.chars().any(char::is_control)
            || self.expression.chars().count() + text.chars().count() > MAX_EXPRESSION_CHARS
        {
            return Err(CalculatorError(
                "expression must be ASCII and at most 256 characters".into(),
            ));
        }
        self.expression.push_str(text);
        Ok(())
    }

    /// Typed or pasted text as people write numbers: `×`, `1 000`, and `3,5`
    /// where the comma is the decimal sign.
    pub fn push_written(&mut self, text: &str, comma: bool) -> Result<(), CalculatorError> {
        let pasted = text.trim().chars().count() > 1;
        let mut text = text
            .trim()
            .replace(['\u{d7}', '\u{22c5}'], "*")
            .replace('\u{f7}', "/")
            .replace(['\u{2212}', '\u{2013}'], "-")
            .replace(['\u{a0}', '\u{202f}', '\''], "");
        // min(1, 2) needs its comma.
        let list = |words: &str| words.contains("min(") || words.contains("max(");
        if !list(&self.expression) && !list(&text) {
            if comma {
                if pasted && text.contains(',') {
                    text = text.replace('.', "");
                }
                text = text.replace(',', ".");
            } else if pasted {
                text = text.replace(',', "");
            }
        }
        self.push(&text)
    }

    pub fn toggle_sign(&mut self) {
        let rest = self.expression.strip_prefix('-');
        if let Some(inside) = rest.and_then(whole_brackets) {
            self.expression = inside.to_owned();
        } else if let Some(number) = rest.filter(|rest| {
            rest.bytes()
                .all(|byte| byte.is_ascii_digit() || byte == b'.')
        }) {
            self.expression = number.to_owned();
        } else if !self.expression.is_empty() {
            self.expression = format!("-({})", self.expression);
        }
    }

    fn evaluator_mode(&self) -> Mode {
        match self.mode {
            SessionMode::Standard | SessionMode::Programmer => Mode::Standard,
            SessionMode::Scientific if self.degrees => Mode::ScientificDegrees,
            SessionMode::Scientific => Mode::Scientific,
        }
    }

    pub fn evaluate(&mut self) -> Result<String, CalculatorError> {
        let expression = self.expression.trim().to_owned();
        let result = match self.mode {
            SessionMode::Programmer => programmer::evaluate_text(&expression, self.base)?,
            _ => evaluate_expression(&expression, self.evaluator_mode())?,
        };
        self.history.push(HistoryEntry {
            expression,
            result: result.clone(),
        });
        if self.history.len() > MAX_HISTORY {
            self.history.remove(0);
        }
        self.expression = result.clone();
        self.last_result = Some(result.clone());
        self.answered = true;
        Ok(result)
    }

    pub fn memory_add(&mut self, subtract: bool) -> Result<Decimal, CalculatorError> {
        let value = if self.mode == SessionMode::Programmer {
            Decimal::from(programmer::evaluate(&self.expression)?)
        } else {
            evaluate(&self.expression, self.evaluator_mode())?
        };
        self.memory = if subtract {
            self.memory
                .checked_sub(value)
                .ok_or_else(|| CalculatorError("memory overflow".into()))?
        } else {
            self.memory
                .checked_add(value)
                .ok_or_else(|| CalculatorError("memory overflow".into()))?
        };
        Ok(self.memory)
    }

    pub fn memory_recall(&mut self) -> Result<(), CalculatorError> {
        let memory = if self.mode == SessionMode::Programmer {
            let value = self.memory.to_u64().ok_or_else(|| {
                CalculatorError("memory is outside the unsigned 64-bit range".into())
            })?;
            programmer::format(value, self.base)
        } else {
            format_decimal(self.memory)
        };
        // "5 +" goes on with the memory; anything finished is replaced.
        if !self
            .expression
            .ends_with(|end| "+-*/^%(&|<>~,".contains(end))
            || (self.mode != SessionMode::Programmer && self.expression.ends_with('%'))
        {
            self.expression.clear();
        }
        self.answered = false;
        self.push(&memory)
    }

    pub fn recall(&mut self, index: usize) -> Result<(), CalculatorError> {
        let entry = self
            .history
            .get(index)
            .ok_or_else(|| CalculatorError("unknown history entry".into()))?;
        self.expression = entry.expression.clone();
        self.answered = false;
        Ok(())
    }
}

/// What is inside, when one pair of brackets holds all of `text`.
fn whole_brackets(text: &str) -> Option<&str> {
    let inside = text.strip_prefix('(')?.strip_suffix(')')?;
    let mut depth = 0;
    for byte in inside.bytes() {
        match byte {
            b'(' => depth += 1,
            b')' if depth == 0 => return None,
            b')' => depth -= 1,
            _ => {}
        }
    }
    Some(inside)
}

fn evaluate_expression(expression: &str, mode: Mode) -> Result<String, CalculatorError> {
    if expression == "convert" || expression.starts_with("convert ") {
        let arguments = expression
            .strip_prefix("convert")
            .unwrap_or_default()
            .split_whitespace()
            .collect::<Vec<_>>();
        if arguments.len() != 4 {
            return Err(CalculatorError(
                "usage: convert <category> <value> <from> <to>".into(),
            ));
        }
        let category = Category::parse(arguments[0])
            .ok_or_else(|| CalculatorError(format!("unknown category {}", arguments[0])))?;
        return convert_text(category, arguments[1], arguments[2], arguments[3]);
    }
    evaluate_text(expression, mode)
}
