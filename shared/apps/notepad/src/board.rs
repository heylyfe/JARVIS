//! A Markdown note as a board with Todo, Doing and Done.
//!
//! The note stays the only place where tasks live. A card is a list item with
//! everything indented under it. Headings such as `## Doing` are the columns;
//! without them the box decides: `[ ]`, `[/]` or `[x]`. Moving a card changes
//! only its own lines, and adds a heading when that column has none yet.
//!
//! Works on plain text, so it is tested without a window.

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Column {
    Todo,
    Doing,
    Done,
}

impl Column {
    pub const ALL: [Self; 3] = [Self::Todo, Self::Doing, Self::Done];

    pub fn title(self) -> &'static str {
        match self {
            Self::Todo => "Todo",
            Self::Doing => "Doing",
            Self::Done => "Done",
        }
    }

    /// The column a heading names, such as "In progress (2)".
    fn named(heading: &str) -> Option<Self> {
        let words = heading
            .split(|c: char| !c.is_alphabetic())
            .filter(|word| !word.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase();
        match words.as_str() {
            "todo" | "to do" | "backlog" | "next" | "up next" | "open" => Some(Self::Todo),
            "doing" | "in progress" | "now" | "wip" | "started" => Some(Self::Doing),
            "done" | "finished" | "complete" | "completed" => Some(Self::Done),
            _ => None,
        }
    }

    fn mark(self) -> char {
        match self {
            Self::Todo => ' ',
            Self::Doing => '/',
            Self::Done => 'x',
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Card {
    pub column: Column,
    pub text: String,
    /// Boxes ticked under this card, and all of them.
    pub steps: (usize, usize),
    /// Its first line, counted from 1.
    pub line: usize,
    /// The line after its last one.
    end: usize,
    section: Option<usize>,
}

/// A heading that is a column, with the lines its own cards can be on.
struct Section {
    column: Column,
    level: usize,
    heading: usize,
    /// The heading above it, so "Phase 2" keeps its own columns.
    parent: Option<usize>,
    end: usize,
}

struct Board {
    cards: Vec<Card>,
    sections: Vec<Section>,
}

pub fn cards(text: &str) -> Vec<Card> {
    read(&lines(text)).cards
}

/// The note after `card` moved to the end of a column. `None` when the card is
/// no longer there.
pub fn moved(text: &str, card: &Card, to: Column) -> Option<String> {
    let mut lines = lines(text);
    let board = read(&lines);
    if !board.cards.contains(card) {
        return None;
    }
    if card.column == to {
        return Some(text.to_string());
    }
    let first = card.line - 1;
    let mark = if board.sections.is_empty() || to == Column::Done {
        to.mark()
    } else {
        ' '
    };
    lines[first] = marked(&lines[first], mark);
    let home = card.section.map(|index| &board.sections[index]);
    let stays = home.is_some_and(|home| home.column == to);
    if board.sections.is_empty() || stays {
        return Some(finish(text, lines));
    }
    let parent = home.and_then(|home| home.parent);
    let indent = indent_of(&lines[first]);
    let block: Vec<String> = lines[first..card.end]
        .iter()
        .map(|line| line[indent_of(line).min(indent)..].to_string())
        .collect();
    let (at, block) = place(&lines, &board.sections, to, parent, block);
    if at >= card.end {
        lines.splice(at..at, block);
        lines.drain(first..card.end);
    } else {
        lines.drain(first..card.end);
        lines.splice(at..at, block);
    }
    Some(finish(text, lines))
}

/// The note with a new card at the end of Todo.
pub fn added(text: &str, card: &str) -> String {
    let mut lines = lines(text);
    let board = read(&lines);
    let words = card.split_whitespace().collect::<Vec<_>>().join(" ");
    let block = vec![format!("- [ ] {words}")];
    let (at, block) = match board.cards.last() {
        // Boxes only: the new one goes under the last one, at the same depth.
        Some(last) if board.sections.is_empty() => {
            let above = &lines[last.line - 1];
            let indent = &above[..indent_of(above)];
            (last.end, vec![format!("{indent}{}", block[0])])
        }
        _ => place(&lines, &board.sections, Column::Todo, None, block),
    };
    lines.splice(at..at, block);
    finish(text, lines)
}

/// Where a block goes in a column, and the block with the empty lines and the
/// heading it needs there.
fn place(
    lines: &[String],
    sections: &[Section],
    to: Column,
    parent: Option<usize>,
    mut block: Vec<String>,
) -> (usize, Vec<String>) {
    let blank = |index: usize| lines.get(index).is_none_or(|line| line.trim().is_empty());
    let wanted = |section: &&Section| section.column == to;
    let near = |section: &&Section| section.parent == parent;
    let target = sections
        .iter()
        .filter(near)
        .find(wanted)
        .or_else(|| sections.iter().find(wanted));
    if let Some(target) = target {
        let last = (target.heading..target.end)
            .rev()
            .find(|line| !blank(*line));
        let last = last.unwrap_or(target.heading);
        let mut at = last + 1;
        if last == target.heading {
            if at < target.end && blank(at) {
                at += 1;
            } else {
                block.insert(0, String::new());
            }
        }
        if !blank(at) && !is_item(&lines[at]) {
            block.push(String::new());
        }
        return (at, block);
    }
    // No such column yet: it goes before the next one, or after the last.
    let mut nearby: Vec<&Section> = sections.iter().filter(near).collect();
    if nearby.is_empty() {
        nearby = sections.iter().collect();
    }
    let at = nearby
        .iter()
        .find(|section| section.column > to)
        .map(|section| section.heading)
        .or_else(|| nearby.last().map(|section| section.end))
        .unwrap_or(lines.len());
    let level = nearby.first().map_or(2, |section| section.level);
    let mut new = vec![format!("{} {}", "#".repeat(level), to.title())];
    if at > 0 && !blank(at - 1) {
        new.insert(0, String::new());
    }
    new.push(String::new());
    new.append(&mut block);
    if at < lines.len() {
        new.push(String::new());
    }
    (at, new)
}

/// Lines without their endings; a last empty line is not one.
fn lines(text: &str) -> Vec<String> {
    text.lines().map(str::to_string).collect()
}

/// Puts the lines together with the note's own line endings.
fn finish(before: &str, lines: Vec<String>) -> String {
    // Lines that were there keep their own ending, also in a mixed note.
    let mut endings: std::collections::HashMap<&str, Vec<&str>> = Default::default();
    for line in before.split_inclusive('\n') {
        let words = line.trim_end_matches('\n');
        let words = words.strip_suffix('\r').unwrap_or(words);
        let ending = &line[words.len()..];
        if !ending.is_empty() {
            endings.entry(words).or_default().push(ending);
        }
    }
    let usual = if before.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let count = lines.len();
    let mut text = String::with_capacity(before.len() + 64);
    for (index, line) in lines.iter().enumerate() {
        text.push_str(line);
        if index + 1 < count || before.is_empty() || before.ends_with('\n') {
            let known = endings.get_mut(line.as_str()).filter(|all| !all.is_empty());
            text.push_str(known.map_or(usual, |all| all.remove(0)));
        }
    }
    text
}

fn read(lines: &[String]) -> Board {
    let mut board = Board {
        cards: Vec::new(),
        sections: Vec::new(),
    };
    // The headings above this line, and which section they belong to.
    let mut above: Vec<(usize, usize, Option<usize>)> = Vec::new();
    let mut fence: Option<&str> = None;
    // Notes start with a block of settings between two "---".
    let mut index = match lines.first() {
        Some(first) if first.trim_end() == "---" => lines[1..]
            .iter()
            .position(|line| line.trim_end() == "---")
            .map_or(0, |end| end + 2),
        _ => 0,
    };
    while index < lines.len() {
        let line = lines[index].trim_start();
        if let Some(open) = fence {
            if line.starts_with(open) {
                fence = None;
            }
            index += 1;
            continue;
        }
        fence = ["```", "~~~"]
            .into_iter()
            .find(|mark| line.starts_with(mark));
        if let Some((level, words)) = heading(line) {
            for section in &mut board.sections {
                section.end = section.end.min(index.max(section.heading + 1));
            }
            above.retain(|(higher, _, _)| *higher < level);
            let inside = above.last().and_then(|(_, _, section)| *section);
            let section = Column::named(words).map(|column| {
                board.sections.push(Section {
                    column,
                    level,
                    heading: index,
                    parent: above.last().map(|(_, line, _)| *line),
                    end: lines.len(),
                });
                board.sections.len() - 1
            });
            above.push((level, index, section.or(inside)));
        } else if let Some(content) = item(line) {
            let section = above.last().and_then(|(_, _, section)| *section);
            let (mark, words) = split_mark(content);
            if (mark.is_some() || section.is_some()) && !words.trim().is_empty() {
                let end = block_end(lines, index);
                let under = section.map_or(Column::Todo, |at| board.sections[at].column);
                let steps = lines[index + 1..end]
                    .iter()
                    .filter_map(|line| split_mark(item(line)?).0);
                let steps = steps.fold((0, 0), |(done, all), mark| {
                    (done + usize::from(is_done(mark)), all + 1)
                });
                board.cards.push(Card {
                    column: match mark {
                        Some(mark) if is_done(mark) => Column::Done,
                        Some('/') if under == Column::Todo => Column::Doing,
                        _ => under,
                    },
                    text: words.trim().replace("**", "").replace('`', ""),
                    steps,
                    line: index + 1,
                    end,
                    section,
                });
                index = end;
                continue;
            }
        }
        index += 1;
    }
    board
}

/// The line after everything indented under this item.
fn block_end(lines: &[String], first: usize) -> usize {
    let indent = indent_of(&lines[first]);
    let mut end = first + 1;
    for (index, line) in lines.iter().enumerate().skip(first + 1) {
        if line.trim().is_empty() {
            continue;
        }
        if indent_of(line) <= indent {
            break;
        }
        end = index + 1;
    }
    end
}

fn heading(line: &str) -> Option<(usize, &str)> {
    let level = line.bytes().take_while(|byte| *byte == b'#').count();
    let words = line[level..].strip_prefix(' ')?;
    (1..=6).contains(&level).then_some((level, words))
}

fn is_item(line: &str) -> bool {
    item(line).is_some()
}

/// What follows the bullet or number of a list item.
fn item(line: &str) -> Option<&str> {
    let line = line.trim_start();
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    let rest = if digits > 0 {
        line[digits..].strip_prefix(['.', ')'])?
    } else {
        line.strip_prefix(['-', '*', '+'])?
    };
    rest.strip_prefix(' ')
}

/// The mark in the box of an item, and its words.
fn split_mark(content: &str) -> (Option<char>, &str) {
    for mark in [' ', '/', 'x', 'X'] {
        let words = content
            .strip_prefix('[')
            .and_then(|rest| rest.strip_prefix(mark))
            .and_then(|rest| rest.strip_prefix("] "));
        if let Some(words) = words {
            return (Some(mark), words);
        }
    }
    (None, content)
}

fn is_done(mark: char) -> bool {
    matches!(mark, 'x' | 'X')
}

/// The line with another mark in its box, when it has one.
fn marked(line: &str, mark: char) -> String {
    let Some(content) = item(line).filter(|content| split_mark(content).0.is_some()) else {
        return line.to_string();
    };
    let at = line.len() - content.len() + 1;
    format!("{}{mark}{}", &line[..at], &line[at + 1..])
}

fn indent_of(line: &str) -> usize {
    line.len() - line.trim_start_matches([' ', '\t']).len()
}
