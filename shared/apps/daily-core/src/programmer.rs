use crate::calculator::CalculatorError;

const MAX_EXPRESSION_CHARS: usize = 256;
const MAX_DEPTH: usize = 64;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Base {
    #[default]
    Hex,
    Decimal,
    Octal,
    Binary,
}

impl Base {
    pub fn parse(value: &str) -> Option<Self> {
        match value.to_ascii_lowercase().as_str() {
            "hex" | "hexadecimal" => Some(Self::Hex),
            "dec" | "decimal" => Some(Self::Decimal),
            "oct" | "octal" => Some(Self::Octal),
            "bin" | "binary" => Some(Self::Binary),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Hex => "Hex",
            Self::Decimal => "Dec",
            Self::Octal => "Oct",
            Self::Binary => "Bin",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Hex => Self::Decimal,
            Self::Decimal => Self::Octal,
            Self::Octal => Self::Binary,
            Self::Binary => Self::Hex,
        }
    }
}

pub fn format(value: u64, base: Base) -> String {
    match base {
        Base::Hex => format!("0x{value:X}"),
        Base::Decimal => value.to_string(),
        Base::Octal => format!("0o{value:o}"),
        Base::Binary => format!("0b{value:b}"),
    }
}

pub fn parse_value(expression: &str) -> Result<u64, CalculatorError> {
    let mut parser = Parser {
        input: expression.as_bytes(),
        position: 0,
    };
    parser.skip_space();
    let value = parser.literal()?;
    parser.skip_space();
    if parser.position != parser.input.len() {
        return Err(error("invalid integer literal"));
    }
    Ok(value)
}

pub fn evaluate(expression: &str) -> Result<u64, CalculatorError> {
    if expression.is_empty()
        || expression.chars().count() > MAX_EXPRESSION_CHARS
        || !expression.is_ascii()
    {
        return Err(error("expression must be ASCII and at most 256 characters"));
    }
    let mut parser = Parser {
        input: expression.as_bytes(),
        position: 0,
    };
    let value = parser.or(0)?;
    parser.skip_space();
    if parser.position != parser.input.len() {
        return Err(error("unexpected programmer expression input"));
    }
    Ok(value)
}

pub fn evaluate_text(expression: &str, base: Base) -> Result<String, CalculatorError> {
    evaluate(expression).map(|value| format(value, base))
}

fn error(message: impl Into<String>) -> CalculatorError {
    CalculatorError(message.into())
}

struct Parser<'a> {
    input: &'a [u8],
    position: usize,
}

