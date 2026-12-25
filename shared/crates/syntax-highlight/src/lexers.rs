//! Hand-written lexers. Each one walks the input once, emits a span for every
//! byte, and treats anything it does not recognise as plain text.

use crate::{Language, Scope, Span};

#[derive(Default)]
pub(crate) struct Out {
    spans: Vec<Span>,
}

impl Out {
    fn push(&mut self, start: usize, end: usize, scope: Scope) {
        if start >= end {
            return;
        }
        if let Some(last) = self.spans.last_mut() {
            if last.scope == scope && last.end == start {
                last.end = end;
                return;
            }
        }
        self.spans.push(Span { start, end, scope });
    }

    pub(crate) fn finish(mut self, len: usize) -> Vec<Span> {
        let end = self.spans.last().map_or(0, |s| s.end);
        self.push(end, len, Scope::Text);
        self.spans
    }
}

pub(crate) fn run(language: Language, src: &str, base: usize, out: &mut Out) {
    let mut c = Cur {
        s: src,
        b: src.as_bytes(),
        i: 0,
        base,
        out,
    };
    match language {
        Language::Rust => rust(&mut c),
        Language::Json => json(&mut c),
        Language::Toml => toml(&mut c),
        Language::Shell => shell(&mut c, false),
        Language::PowerShell => shell(&mut c, true),
        Language::Markdown => markdown(&mut c),
    }
    let end = c.s.len();
    c.out.push(base + c.i.min(end), base + end, Scope::Text);
}

struct Cur<'a> {
    s: &'a str,
    b: &'a [u8],
    i: usize,
    base: usize,
    out: &'a mut Out,
}

fn is_ident_start(ch: char) -> bool {
    ch == '_' || ch.is_alphabetic()
}

fn is_ident(ch: char) -> bool {
    ch == '_' || ch.is_alphanumeric()
}

impl Cur<'_> {
    fn done(&self) -> bool {
        self.i >= self.b.len()
    }

    fn at(&self, off: usize) -> u8 {
        self.b.get(self.i + off).copied().unwrap_or(0)
    }

    fn rest(&self) -> &str {
        &self.s[self.i..]
    }

    fn ch(&self) -> char {
        self.rest().chars().next().unwrap_or('\0')
    }

    fn starts(&self, p: &str) -> bool {
        self.rest().starts_with(p)
    }

    fn emit(&mut self, start: usize, scope: Scope) {
        self.out.push(self.base + start, self.base + self.i, scope);
    }

    fn bump(&mut self) {
        self.i += self.ch().len_utf8().max(1);
    }

    fn eat_while(&mut self, f: impl Fn(char) -> bool) {
        while !self.done() && f(self.ch()) {
            self.bump();
        }
    }

    fn skip_line(&mut self) {
        while !self.done() && self.at(0) != b'\n' {
            self.bump();
        }
    }

    /// Consumes `open .. close` (exclusive of nothing); stops at EOF.
    fn until(&mut self, close: &str) {
        match self.rest().find(close) {
            Some(n) => self.i += n + close.len(),
            None => self.i = self.b.len(),
        }
    }

    /// Consumes a quoted string starting at the opening quote.
    fn quoted(&mut self, quote: u8, escape: Option<u8>, stop_at_eol: bool) {
        self.i += 1;
        while !self.done() {
            let b = self.at(0);
            if Some(b) == escape && self.i + 1 < self.b.len() {
                self.i += 1;
                self.bump();
                continue;
            }
            if b == quote {
                self.i += 1;
                return;
            }
            if stop_at_eol && b == b'\n' {
                return;
            }
            self.bump();
        }
    }

    fn ident(&mut self) -> &str {
        let start = self.i;
        self.eat_while(is_ident);
        &self.s[start..self.i]
    }

    /// Next non-whitespace byte on the same line, without consuming it.
    fn next_nonspace(&self) -> u8 {
        self.b[self.i..]
            .iter()
            .copied()
            .find(|b| *b != b' ' && *b != b'\t')
            .unwrap_or(0)
    }

    /// Whitespace as text, any other single character as an operator.
    fn other(&mut self) {
        let start = self.i;
        let ch = self.ch();
        self.bump();
        let scope = if ch.is_ascii_punctuation() {
            Scope::Operator
        } else {
            Scope::Text
        };
        self.emit(start, scope);
    }

    /// Consumes a number whose first character is already at or before `self.i`.
    fn number(&mut self, start: usize) {
        while !self.done() {
            let b = self.at(0);
            let exp_sign = (b == b'+' || b == b'-')
                && matches!(self.b.get(self.i.wrapping_sub(1)), Some(b'e' | b'E'))
                && !self.s[start..self.i].starts_with("0x");
            if b.is_ascii_alphanumeric()
                || b == b'_'
                || exp_sign
                || (b == b'.' && self.at(1).is_ascii_digit())
            {
                self.i += 1;
            } else {
                break;
            }
        }
        self.emit(start, Scope::Number);
    }
}

