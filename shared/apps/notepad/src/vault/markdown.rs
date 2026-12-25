//! Markdown live-preview model: a headless block and inline parser that
//! produces styled spans a front-end can paint. Headings, lists, tasks,
//! fenced code blocks (highlighted through the shared `syntax-highlight`
//! crate with dark/light syntax colours), tables, wikilinks and tags are
//! supported. This is a documented subset, not a CommonMark implementation.

use super::frontmatter::parse_frontmatter;
use crate::highlight::{highlight_colored, ColoredSpan, Highlighter};
use crate::theme::Theme;
use std::collections::BTreeMap;

/// Inline text style.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Style {
    Text,
    Bold,
    Italic,
    BoldItalic,
    Code,
    /// Wikilink; the string is the link target.
    Link(String),
    /// `#tag`; the string is the tag without `#`.
    Tag(String),
}

/// A styled inline run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    pub text: String,
    pub style: Style,
}

/// A list item, optionally a task (`- [ ]` / `- [x]`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListItem {
    pub task: Option<bool>,
    pub spans: Vec<Span>,
}

/// A parsed Markdown block.
#[derive(Debug, Clone, PartialEq)]
pub enum Block {
    FrontMatter {
        properties: BTreeMap<String, String>,
    },
    Heading {
        level: usize,
        spans: Vec<Span>,
    },
    Paragraph {
        spans: Vec<Span>,
    },
    List {
        ordered: bool,
        items: Vec<ListItem>,
    },
    Code {
        lang: Option<String>,
        /// Raw code text.
        text: String,
        /// Highlighted lines with syntax colours for the theme.
        lines: Vec<Vec<ColoredSpan>>,
    },
    Table {
        headers: Vec<Vec<Span>>,
        rows: Vec<Vec<Vec<Span>>>,
    },
    ThematicBreak,
}

/// Parse Markdown into blocks. Code fences are highlighted with `theme`.
pub fn parse_markdown(text: &str, theme: &Theme) -> Vec<Block> {
    let (frontmatter, body_offset) = match parse_frontmatter(text) {
        Some((fm, offset)) => (Some(fm), offset),
        None => (None, 0),
    };
    let body = &text[body_offset..];
    let lines: Vec<&str> = body.lines().collect();
    let mut blocks = Vec::new();
    if let Some(fm) = frontmatter {
        blocks.push(Block::FrontMatter {
            properties: fm.properties,
        });
    }
    let mut i = 0usize;
    let mut paragraph: Vec<Span> = Vec::new();

    fn flush_paragraph(paragraph: &mut Vec<Span>, blocks: &mut Vec<Block>) {
        if !paragraph.is_empty() {
            blocks.push(Block::Paragraph {
                spans: std::mem::take(paragraph),
            });
        }
    }

    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim();
        // Fenced code block.
        if let Some(fence) = trimmed.strip_prefix("```") {
            flush_paragraph(&mut paragraph, &mut blocks);
            let lang = fence.trim();
            let lang = if lang.is_empty() {
                None
            } else {
                Some(lang.to_string())
            };
            let mut code_lines: Vec<&str> = Vec::new();
            i += 1;
            while i < lines.len() && !lines[i].trim_start().starts_with("```") {
                code_lines.push(lines[i]);
                i += 1;
            }
            i += 1; // skip closing fence (or run to EOF)
            let code_text = code_lines.join("\n");
            let highlighter = lang
                .as_deref()
                .map(Highlighter::for_name)
                .unwrap_or(Highlighter::Plain);
            let highlighted = code_lines
                .iter()
                .map(|l| highlight_colored(&highlighter, l, theme))
                .collect();
            blocks.push(Block::Code {
                lang,
                text: code_text,
                lines: highlighted,
            });
            continue;
        }
        // Heading.
        if let Some((level, rest)) = parse_heading(line) {
            flush_paragraph(&mut paragraph, &mut blocks);
            blocks.push(Block::Heading {
                level,
                spans: parse_inline(rest),
            });
            i += 1;
            continue;
        }
        // Thematic break.
        if is_thematic_break(trimmed) {
            flush_paragraph(&mut paragraph, &mut blocks);
            blocks.push(Block::ThematicBreak);
            i += 1;
            continue;
        }
        // Table: current line has pipes and the next line is a separator.
        if trimmed.contains('|') && i + 1 < lines.len() && is_table_separator(lines[i + 1].trim()) {
            flush_paragraph(&mut paragraph, &mut blocks);
            let headers = parse_table_row(line);
            i += 2; // skip header and separator
            let mut rows = Vec::new();
            while i < lines.len() && lines[i].trim().contains('|') && !lines[i].trim().is_empty() {
                rows.push(parse_table_row(lines[i]));
                i += 1;
            }
            blocks.push(Block::Table { headers, rows });
            continue;
        }
        // List (including tasks).
        if let Some((ordered, content)) = parse_list_marker(line) {
            flush_paragraph(&mut paragraph, &mut blocks);
            let mut items = Vec::new();
            while i < lines.len() {
                match parse_list_marker(lines[i]) {
                    Some((item_ordered, item_content)) if item_ordered == ordered => {
                        let (task, rest) = parse_task(item_content);
                        items.push(ListItem {
                            task,
                            spans: parse_inline(rest),
                        });
                        i += 1;
                    }
                    _ => break,
                }
            }
            blocks.push(Block::List { ordered, items });
            let _ = content;
            continue;
        }
        // Blank line ends a paragraph.
        if trimmed.is_empty() {
            flush_paragraph(&mut paragraph, &mut blocks);
            i += 1;
            continue;
        }
        // Plain line: extend the paragraph.
        if !paragraph.is_empty() {
            paragraph.push(Span {
                text: "\n".to_string(),
                style: Style::Text,
            });
        }
        paragraph.extend(parse_inline(line));
        i += 1;
    }
    flush_paragraph(&mut paragraph, &mut blocks);
    blocks
}

