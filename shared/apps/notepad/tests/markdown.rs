mod common;

use notepad::theme::Theme;
use notepad::vault::markdown::{parse_inline, parse_markdown, Block, Style};

#[test]
fn headings_and_paragraphs() {
    let blocks = parse_markdown(
        "# Title\n\nsome text\nmore text\n\n## Sub\n",
        &Theme::dark(),
    );
    assert!(matches!(&blocks[0], Block::Heading { level: 1, .. }));
    assert!(matches!(&blocks[1], Block::Paragraph { .. }));
    // Consecutive plain lines merge into one paragraph.
    match &blocks[1] {
        Block::Paragraph { spans } => {
            let text: String = spans.iter().map(|s| s.text.as_str()).collect();
            assert_eq!(text, "some text\nmore text");
        }
        _ => panic!("expected paragraph"),
    }
    assert!(matches!(&blocks[2], Block::Heading { level: 2, .. }));
}

#[test]
fn frontmatter_block() {
    let blocks = parse_markdown("---\ntitle: T\n---\n# H\n", &Theme::dark());
    match &blocks[0] {
        Block::FrontMatter { properties } => {
            assert_eq!(properties.get("title").map(|s| s.as_str()), Some("T"));
        }
        other => panic!("expected frontmatter, got {other:?}"),
    }
    assert!(matches!(&blocks[1], Block::Heading { level: 1, .. }));
}

#[test]
fn lists_and_tasks() {
    let blocks = parse_markdown(
        "- one\n- two\n\n1. first\n2. second\n\n- [ ] todo\n- [x] done\n",
        &Theme::dark(),
    );
    match &blocks[0] {
        Block::List { ordered, items } => {
            assert!(!ordered);
            assert_eq!(items.len(), 2);
            assert_eq!(items[0].task, None);
        }
        other => panic!("expected list, got {other:?}"),
    }
    match &blocks[1] {
        Block::List { ordered, items } => {
            assert!(ordered);
            assert_eq!(items.len(), 2);
        }
        other => panic!("expected ordered list, got {other:?}"),
    }
    match &blocks[2] {
        Block::List { items, .. } => {
            assert_eq!(items[0].task, Some(false));
            assert_eq!(items[1].task, Some(true));
        }
        other => panic!("expected task list, got {other:?}"),
    }
}

#[test]
fn code_blocks_are_highlighted_with_theme_colors() {
    let text = "```rust\nfn main() { let x = 42; } // note\n```\n";
    let dark_blocks = parse_markdown(text, &Theme::dark());
    let light_blocks = parse_markdown(text, &Theme::light());
    match &dark_blocks[0] {
        Block::Code { lang, text, lines } => {
            assert_eq!(lang.as_deref(), Some("rust"));
            assert!(text.contains("fn main"));
            assert_eq!(lines.len(), 1);
            assert!(lines[0].len() > 1, "expected multiple colored spans");
        }
        other => panic!("expected code block, got {other:?}"),
    }
    // Dark and light themes resolve different colors for the same scope.
    let dark_spans = match &dark_blocks[0] {
        Block::Code { lines, .. } => lines[0].clone(),
        _ => unreachable!(),
    };
    let light_spans = match &light_blocks[0] {
        Block::Code { lines, .. } => lines[0].clone(),
        _ => unreachable!(),
    };
    assert_eq!(dark_spans.len(), light_spans.len());
    assert_ne!(dark_spans[0].color, light_spans[0].color);
}

#[test]
fn plain_code_fence_uses_fast_path() {
    let blocks = parse_markdown("```\nplain <text>\n```\n", &Theme::dark());
    match &blocks[0] {
        Block::Code { lang, lines, .. } => {
            assert_eq!(lang, &None);
            assert_eq!(lines[0].len(), 1); // single plain span
        }
        other => panic!("expected code block, got {other:?}"),
    }
}

#[test]
fn tables_parse_headers_and_rows() {
    let text = "| Name | Value |\n| --- | --- |\n| a | 1 |\n| b | 2 |\n";
    let blocks = parse_markdown(text, &Theme::dark());
    match &blocks[0] {
        Block::Table { headers, rows } => {
            assert_eq!(headers.len(), 2);
            assert_eq!(rows.len(), 2);
            let header_text: String = headers[0].iter().map(|s| s.text.as_str()).collect();
            assert_eq!(header_text, "Name");
            let cell: String = rows[1][1].iter().map(|s| s.text.as_str()).collect();
            assert_eq!(cell, "2");
        }
        other => panic!("expected table, got {other:?}"),
    }
}

#[test]
fn thematic_break() {
    let blocks = parse_markdown("above\n\n---\n\nbelow\n", &Theme::dark());
    assert!(blocks.iter().any(|b| matches!(b, Block::ThematicBreak)));
}

#[test]
fn inline_styles() {
    let spans = parse_inline("plain **bold** *italic* `code` [[Target|label]] #tag");
    let styles: Vec<(&str, &Style)> = spans.iter().map(|s| (s.text.as_str(), &s.style)).collect();
    assert!(styles.contains(&("plain ", &Style::Text)));
    assert!(styles.contains(&("bold", &Style::Bold)));
    assert!(styles.contains(&("italic", &Style::Italic)));
    assert!(styles.contains(&("code", &Style::Code)));
    assert!(styles.contains(&("label", &Style::Link("Target".to_string()))));
    assert!(styles.contains(&("tag", &Style::Tag("tag".to_string()))));
}

#[test]
fn inline_wikilink_without_alias_shows_target() {
    let spans = parse_inline("see [[Target]] now");
    assert!(spans
        .iter()
        .any(|s| s.text == "Target" && s.style == Style::Link("Target".to_string())));
}

#[test]
fn inline_code_protects_markup_inside() {
    let spans = parse_inline("`**not bold**`");
    assert_eq!(spans.len(), 1);
    assert_eq!(spans[0].style, Style::Code);
    assert_eq!(spans[0].text, "**not bold**");
}

#[test]
fn markdown_in_code_fence_is_not_parsed_as_blocks() {
    let text = "```\n# not a heading\n- not a list\n```\n";
    let blocks = parse_markdown(text, &Theme::dark());
    assert_eq!(blocks.len(), 1);
    assert!(matches!(&blocks[0], Block::Code { .. }));
}