const RUST_KEYWORDS: &[&str] = &[
    "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum", "extern",
    "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub", "ref",
    "return", "self", "static", "struct", "super", "trait", "type", "unsafe", "use", "where",
    "while", "yield",
];

const RUST_PRIMITIVES: &[&str] = &[
    "bool", "char", "str", "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32", "i64",
    "i128", "isize", "f32", "f64",
];

fn rust(c: &mut Cur) {
    let mut prev_word = String::new();
    let mut after_dot = false;
    while !c.done() {
        let start = c.i;
        let b = c.at(0);
        if c.starts("//") {
            c.skip_line();
            c.emit(start, Scope::Comment);
        } else if c.starts("/*") {
            let mut depth = 0usize;
            while !c.done() {
                if c.starts("/*") {
                    depth += 1;
                    c.i += 2;
                } else if c.starts("*/") {
                    c.i += 2;
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                } else {
                    c.bump();
                }
            }
            c.emit(start, Scope::Comment);
        } else if let Some(hashes) = raw_string_prefix(c.rest()) {
            c.i += hashes.0;
            c.until(&format!("\"{}", "#".repeat(hashes.1)));
            c.emit(start, Scope::String);
        } else if b == b'"' || (b == b'b' && c.at(1) == b'"') {
            if b == b'b' {
                c.i += 1;
            }
            c.quoted(b'"', Some(b'\\'), false);
            c.emit(start, Scope::String);
        } else if b == b'\'' || (b == b'b' && c.at(1) == b'\'') {
            if b == b'b' {
                c.i += 1;
            }
            if let Some(len) = char_literal_len(c.rest()) {
                c.i += len;
                c.emit(start, Scope::String);
            } else {
                c.i += 1;
                c.ident();
                c.emit(start, Scope::Keyword);
            }
        } else if b == b'#' && (c.at(1) == b'[' || (c.at(1) == b'!' && c.at(2) == b'[')) {
            let mut depth = 0usize;
            while !c.done() {
                match c.at(0) {
                    b'[' => depth += 1,
                    b']' => {
                        depth -= 1;
                        if depth == 0 {
                            c.i += 1;
                            break;
                        }
                    }
                    b'\n' if depth == 0 => break,
                    _ => {}
                }
                c.bump();
            }
            c.emit(start, Scope::Macro);
        } else if b.is_ascii_digit() {
            c.number(start);
        } else if is_ident_start(c.ch()) {
            let word = c.ident().to_string();
            let next = c.at(0);
            let scope = if next == b'!' && c.at(1) != b'=' && !after_dot {
                c.i += 1;
                Scope::Macro
            } else if word == "true" || word == "false" {
                Scope::Constant
            } else if word == "Self"
                || RUST_PRIMITIVES.contains(&word.as_str())
                || matches!(prev_word.as_str(), "struct" | "enum" | "trait" | "union")
            {
                Scope::Type
            } else if RUST_KEYWORDS.contains(&word.as_str()) && !after_dot {
                Scope::Keyword
            } else if prev_word == "fn" || next == b'(' || c.starts("::<") {
                Scope::Function
            } else if word.starts_with(|ch: char| ch.is_uppercase()) {
                let all_caps = word.len() > 1
                    && word
                        .chars()
                        .all(|ch| ch.is_uppercase() || ch.is_ascii_digit() || ch == '_');
                if all_caps {
                    Scope::Constant
                } else {
                    Scope::Type
                }
            } else if after_dot {
                Scope::Property
            } else {
                Scope::Variable
            };
            c.emit(start, scope);
            prev_word = word;
            after_dot = false;
            continue;
        } else {
            after_dot = b == b'.' && c.at(1) != b'.';
            if !b.is_ascii_whitespace() {
                prev_word.clear();
            }
            c.other();
            continue;
        }
        prev_word.clear();
        after_dot = false;
    }
}

