use rust_decimal::Decimal;
use std::fmt;
use std::str::FromStr;

const MAX_EXPRESSION_CHARS: usize = 256;
const MAX_DEPTH: usize = 64;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Standard,
    /// Angles in radians.
    Scientific,
    /// Scientific with angles in degrees.
    ScientificDegrees,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Category {
    Length,
    Mass,
    Temperature,
    Time,
    Data,
    Speed,
    Volume,
}

impl Category {
    pub fn parse(value: &str) -> Option<Self> {
        match value.to_ascii_lowercase().as_str() {
            "length" => Some(Self::Length),
            "mass" => Some(Self::Mass),
            "temperature" => Some(Self::Temperature),
            "time" => Some(Self::Time),
            "data" => Some(Self::Data),
            "speed" => Some(Self::Speed),
            "volume" => Some(Self::Volume),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CalculatorError(pub String);

impl fmt::Display for CalculatorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for CalculatorError {}

fn error(message: impl Into<String>) -> CalculatorError {
    CalculatorError(message.into())
}

pub fn evaluate(expression: &str, mode: Mode) -> Result<Decimal, CalculatorError> {
    if expression.chars().count() > MAX_EXPRESSION_CHARS {
        return Err(error("expression is longer than 256 characters"));
    }
    if !expression.is_ascii() {
        return Err(error("expression must use ASCII numbers and operators"));
    }
    let tokens = tokenize(expression)?;
    if tokens.is_empty() {
        return Err(error("expression is empty"));
    }
    let mut parser = Parser {
        tokens: &tokens,
        position: 0,
        mode,
        depth: 0,
        percent: false,
    };
    let value = parser.expression()?;
    if parser.position != tokens.len() {
        return Err(error(format!(
            "unexpected token {:?}",
            tokens[parser.position]
        )));
    }
    Ok(value)
}

pub fn evaluate_text(expression: &str, mode: Mode) -> Result<String, CalculatorError> {
    evaluate(expression, mode).map(format_decimal)
}

/// An answer short enough to read: ten decimals at most. Anything that is not
/// a plain number stays as it is.
pub fn short_answer(answer: &str) -> String {
    match answer.parse::<Decimal>() {
        Ok(value) if answer.contains('.') && value.round_dp(10) != Decimal::ZERO => {
            format_decimal(value.round_dp(10))
        }
        _ => answer.to_owned(),
    }
}

pub fn format_decimal(value: Decimal) -> String {
    if value.is_zero() {
        "0".to_owned()
    } else {
        value.normalize().to_string()
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Number(Decimal),
    Ident(String),
    Plus,
    Minus,
    Star,
    Slash,
    Caret,
    Percent,
    LeftParen,
    RightParen,
    Comma,
}

fn tokenize(expression: &str) -> Result<Vec<Token>, CalculatorError> {
    let bytes = expression.as_bytes();
    let mut tokens = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte.is_ascii_whitespace() {
            index += 1;
            continue;
        }
        let token = match byte {
            b'+' => {
                index += 1;
                Token::Plus
            }
            b'-' => {
                index += 1;
                Token::Minus
            }
            b'*' => {
                index += 1;
                Token::Star
            }
            b'/' => {
                index += 1;
                Token::Slash
            }
            b'^' => {
                index += 1;
                Token::Caret
            }
            b'%' => {
                index += 1;
                Token::Percent
            }
            b'(' => {
                index += 1;
                Token::LeftParen
            }
            b')' => {
                index += 1;
                Token::RightParen
            }
            b',' => {
                index += 1;
                Token::Comma
            }
            b'0'..=b'9' | b'.' => {
                let start = index;
                let mut dots = 0;
                while index < bytes.len() && bytes[index].is_ascii_digit() {
                    index += 1;
                }
                if index < bytes.len() && bytes[index] == b'.' {
                    dots += 1;
                    index += 1;
                    while index < bytes.len() && bytes[index].is_ascii_digit() {
                        index += 1;
                    }
                }
                if dots > 1 || start == index || expression[start..index].ends_with('.') {
                    return Err(error("invalid decimal number"));
                }
                if index < bytes.len() && matches!(bytes[index], b'e' | b'E') {
                    let exponent = index;
                    index += 1;
                    if index < bytes.len() && matches!(bytes[index], b'+' | b'-') {
                        index += 1;
                    }
                    let digits = index;
                    while index < bytes.len() && bytes[index].is_ascii_digit() {
                        index += 1;
                    }
                    if digits == index {
                        index = exponent;
                    }
                }
                let value = Decimal::from_str(&expression[start..index])
                    .map_err(|_| error("invalid decimal number"))?;
                Token::Number(value)
            }
            b'a'..=b'z' | b'A'..=b'Z' | b'_' => {
                let start = index;
                index += 1;
                while index < bytes.len()
                    && (bytes[index].is_ascii_alphanumeric() || bytes[index] == b'_')
                {
                    index += 1;
                }
                Token::Ident(expression[start..index].to_ascii_lowercase())
            }
            _ => {
                return Err(error(format!(
                    "unexpected character {:?}",
                    char::from(byte)
                )))
            }
        };
        tokens.push(token);
        if tokens.len() > MAX_EXPRESSION_CHARS {
            return Err(error("expression has too many tokens"));
        }
    }
    Ok(tokens)
}

struct Parser<'a> {
    tokens: &'a [Token],
    position: usize,
    mode: Mode,
    depth: usize,
    /// The term just read was a plain percentage, such as `10%`.
    percent: bool,
}

impl Parser<'_> {
    fn expression(&mut self) -> Result<Decimal, CalculatorError> {
        self.enter()?;
        let result = (|| {
            let mut value = self.term()?;
            loop {
                match self.peek() {
                    Some(Token::Plus) => {
                        self.position += 1;
                        let term = self.term()?;
                        value = value
                            .checked_add(self.share_of(value, term)?)
                            .ok_or_else(|| error("addition overflow"))?;
                    }
                    Some(Token::Minus) => {
                        self.position += 1;
                        let term = self.term()?;
                        value = value
                            .checked_sub(self.share_of(value, term)?)
                            .ok_or_else(|| error("subtraction overflow"))?;
                    }
                    _ => break,
                }
            }
            Ok(value)
        })();
        self.depth -= 1;
        result
    }

    /// `200 + 10%` means 10% of 200, as on every pocket calculator.
    fn share_of(&self, value: Decimal, term: Decimal) -> Result<Decimal, CalculatorError> {
        if !self.percent {
            return Ok(term);
        }
        value
            .checked_mul(term)
            .ok_or_else(|| error("percent overflow"))
    }

    fn term(&mut self) -> Result<Decimal, CalculatorError> {
        self.enter()?;
        let result = (|| {
            let mut value = self.unary()?;
            loop {
                match self.peek() {
                    Some(Token::Star) => {
                        self.position += 1;
                        value = value
                            .checked_mul(self.unary()?)
                            .ok_or_else(|| error("multiplication overflow"))?;
                        self.percent = false;
                    }
                    Some(Token::Slash) => {
                        self.position += 1;
                        let divisor = self.unary()?;
                        if divisor.is_zero() {
                            return Err(error("division by zero"));
                        }
                        value = value
                            .checked_div(divisor)
                            .ok_or_else(|| error("division overflow"))?;
                        self.percent = false;
                    }
                    _ => break,
                }
            }
            Ok(value)
        })();
        self.depth -= 1;
        result
    }

    fn unary(&mut self) -> Result<Decimal, CalculatorError> {
        self.enter()?;
        let result = match self.peek() {
            Some(Token::Plus) => {
                self.position += 1;
                self.unary()
            }
            Some(Token::Minus) => {
                self.position += 1;
                Decimal::ZERO
                    .checked_sub(self.unary()?)
                    .ok_or_else(|| error("negation overflow"))
            }
            _ => self.power(),
        };
        self.depth -= 1;
        result
    }

    fn power(&mut self) -> Result<Decimal, CalculatorError> {
        self.enter()?;
        let result = (|| {
            let mut base = self.primary()?;
            self.percent = false;
            while matches!(self.peek(), Some(Token::Percent)) {
                self.percent = true;
                self.position += 1;
                base = base
                    .checked_div(Decimal::from(100))
                    .ok_or_else(|| error("percent overflow"))?;
            }
            if matches!(self.peek(), Some(Token::Caret)) {
                if self.mode == Mode::Standard {
                    return Err(error("powers require scientific mode"));
                }
                self.position += 1;
                let exponent = self.unary()?;
                self.percent = false;
                return decimal_power(base, exponent);
            }
            Ok(base)
        })();
        self.depth -= 1;
        result
    }

    fn primary(&mut self) -> Result<Decimal, CalculatorError> {
        self.enter()?;
        let result = (|| {
            let token = self
                .peek()
                .cloned()
                .ok_or_else(|| error("expected a number"))?;
            self.position += 1;
            match token {
                Token::Number(value) => Ok(value),
                Token::LeftParen => {
                    let value = self.expression()?;
                    if !matches!(self.peek(), Some(Token::RightParen)) {
                        return Err(error("missing closing parenthesis"));
                    }
                    self.position += 1;
                    Ok(value)
                }
                Token::Ident(name) => {
                    if matches!(self.peek(), Some(Token::LeftParen)) {
                        self.position += 1;
                        let first = self.expression()?;
                        let second = if matches!(self.peek(), Some(Token::Comma)) {
                            self.position += 1;
                            Some(self.expression()?)
                        } else {
                            None
                        };
                        if !matches!(self.peek(), Some(Token::RightParen)) {
                            return Err(error("missing closing parenthesis"));
                        }
                        self.position += 1;
                        self.function(&name, first, second)
                    } else {
                        self.constant(&name)
                    }
                }
                _ => Err(error("expected a number, constant or parenthesis")),
            }
        })();
        self.depth -= 1;
        result
    }

    fn constant(&self, name: &str) -> Result<Decimal, CalculatorError> {
        if self.mode == Mode::Standard {
            return Err(error("constants require scientific mode"));
        }
        match name {
            "pi" => decimal("3.1415926535897932384626433832"),
            "e" => decimal("2.7182818284590452353602874714"),
            "tau" => decimal("6.2831853071795864769252867666"),
            _ => Err(error(format!("unknown constant {name}"))),
        }
    }

    fn function(
        &self,
        name: &str,
        first: Decimal,
        second: Option<Decimal>,
    ) -> Result<Decimal, CalculatorError> {
        if self.mode == Mode::Standard {
            return Err(error("functions require scientific mode"));
        }
        if matches!(name, "min" | "max") {
            let second = second.ok_or_else(|| error(format!("{name} needs two arguments")))?;
            return Ok(if name == "min" {
                first.min(second)
            } else {
                first.max(second)
            });
        }
        if second.is_some() {
            return Err(error(format!("{name} needs one argument")));
        }
        match name {
            "abs" => Ok(first.abs()),
            "floor" => Ok(first.floor()),
            "ceil" => Ok(first.ceil()),
            "round" => Ok(first.round()),
            "trunc" => Ok(first.trunc()),
            "sqrt" => self.real(first, f64::sqrt),
            "sin" => self.angle_in(first, f64::sin),
            "cos" => self.angle_in(first, f64::cos),
            "tan" => {
                let right_angle = Decimal::from(90);
                if self.mode == Mode::ScientificDegrees
                    && (first % Decimal::from(180)).abs() == right_angle
                {
                    return Err(error("tan has no value at 90 degrees"));
                }
                self.angle_in(first, f64::tan)
            }
            "asin" => self.angle_out(first, f64::asin),
            "acos" => self.angle_out(first, f64::acos),
            "atan" => self.angle_out(first, f64::atan),
            "sinh" => self.real(first, f64::sinh),
            "cosh" => self.real(first, f64::cosh),
            "tanh" => self.real(first, f64::tanh),
            "ln" => self.real(first, f64::ln),
            "log" | "log10" => self.real(first, f64::log10),
            "exp" => self.real(first, f64::exp),
            _ => Err(error(format!("unknown function {name}"))),
        }
    }

    fn real(&self, value: Decimal, function: fn(f64) -> f64) -> Result<Decimal, CalculatorError> {
        let input = to_f64(value)?;
        let output = function(input);
        if !output.is_finite() {
            return Err(error("function result is not finite"));
        }
        from_f64(output)
    }

    fn angle_in(
        &self,
        angle: Decimal,
        function: fn(f64) -> f64,
    ) -> Result<Decimal, CalculatorError> {
        if self.mode != Mode::ScientificDegrees {
            return self.real(angle, function);
        }
        let turn = angle % Decimal::from(360);
        let value = self.real(turn, |degrees| degrees.to_radians())?;
        let value = self.real(value, function)?;
        // sin(180) and cos(60) are exact on paper but not in binary.
        Ok(if (turn % Decimal::from(15)).is_zero() {
            value.round_dp(14)
        } else {
            value
        })
    }

    fn angle_out(
        &self,
        value: Decimal,
        function: fn(f64) -> f64,
    ) -> Result<Decimal, CalculatorError> {
        let angle = self.real(value, function)?;
        if self.mode != Mode::ScientificDegrees {
            return Ok(angle);
        }
        let degrees = self.real(angle, f64::to_degrees)?;
        let whole = degrees.round();
        let close = (degrees - whole).abs() < Decimal::new(1, 12);
        Ok(if close && !whole.is_zero() {
            whole
        } else {
            degrees
        })
    }

    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.position)
    }

    fn enter(&mut self) -> Result<(), CalculatorError> {
        if self.depth >= MAX_DEPTH {
            return Err(error("expression is nested too deeply"));
        }
        self.depth += 1;
        Ok(())
    }
}