fn parse_heading(line: &str) -> Option<(usize, &str)> {
    let trimmed = line.trim_start();
    let hashes = trimmed.chars().take_while(|&c| c == '#').count();
    if hashes == 0 || hashes > 6 {
        return None;
    }
    let rest = trimmed[hashes..].trim_start();
    if rest.is_empty() && hashes == trimmed.len() {
        return None;
    }
    Some((hashes, rest))
}

fn is_thematic_break(trimmed: &str) -> bool {
    let mut chars = trimmed.chars().filter(|c| !c.is_whitespace());
    let Some(first) = chars.next() else {
        return false;
    };
    if !matches!(first, '-' | '*' | '_') {
        return false;
    }
    let count = 1 + chars.filter(|&c| c == first).count();
    count >= 3 && trimmed.chars().all(|c| c == first || c.is_whitespace())
}

fn is_table_separator(trimmed: &str) -> bool {
    if !trimmed.contains('-') {
        return false;
    }
    trimmed
        .chars()
        .all(|c| matches!(c, '|' | '-' | ':' | ' ' | '\t'))
}

fn parse_table_row(line: &str) -> Vec<Vec<Span>> {
    let trimmed = line.trim();
    let trimmed = trimmed.strip_prefix('|').unwrap_or(trimmed);
    let trimmed = trimmed.strip_suffix('|').unwrap_or(trimmed);
    trimmed
        .split('|')
        .map(|cell| parse_inline(cell.trim()))
        .collect()
}

fn parse_list_marker(line: &str) -> Option<(bool, &str)> {
    let trimmed = line.trim_start();
    for marker in ["- ", "* ", "+ "] {
        if let Some(rest) = trimmed.strip_prefix(marker) {
            return Some((false, rest));
        }
    }
    let digits = trimmed.chars().take_while(|c| c.is_ascii_digit()).count();
    if digits > 0 {
        let rest = &trimmed[digits..];
        if let Some(rest) = rest.strip_prefix(". ") {
            return Some((true, rest));
        }
    }
    None
}

fn parse_task(content: &str) -> (Option<bool>, &str) {
    // "[/]" is a task someone is busy with, see `board`.
    if let Some(rest) = content
        .strip_prefix("[ ] ")
        .or_else(|| content.strip_prefix("[/] "))
    {
        (Some(false), rest)
    } else if let Some(rest) = content
        .strip_prefix("[x] ")
        .or_else(|| content.strip_prefix("[X] "))
    {
        (Some(true), rest)
    } else {
        (None, content)
    }
}