/// `r"`, `r#"`, `br##"` … returns (prefix length incl. quote, hash count).
fn raw_string_prefix(rest: &str) -> Option<(usize, usize)> {
    let after_b = rest.strip_prefix('b').unwrap_or(rest);
    let after_r = after_b.strip_prefix('r')?;
    let hashes = after_r.bytes().take_while(|b| *b == b'#').count();
    if after_r.as_bytes().get(hashes) != Some(&b'"') {
        return None;
    }
    Some((rest.len() - after_r.len() + hashes + 1, hashes))
}

/// Length of a char literal like `'a'`, `'\n'`, `'\u{1F600}'`, or None for a lifetime.
fn char_literal_len(rest: &str) -> Option<usize> {
    let body = rest.strip_prefix('\'')?;
    if let Some(esc) = body.strip_prefix('\\') {
        let escaped = esc.chars().next()?;
        let tail = &esc[escaped.len_utf8()..];
        let close = tail.char_indices().take(12).find(|(_, ch)| *ch == '\'')?.0;
        return Some(2 + escaped.len_utf8() + close + 1);
    }
    let ch = body.chars().next()?;
    (body[ch.len_utf8()..].starts_with('\'') && ch != '\'').then(|| 1 + ch.len_utf8() + 1)
}

fn json(c: &mut Cur) {
    while !c.done() {
        let start = c.i;
        let b = c.at(0);
        if b == b'"' {
            c.quoted(b'"', Some(b'\\'), true);
            let scope = if c.next_nonspace() == b':' {
                Scope::Property
            } else {
                Scope::String
            };
            c.emit(start, scope);
        } else if c.starts("//") {
            c.skip_line();
            c.emit(start, Scope::Comment);
        } else if c.starts("/*") {
            c.until("*/");
            c.emit(start, Scope::Comment);
        } else if b.is_ascii_digit() || (b == b'-' && c.at(1).is_ascii_digit()) {
            c.i += 1;
            c.number(start);
        } else if c.ch().is_ascii_alphabetic() {
            let word = c.ident();
            let scope = if matches!(word, "true" | "false" | "null") {
                Scope::Constant
            } else {
                Scope::Text
            };
            c.emit(start, scope);
        } else {
            c.other();
        }
    }
}

fn is_toml_bare(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_' || ch == '-'
}

fn toml(c: &mut Cur) {
    let mut line_start = true;
    while !c.done() {
        let start = c.i;
        toml_token(c, line_start);
        let consumed = &c.s[start..c.i];
        line_start = if consumed.trim().is_empty() {
            line_start || consumed.contains('\n')
        } else {
            false
        };
    }
}

fn toml_token(c: &mut Cur, line_start: bool) {
    let start = c.i;
    let b = c.at(0);
    {
        if b == b'#' {
            c.skip_line();
            c.emit(start, Scope::Comment);
        } else if b == b'[' && line_start {
            c.eat_while(|ch| ch != ']' && ch != '\n' && ch != '#');
            c.eat_while(|ch| ch == ']');
            c.emit(start, Scope::Heading);
        } else if c.starts("\"\"\"") || c.starts("'''") {
            let quote = &c.s[c.i..c.i + 3];
            c.i += 3;
            c.until(quote);
            c.emit(start, Scope::String);
        } else if b == b'"' || b == b'\'' {
            let escape = (b == b'"').then_some(b'\\');
            c.quoted(b, escape, true);
            let scope = if c.next_nonspace() == b'=' || c.next_nonspace() == b'.' {
                Scope::Property
            } else {
                Scope::String
            };
            c.emit(start, scope);
        } else if is_toml_bare(c.ch()) || ((b == b'+' || b == b'-') && c.at(1).is_ascii_digit()) {
            c.i += 1;
            c.eat_while(|ch| is_toml_bare(ch) || ch == ':' || ch == '.' || ch == '+');
            let word = &c.s[start..c.i];
            let next = c.next_nonspace();
            let scope = if (next == b'=' && !c.rest().trim_start().starts_with("=="))
                || (next == b'.' && !word.starts_with(|ch: char| ch.is_ascii_digit()))
            {
                // Re-scan so a dotted key's dots stay operators.
                c.i = start;
                c.eat_while(is_toml_bare);
                Scope::Property
            } else if matches!(
                word,
                "true" | "false" | "inf" | "nan" | "+inf" | "-inf" | "+nan" | "-nan"
            ) {
                Scope::Constant
            } else if word.starts_with(|ch: char| ch.is_ascii_digit() || ch == '+' || ch == '-') {
                Scope::Number
            } else {
                Scope::Text
            };
            c.emit(start, scope);
        } else {
            c.other();
        }
    }
}