fn decimal(value: &str) -> Result<Decimal, CalculatorError> {
    Decimal::from_str(value).map_err(|_| error("invalid decimal constant"))
}

fn to_f64(value: Decimal) -> Result<f64, CalculatorError> {
    value
        .to_string()
        .parse::<f64>()
        .ok()
        .filter(|value| value.is_finite())
        .ok_or_else(|| error("number is outside the scientific function range"))
}

fn from_f64(value: f64) -> Result<Decimal, CalculatorError> {
    let text = format!("{value:.15e}");
    Decimal::from_str(&text).map_err(|_| error("function result is outside decimal range"))
}

fn integer_power(base: Decimal, exponent: u64) -> Result<Decimal, CalculatorError> {
    let mut exponent = exponent;
    let mut factor = base;
    let mut result = Decimal::ONE;
    while exponent != 0 {
        if exponent % 2 == 1 {
            result = result
                .checked_mul(factor)
                .ok_or_else(|| error("power overflow"))?;
        }
        exponent /= 2;
        if exponent != 0 {
            factor = factor
                .checked_mul(factor)
                .ok_or_else(|| error("power overflow"))?;
        }
    }
    Ok(result)
}

fn decimal_power(base: Decimal, exponent: Decimal) -> Result<Decimal, CalculatorError> {
    if base.is_zero() && exponent <= Decimal::ZERO {
        return Err(error("zero cannot be raised to a non-positive power"));
    }
    if exponent.fract().is_zero() {
        let integer = exponent
            .normalize()
            .to_string()
            .parse::<i64>()
            .map_err(|_| error("integer exponent is too large"))?;
        if integer.unsigned_abs() > 1000 {
            return Err(error("integer exponent must be between -1000 and 1000"));
        }
        let power = integer_power(base, integer.unsigned_abs())?;
        if integer < 0 {
            Decimal::ONE
                .checked_div(power)
                .ok_or_else(|| error("power overflow"))
        } else {
            Ok(power)
        }
    } else {
        if base < Decimal::ZERO {
            return Err(error("a negative base needs an integer exponent"));
        }
        let result = to_f64(base)?.powf(to_f64(exponent)?);
        if !result.is_finite() {
            return Err(error("power result is not finite"));
        }
        from_f64(result)
    }
}