/// Every unticked checkbox with its line number, counted from 1. Checkboxes in
/// code blocks are examples, not tasks.
pub fn open_tasks(text: &str) -> Vec<(usize, String)> {
    let mut tasks = Vec::new();
    let mut in_code = false;
    for (index, line) in text.lines().enumerate() {
        // Tasks may sit in a quote or callout.
        let line = line.trim_start_matches(|c: char| c == '>' || c.is_whitespace());
        if line.starts_with("```") || line.starts_with("~~~") {
            in_code = !in_code;
        } else if !in_code {
            if let Some((_, content)) = parse_list_marker(line) {
                if let (Some(false), task) = parse_task(content) {
                    if !task.trim().is_empty() {
                        tasks.push((index + 1, task.trim().to_string()));
                    }
                }
            }
        }
    }
    tasks
}

/// Parse inline markup: `` `code` ``, `**bold**`, `*italic*`, `_italic_`,
/// `[[wikilinks]]` and `#tags`.
pub fn parse_inline(text: &str) -> Vec<Span> {
    let mut spans = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0usize;
    let mut plain_start = 0usize;

    fn push_plain(spans: &mut Vec<Span>, text: &str, start: usize, end: usize) {
        if end > start {
            spans.push(Span {
                text: text[start..end].to_string(),
                style: Style::Text,
            });
        }
    }

    while i < bytes.len() {
        // Inline code.
        if bytes[i] == b'`' {
            if let Some(end) = text[i + 1..].find('`') {
                let end = i + 1 + end;
                push_plain(&mut spans, text, plain_start, i);
                spans.push(Span {
                    text: text[i + 1..end].to_string(),
                    style: Style::Code,
                });
                i = end + 1;
                plain_start = i;
                continue;
            }
        }
        // Bold / bold-italic.
        if text[i..].starts_with("**") {
            if let Some(end) = text[i + 2..].find("**") {
                let end = i + 2 + end;
                push_plain(&mut spans, text, plain_start, i);
                let inner = &text[i + 2..end];
                let style = if inner.starts_with('*') && inner.ends_with('*') && inner.len() > 2 {
                    Style::BoldItalic
                } else {
                    Style::Bold
                };
                spans.push(Span {
                    text: inner.trim_matches('*').to_string(),
                    style,
                });
                i = end + 2;
                plain_start = i;
                continue;
            }
        }
        // Italic.
        if bytes[i] == b'*' || bytes[i] == b'_' {
            let marker = bytes[i];
            if i + 1 < bytes.len() && bytes[i + 1] != marker {
                if let Some(rel_end) = text[i + 1..].find(marker as char) {
                    let end = i + 1 + rel_end;
                    if end > i + 1 {
                        push_plain(&mut spans, text, plain_start, i);
                        spans.push(Span {
                            text: text[i + 1..end].to_string(),
                            style: Style::Italic,
                        });
                        i = end + 1;
                        plain_start = i;
                        continue;
                    }
                }
            }
        }
        // Wikilink.
        if text[i..].starts_with("[[") {
            if let Some(end) = text[i + 2..].find("]]") {
                let end = i + 2 + end;
                let inner = &text[i + 2..end];
                let (target, label) = match inner.find('|') {
                    Some(p) => (&inner[..p], &inner[p + 1..]),
                    None => (inner, inner),
                };
                push_plain(&mut spans, text, plain_start, i);
                spans.push(Span {
                    text: label.to_string(),
                    style: Style::Link(target.to_string()),
                });
                i = end + 2;
                plain_start = i;
                continue;
            }
        }
        // Tag.
        if bytes[i] == b'#' {
            let prev_ok = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
            if prev_ok {
                let start = i + 1;
                let mut end = start;
                while end < bytes.len()
                    && (bytes[end].is_ascii_alphanumeric()
                        || matches!(bytes[end], b'-' | b'_' | b'/'))
                {
                    end += 1;
                }
                if end > start {
                    push_plain(&mut spans, text, plain_start, i);
                    spans.push(Span {
                        text: text[start..end].to_string(),
                        style: Style::Tag(text[start..end].to_string()),
                    });
                    i = end;
                    plain_start = i;
                    continue;
                }
            }
        }
        i += 1;
    }
    push_plain(&mut spans, text, plain_start, text.len());
    spans
}