const SH_KEYWORDS: &[&str] = &[
    "if", "then", "else", "elif", "fi", "for", "while", "until", "do", "done", "case", "esac",
    "in", "function", "return", "local", "export", "readonly", "select", "time", "!",
];
const SH_CMD_NEXT: &[&str] = &[
    "if", "then", "else", "elif", "while", "until", "do", "!", "time",
];

const PS_KEYWORDS: &[&str] = &[
    "begin",
    "break",
    "catch",
    "class",
    "continue",
    "data",
    "do",
    "dynamicparam",
    "else",
    "elseif",
    "end",
    "enum",
    "exit",
    "filter",
    "finally",
    "for",
    "foreach",
    "function",
    "if",
    "in",
    "param",
    "process",
    "return",
    "switch",
    "throw",
    "trap",
    "try",
    "until",
    "using",
    "while",
];
const PS_OPERATORS: &[&str] = &[
    "eq",
    "ne",
    "gt",
    "ge",
    "lt",
    "le",
    "like",
    "notlike",
    "match",
    "notmatch",
    "contains",
    "notcontains",
    "in",
    "notin",
    "replace",
    "and",
    "or",
    "not",
    "xor",
    "is",
    "isnot",
    "as",
    "split",
    "join",
    "f",
    "band",
    "bor",
    "bxor",
    "bnot",
    "ceq",
    "cne",
    "ieq",
    "ine",
    "clike",
    "ilike",
    "cmatch",
    "imatch",
];

fn is_word_char(ch: char, ps: bool) -> bool {
    !(ch.is_whitespace()
        || matches!(
            ch,
            ';' | '|' | '&' | '(' | ')' | '<' | '>' | '"' | '\'' | '$' | '`' | '{' | '}'
        )
        || (ps && matches!(ch, ',' | '[' | ']' | '=' | '.')))
}