impl Parser<'_> {
    fn skip_space(&mut self) {
        while self
            .input
            .get(self.position)
            .is_some_and(u8::is_ascii_whitespace)
        {
            self.position += 1;
        }
    }

    fn consume(&mut self, token: &[u8]) -> bool {
        self.skip_space();
        if self.input[self.position..].starts_with(token) {
            self.position += token.len();
            true
        } else {
            false
        }
    }

    fn or(&mut self, depth: usize) -> Result<u64, CalculatorError> {
        let mut value = self.xor(depth)?;
        while self.consume(b"|") {
            let rhs = self.xor(depth)?;
            value |= rhs;
        }
        Ok(value)
    }

    fn xor(&mut self, depth: usize) -> Result<u64, CalculatorError> {
        let mut value = self.and(depth)?;
        while self.consume(b"^") {
            let rhs = self.and(depth)?;
            value ^= rhs;
        }
        Ok(value)
    }

    fn and(&mut self, depth: usize) -> Result<u64, CalculatorError> {
        let mut value = self.shift(depth)?;
        while self.consume(b"&") {
            let rhs = self.shift(depth)?;
            value &= rhs;
        }
        Ok(value)
    }

    fn shift(&mut self, depth: usize) -> Result<u64, CalculatorError> {
        let mut value = self.additive(depth)?;
        loop {
            if self.consume(b"<<") {
                let rhs = self.additive(depth)?;
                value = value
                    .checked_shl(u32::try_from(rhs).map_err(|_| error("shift is too large"))?)
                    .ok_or_else(|| error("shift must be less than 64"))?;
            } else if self.consume(b">>") {
                let rhs = self.additive(depth)?;
                value = value
                    .checked_shr(u32::try_from(rhs).map_err(|_| error("shift is too large"))?)
                    .ok_or_else(|| error("shift must be less than 64"))?;
            } else {
                return Ok(value);
            }
        }
    }

    fn additive(&mut self, depth: usize) -> Result<u64, CalculatorError> {
        let mut value = self.multiplicative(depth)?;
        loop {
            if self.consume(b"+") {
                let rhs = self.multiplicative(depth)?;
                value = value
                    .checked_add(rhs)
                    .ok_or_else(|| error("programmer addition overflow"))?;
            } else if self.consume(b"-") {
                let rhs = self.multiplicative(depth)?;
                value = value
                    .checked_sub(rhs)
                    .ok_or_else(|| error("programmer subtraction underflow"))?;
            } else {
                return Ok(value);
            }
        }
    }

    fn multiplicative(&mut self, depth: usize) -> Result<u64, CalculatorError> {
        let mut value = self.unary(depth)?;
        loop {
            if self.consume(b"*") {
                let rhs = self.unary(depth)?;
                value = value
                    .checked_mul(rhs)
                    .ok_or_else(|| error("programmer multiplication overflow"))?;
            } else if self.consume(b"/") {
                let rhs = self.unary(depth)?;
                value = value
                    .checked_div(rhs)
                    .ok_or_else(|| error("programmer division by zero"))?;
            } else if self.consume(b"%") {
                let rhs = self.unary(depth)?;
                value = value
                    .checked_rem(rhs)
                    .ok_or_else(|| error("programmer remainder by zero"))?;
            } else {
                return Ok(value);
            }
        }
    }

    fn unary(&mut self, depth: usize) -> Result<u64, CalculatorError> {
        if depth >= MAX_DEPTH {
            return Err(error("programmer expression is too deeply nested"));
        }
        if self.consume(b"~") {
            return Ok(!self.unary(depth + 1)?);
        }
        if self.consume(b"-") {
            let value = self.unary(depth + 1)?;
            return 0_u64
                .checked_sub(value)
                .ok_or_else(|| error("negative values are outside unsigned 64-bit mode"));
        }
        if self.consume(b"+") {
            return self.unary(depth + 1);
        }
        self.primary(depth + 1)
    }

    fn primary(&mut self, depth: usize) -> Result<u64, CalculatorError> {
        if depth >= MAX_DEPTH {
            return Err(error("programmer expression is too deeply nested"));
        }
        if self.consume(b"(") {
            let value = self.or(depth)?;
            if !self.consume(b")") {
                return Err(error("missing closing parenthesis"));
            }
            return Ok(value);
        }
        self.literal()
    }

    fn literal(&mut self) -> Result<u64, CalculatorError> {
        self.skip_space();
        let start = self.position;
        let (radix, prefix) = if self.input[self.position..].starts_with(b"0x")
            || self.input[self.position..].starts_with(b"0X")
        {
            (16, 2)
        } else if self.input[self.position..].starts_with(b"0b")
            || self.input[self.position..].starts_with(b"0B")
        {
            (2, 2)
        } else if self.input[self.position..].starts_with(b"0o")
            || self.input[self.position..].starts_with(b"0O")
        {
            (8, 2)
        } else {
            (10, 0)
        };
        self.position += prefix;
        let digits = self.position;
        while self
            .input
            .get(self.position)
            .is_some_and(|byte| byte.is_ascii_alphanumeric() && (*byte as char).is_digit(radix))
        {
            self.position += 1;
        }
        if self.position == digits {
            self.position = start;
            return Err(error("expected an integer literal"));
        }
        let text = std::str::from_utf8(&self.input[digits..self.position])
            .map_err(|_| error("invalid integer literal"))?;
        u64::from_str_radix(text, radix).map_err(|_| error("integer literal is outside u64"))
    }
}