#[derive(Clone, Copy)]
struct Unit {
    names: &'static [&'static str],
    factor: &'static str,
}

pub fn convert(
    category: Category,
    value: Decimal,
    from: &str,
    to: &str,
) -> Result<Decimal, CalculatorError> {
    if category == Category::Temperature {
        return convert_temperature(value, from, to);
    }
    let units = units(category);
    let source = find_unit(units, from)?;
    let target = find_unit(units, to)?;
    let (source_num, source_den) = factor(source.factor)?;
    let (target_num, target_den) = factor(target.factor)?;
    value
        .checked_mul(source_num)
        .and_then(|value| value.checked_mul(target_den))
        .and_then(|value| value.checked_div(source_den.checked_mul(target_num)?))
        .ok_or_else(|| error("conversion is outside decimal range"))
}

pub fn convert_text(
    category: Category,
    value: &str,
    from: &str,
    to: &str,
) -> Result<String, CalculatorError> {
    let value = Decimal::from_str(value).map_err(|_| error("invalid conversion value"))?;
    convert(category, value, from, to).map(format_decimal)
}

fn units(category: Category) -> &'static [Unit] {
    const LENGTH: &[Unit] = &[
        Unit {
            names: &["mm", "millimeter", "millimetre"],
            factor: "0.001",
        },
        Unit {
            names: &["cm", "centimeter", "centimetre"],
            factor: "0.01",
        },
        Unit {
            names: &["m", "meter", "metre"],
            factor: "1",
        },
        Unit {
            names: &["km", "kilometer", "kilometre"],
            factor: "1000",
        },
        Unit {
            names: &["in", "inch"],
            factor: "0.0254",
        },
        Unit {
            names: &["ft", "foot", "feet"],
            factor: "0.3048",
        },
        Unit {
            names: &["yd", "yard"],
            factor: "0.9144",
        },
        Unit {
            names: &["mi", "mile"],
            factor: "1609.344",
        },
        Unit {
            names: &["nmi"],
            factor: "1852",
        },
    ];
    const MASS: &[Unit] = &[
        Unit {
            names: &["mg"],
            factor: "0.001",
        },
        Unit {
            names: &["g", "gram"],
            factor: "1",
        },
        Unit {
            names: &["kg", "kilogram"],
            factor: "1000",
        },
        Unit {
            names: &["t", "tonne"],
            factor: "1000000",
        },
        Unit {
            names: &["oz", "ounce"],
            factor: "28.349523125",
        },
        Unit {
            names: &["lb", "lbs", "pound"],
            factor: "453.59237",
        },
    ];
    const TIME: &[Unit] = &[
        Unit {
            names: &["ms", "millisecond"],
            factor: "0.001",
        },
        Unit {
            names: &["s", "sec", "second"],
            factor: "1",
        },
        Unit {
            names: &["min", "minute"],
            factor: "60",
        },
        Unit {
            names: &["h", "hour"],
            factor: "3600",
        },
        Unit {
            names: &["day", "d"],
            factor: "86400",
        },
        Unit {
            names: &["week"],
            factor: "604800",
        },
    ];
    const DATA: &[Unit] = &[
        Unit {
            names: &["b", "byte"],
            factor: "1",
        },
        Unit {
            names: &["kb"],
            factor: "1000",
        },
        Unit {
            names: &["mb"],
            factor: "1000000",
        },
        Unit {
            names: &["gb"],
            factor: "1000000000",
        },
        Unit {
            names: &["tb"],
            factor: "1000000000000",
        },
        Unit {
            names: &["kib"],
            factor: "1024",
        },
        Unit {
            names: &["mib"],
            factor: "1048576",
        },
        Unit {
            names: &["gib"],
            factor: "1073741824",
        },
        Unit {
            names: &["tib"],
            factor: "1099511627776",
        },
    ];
    const SPEED: &[Unit] = &[
        Unit {
            names: &["m/s", "mps"],
            factor: "1",
        },
        Unit {
            names: &["km/h", "kmh", "kph"],
            factor: "5/18",
        },
        Unit {
            names: &["mph"],
            factor: "1397/3125",
        },
        Unit {
            names: &["kn", "knot"],
            factor: "463/900",
        },
    ];
    const VOLUME: &[Unit] = &[
        Unit {
            names: &["ml", "milliliter", "millilitre"],
            factor: "0.001",
        },
        Unit {
            names: &["l", "liter", "litre"],
            factor: "1",
        },
        Unit {
            names: &["m3", "m^3"],
            factor: "1000",
        },
        Unit {
            names: &["tsp", "teaspoon"],
            factor: "0.00492892159375",
        },
        Unit {
            names: &["tbsp", "tablespoon"],
            factor: "0.01478676478125",
        },
        Unit {
            names: &["floz", "us-floz"],
            factor: "0.0295735295625",
        },
        Unit {
            names: &["cup", "us-cup"],
            factor: "0.2365882365",
        },
        Unit {
            names: &["pt", "us-pint"],
            factor: "0.473176473",
        },
        Unit {
            names: &["qt", "us-quart"],
            factor: "0.946352946",
        },
        Unit {
            names: &["gal", "us-gallon"],
            factor: "3.785411784",
        },
    ];
    match category {
        Category::Length => LENGTH,
        Category::Mass => MASS,
        Category::Time => TIME,
        Category::Data => DATA,
        Category::Speed => SPEED,
        Category::Volume => VOLUME,
        Category::Temperature => &[],
    }
}