/// POSIX shell and PowerShell share one lexer; `ps` switches the differences.
fn shell(c: &mut Cur, ps: bool) {
    let mut cmd_pos = true;
    let mut define_fn = false;
    while !c.done() {
        let start = c.i;
        let b = c.at(0);
        let word_start = start == 0
            || c.b[start - 1].is_ascii_whitespace()
            || matches!(c.b[start - 1], b';' | b'|' | b'&' | b'(');
        if ps && c.starts("<#") {
            c.until("#>");
            c.emit(start, Scope::Comment);
        } else if b == b'#' && word_start {
            c.skip_line();
            c.emit(start, Scope::Comment);
        } else if b == b'\n' {
            c.i += 1;
            c.emit(start, Scope::Text);
            cmd_pos = true;
        } else if b == b'\'' {
            c.quoted(b'\'', None, false);
            c.emit(start, Scope::String);
            cmd_pos = false;
        } else if b == b'"' {
            c.quoted(b'"', Some(if ps { b'`' } else { b'\\' }), false);
            c.emit(start, Scope::String);
            cmd_pos = false;
        } else if b == b'$' && c.at(1) == b'(' {
            c.i += 2;
            c.emit(start, Scope::Operator);
            cmd_pos = true;
        } else if b == b'$' && c.at(1) == b'{' {
            c.i += 2;
            c.eat_while(|ch| ch != '}' && ch != '\n');
            if c.at(0) == b'}' {
                c.i += 1;
            }
            c.emit(start, Scope::Variable);
        } else if b == b'$' {
            c.i += 1;
            if c.at(0).is_ascii_digit()
                || matches!(
                    c.at(0),
                    b'?' | b'@' | b'#' | b'*' | b'!' | b'-' | b'$' | b'_'
                ) && !is_ident(c.ch())
            {
                c.i += 1;
            } else {
                c.eat_while(|ch| is_ident(ch) || (ps && ch == ':'));
            }
            c.emit(start, Scope::Variable);
            cmd_pos = false;
        } else if (b == b'\\' && !ps) || (b == b'`' && ps) {
            c.i += 1;
            if !c.done() {
                c.bump();
            }
            c.emit(start, Scope::Text);
        } else if ps && b == b'[' && c.at(1).is_ascii_alphabetic() {
            c.i += 1;
            c.emit(start, Scope::Operator);
            let t = c.i;
            c.eat_while(|ch| is_ident(ch) || ch == '.');
            if c.at(0) == b']' {
                c.emit(t, Scope::Type);
            } else {
                c.emit(t, Scope::Text);
            }
        } else if ps && b == b'.' && is_ident_start(c.b.get(c.i + 1).map_or('\0', |b| *b as char)) {
            c.i += 1;
            c.emit(start, Scope::Operator);
            let t = c.i;
            c.ident();
            let scope = if c.at(0) == b'(' {
                Scope::Function
            } else {
                Scope::Property
            };
            c.emit(t, scope);
        } else if is_word_char(c.ch(), ps) {
            c.eat_while(|ch| is_word_char(ch, ps));
            let word = &c.s[start..c.i];
            let lower = word.to_ascii_lowercase();
            let keyword = if ps {
                PS_KEYWORDS.contains(&lower.as_str())
            } else {
                SH_KEYWORDS.contains(&word)
            };
            let scope = if define_fn {
                define_fn = false;
                Scope::Function
            } else if keyword {
                define_fn = lower == "function" || (ps && lower == "filter");
                cmd_pos = if ps {
                    true
                } else {
                    SH_CMD_NEXT.contains(&word)
                };
                Scope::Keyword
            } else if !ps
                && word
                    .find('=')
                    .is_some_and(|n| n > 0 && word[..n].chars().all(is_ident))
            {
                // VAR=value prefix: colour the name, keep the command position.
                let n = word.find('=').unwrap_or(0);
                c.i = start + n;
                c.emit(start, Scope::Variable);
                c.i = start + n + 1;
                c.emit(start + n, Scope::Operator);
                let v = c.i;
                match c.at(0) {
                    q @ (b'"' | b'\'') => c.quoted(q, (q == b'"').then_some(b'\\'), false),
                    _ => c.eat_while(|ch| is_word_char(ch, ps)),
                }
                c.emit(v, Scope::String);
                continue;
            } else if word.starts_with('-')
                && word.len() > 1
                && !word[1..].starts_with(|ch: char| ch.is_ascii_digit())
            {
                let name = word.trim_start_matches('-').to_ascii_lowercase();
                if ps && PS_OPERATORS.contains(&name.as_str()) {
                    Scope::Keyword
                } else {
                    Scope::Property
                }
            } else if word.starts_with(|ch: char| ch.is_ascii_digit())
                && word
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'_')
            {
                Scope::Number
            } else if cmd_pos {
                Scope::Function
            } else {
                Scope::Text
            };
            if scope != Scope::Keyword {
                cmd_pos = false;
            }
            c.emit(start, scope);
        } else {
            let ch = c.at(0);
            if matches!(ch, b';' | b'|' | b'&' | b'(' | b'{' | b'`') || (ps && ch == b'=') {
                cmd_pos = true;
            }
            c.other();
        }
    }
}

fn markdown(c: &mut Cur) {
    while !c.done() {
        let line_start = c.i == 0 || c.b[c.i - 1] == b'\n';
        if line_start && markdown_block(c) {
            continue;
        }
        markdown_inline(c);
    }
}

/// Handles block-level syntax at a line start. Returns true if it consumed input.
fn markdown_block(c: &mut Cur) -> bool {
    let start = c.i;
    let line_end = c.rest().find('\n').map_or(c.b.len(), |n| c.i + n);
    let line = &c.s[start..line_end];
    let indent = line.len() - line.trim_start_matches(' ').len();
    if indent > 3 {
        return false;
    }
    let body = &line[indent..];
    for fence in ["```", "~~~"] {
        if let Some(info) = body.strip_prefix(fence) {
            let lang = Language::from_name(
                info.trim_start_matches(fence.as_bytes()[0] as char)
                    .split_whitespace()
                    .next()
                    .unwrap_or(""),
            );
            c.i = (line_end + 1).min(c.b.len());
            c.emit(start, Scope::Comment);
            let code_start = c.i;
            let mut close = None;
            let mut pos = code_start;
            while pos < c.b.len() {
                let end = c.s[pos..].find('\n').map_or(c.b.len(), |n| pos + n);
                if c.s[pos..end].trim_start().starts_with(fence) {
                    close = Some((pos, end));
                    break;
                }
                pos = (end + 1).min(c.b.len());
                if end == c.b.len() {
                    break;
                }
            }
            let code_end = close.map_or(c.b.len(), |(p, _)| p);
            match lang {
                Some(lang) => run(lang, &c.s[code_start..code_end], c.base + code_start, c.out),
                None => c
                    .out
                    .push(c.base + code_start, c.base + code_end, Scope::String),
            }
            c.i = code_end;
            if let Some((_, end)) = close {
                c.i = end;
                c.emit(code_end, Scope::Comment);
            }
            return true;
        }
    }
    let hashes = body.bytes().take_while(|b| *b == b'#').count();
    if (1..=6).contains(&hashes)
        && body[hashes..]
            .chars()
            .next()
            .is_none_or(char::is_whitespace)
    {
        c.i = line_end;
        c.emit(start, Scope::Heading);
        return true;
    }
    if body.starts_with('>') {
        c.i = line_end;
        c.emit(start, Scope::Comment);
        return true;
    }
    let trimmed: String = body.chars().filter(|ch| !ch.is_whitespace()).collect();
    if trimmed.len() >= 3
        && ["-", "*", "_"]
            .iter()
            .any(|m| trimmed.chars().all(|ch| ch.to_string() == *m))
    {
        c.i = line_end;
        c.emit(start, Scope::Operator);
        return true;
    }
    let marker = if body.starts_with("- ") || body.starts_with("* ") || body.starts_with("+ ") {
        Some(2)
    } else {
        let digits = body.bytes().take_while(u8::is_ascii_digit).count();
        (digits > 0 && digits < 10 && body[digits..].starts_with(". ")).then_some(digits + 2)
    };
    if let Some(len) = marker {
        c.i = start + indent;
        c.emit(start, Scope::Text);
        c.i += len;
        c.emit(start + indent, Scope::Operator);
        return true;
    }
    false
}

/// Inline Markdown up to and including the end of the current line.
///
/// A failed search for a closing marker also fails from every later position
/// on the line, so failures are remembered to keep long lines linear.
fn markdown_inline(c: &mut Cur) {
    let line_end = c.rest().find('\n').map_or(c.b.len(), |n| c.i + n);
    let mut no_link = false;
    let mut no_pair = [false; 4]; // "**", "__", "*", "_"
    let mut no_ticks: Vec<usize> = Vec::new();
    while c.i < line_end {
        let start = c.i;
        let line = &c.s[start..line_end];
        if line.starts_with("<!--") {
            c.until("-->");
            c.emit(start, Scope::Comment);
            return;
        }
        if line.starts_with('`') {
            let ticks = line.bytes().take_while(|b| *b == b'`').count();
            if !no_ticks.contains(&ticks) {
                match line[ticks..].find(&line[..ticks]) {
                    Some(n) => {
                        c.i += ticks + n + ticks;
                        c.emit(start, Scope::String);
                        continue;
                    }
                    None => no_ticks.push(ticks),
                }
            }
            c.i += ticks;
            c.emit(start, Scope::Text);
            continue;
        }
        if !no_link
            && (line.starts_with('[') || line.starts_with("![") || line.starts_with("<http"))
        {
            match link_len(line) {
                Some(len) => {
                    c.i += len;
                    c.emit(start, Scope::Link);
                    continue;
                }
                None => no_link = line.starts_with('[') || line.starts_with("!["),
            }
        }
        for (k, marker) in ["**", "__", "*", "_"].iter().enumerate() {
            if no_pair[k] || !line.starts_with(marker) {
                continue;
            }
            let inner = &line[marker.len()..];
            if inner.is_empty()
                || inner.starts_with(char::is_whitespace)
                || inner.starts_with(marker)
            {
                continue;
            }
            match inner.find(marker) {
                Some(n) => {
                    c.i += marker.len() * 2 + n;
                    break;
                }
                None => no_pair[k] = true,
            }
        }
        if c.i > start {
            c.emit(start, Scope::Keyword);
            continue;
        }
        c.bump();
        c.emit(start, Scope::Text);
    }
    if c.i < c.b.len() {
        let start = c.i;
        c.i += 1;
        c.emit(start, Scope::Text);
    }
}

/// `[text](url)`, `![alt](url)` or `<https://…>` at the start of `line`.
fn link_len(line: &str) -> Option<usize> {
    if line.starts_with("<http://") || line.starts_with("<https://") {
        return line.find('>').map(|n| n + 1);
    }
    let after_bang = usize::from(line.starts_with('!'));
    let text = line[after_bang..].strip_prefix('[')?;
    let close = text.find("](")?;
    let url = &text[close + 2..];
    let end = url.find(')')?;
    Some(after_bang + 1 + close + 2 + end + 1)
}