fn find_unit(units: &[Unit], name: &str) -> Result<Unit, CalculatorError> {
    units
        .iter()
        .copied()
        .find(|unit| {
            unit.names
                .iter()
                .any(|candidate| candidate.eq_ignore_ascii_case(name))
        })
        .ok_or_else(|| error(format!("unknown unit {name}")))
}

fn factor(text: &str) -> Result<(Decimal, Decimal), CalculatorError> {
    if let Some((numerator, denominator)) = text.split_once('/') {
        Ok((decimal(numerator)?, decimal(denominator)?))
    } else {
        Ok((decimal(text)?, Decimal::ONE))
    }
}

fn convert_temperature(value: Decimal, from: &str, to: &str) -> Result<Decimal, CalculatorError> {
    let canonical = |name: &str| {
        if ["c", "celsius", "°c"]
            .iter()
            .any(|item| item.eq_ignore_ascii_case(name))
        {
            Ok('C')
        } else if ["f", "fahrenheit", "°f"]
            .iter()
            .any(|item| item.eq_ignore_ascii_case(name))
        {
            Ok('F')
        } else if ["k", "kelvin"]
            .iter()
            .any(|item| item.eq_ignore_ascii_case(name))
        {
            Ok('K')
        } else {
            Err(error(format!("unknown temperature unit {name}")))
        }
    };
    let source = canonical(from)?;
    let target = canonical(to)?;
    let five = decimal("5")?;
    let nine = decimal("9")?;
    let thirty_two = decimal("32")?;
    let celsius = match source {
        'C' => value,
        'F' => value
            .checked_sub(thirty_two)
            .and_then(|value| value.checked_mul(five))
            .and_then(|value| value.checked_div(nine))
            .ok_or_else(|| error("temperature conversion overflow"))?,
        'K' => value
            .checked_sub(decimal("273.15")?)
            .ok_or_else(|| error("temperature conversion overflow"))?,
        _ => unreachable!(),
    };
    if celsius < decimal("-273.15")? {
        return Err(error("temperature is below absolute zero"));
    }
    match target {
        'C' => Ok(celsius),
        'F' => celsius
            .checked_mul(nine)
            .and_then(|value| value.checked_div(five))
            .and_then(|value| value.checked_add(thirty_two))
            .ok_or_else(|| error("temperature conversion overflow")),
        'K' => celsius
            .checked_add(decimal("273.15")?)
            .ok_or_else(|| error("temperature conversion overflow")),
        _ => unreachable!(),
    }
}
