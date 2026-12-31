//! Turns model output into words a person can hear or read.
//!
//! Small models sometimes leak chat-template or control markers such as
//! `<|im_end|>` or `</s>` into an answer. They are markup, not words.

const MAX_TAG_BYTES: usize = 128;
const THINK_OPEN: &str = concat!("<", "think>");
const THINK_CLOSE: &str = concat!("</", "think>");

/// True for a character that may sit inside a markup tag, never a space.
fn tag_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric()
        || matches!(
            ch,
            '/' | '_' | '-' | ':' | '|' | '!' | '?' | '=' | '.' | '"' | '\'' | '\\'
        )
}

fn tag_start(ch: char) -> bool {
    ch.is_ascii_alphabetic() || matches!(ch, '/' | '|' | '!' | '?')
}

/// The byte length of a complete `<...>` markup tag at the start of `text`.
fn tag_len(text: &str) -> Option<usize> {
    let rest = text.strip_prefix('<')?;
    let first = rest.chars().next()?;
    if !tag_start(first) {
        return None;
    }
    for (offset, ch) in rest.char_indices() {
        if offset > MAX_TAG_BYTES {
            return None;
        }
        if ch == '>' {
            return Some(1 + offset + ch.len_utf8());
        }
        if !tag_char(ch) {
            return None;
        }
    }
    None
}

/// True when `text` starts like a tag that may become complete with more
/// words: `<` alone, or `<name` with no closing `>` yet.
fn possible_tag_prefix(text: &str) -> bool {
    let Some(rest) = text.strip_prefix('<') else {
        return false;
    };
    if rest.len() > MAX_TAG_BYTES {
        return false;
    }
    let mut chars = rest.chars();
    let Some(first) = chars.next() else {
        return true;
    };
    tag_start(first) && chars.all(tag_char)
}

/// Removes markup tags from a finished answer and keeps its words. When the
/// model leaves hidden reasoning in front of a closing think tag, only the
/// words after the last tag are spoken.
pub fn clean_answer_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = match text.rfind(THINK_CLOSE) {
        Some(at) => &text[at + THINK_CLOSE.len()..],
        None => text,
    };
    while let Some(at) = rest.find('<') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        if let Some(len) = tag_len(rest) {
            rest = &rest[len..];
        } else {
            let ch = rest.chars().next().expect("starts with <");
            out.push(ch);
            rest = &rest[ch.len_utf8()..];
        }
    }
    out.push_str(rest);
    let cleaned = collapse_spaces(&out).trim().to_string();
    let cleaned = drop_reasoning_tail(&cleaned);
    drop_repeated_sentences(&cleaned)
}

/// Third-person wrappers such as "Jarvis reports that" are not how the
/// assistant speaks. Strip them before comparing or speaking the sentence.
fn strip_third_person_wrapper(sentence: &str) -> &str {
    let lower = sentence.to_lowercase();
    const PREFIXES: [&str; 16] = [
        "as jarvis, i confirm that",
        "as jarvis, i confirm",
        "jarvis again confirms that",
        "jarvis again confirms:",
        "jarvis confirms again that",
        "jarvis confirms again:",
        "jarvis confirms that",
        "jarvis confirms:",
        "jarvis reiterates that",
        "jarvis reiterates:",
        "jarvis reports that",
        "jarvis reports:",
        "jarvis repeats that",
        "jarvis repeats:",
        "jarvis says that",
        "jarvis says:",
    ];
    for prefix in PREFIXES {
        if lower.starts_with(prefix) {
            let rest = sentence[prefix.len()..].trim_start();
            if !rest.is_empty() {
                return rest;
            }
        }
    }
    sentence
}

/// A name in front of a sentence ("Nate, ...") must not hide a repeat.
fn without_name_prefix(sentence: &str) -> &str {
    let Some(sep) = sentence.find(',') else {
        return sentence;
    };
    let name = sentence[..sep].trim();
    let rest = sentence[sep + 1..].trim_start();
    let valid = (2..=20).contains(&name.len())
        && name
            .chars()
            .next()
            .is_some_and(|ch| ch.is_uppercase())
        && name
            .chars()
            .all(|ch| ch.is_alphabetic() || matches!(ch, '\'' | '’' | '-'));
    if !valid || rest.is_empty() {
        return sentence;
    }
    const COMMON: [&str; 28] = [
        "however", "therefore", "meanwhile", "finally", "also", "note", "yes", "no",
        "well", "so", "but", "and", "first", "second", "third", "actually", "wait",
        "overall", "instead", "besides", "fortunately", "unfortunately", "basically",
        "essentially", "similarly", "likewise", "conversely", "otherwise",
    ];
    if COMMON.contains(&name.to_lowercase().as_str()) {
        return sentence;
    }
    rest
}

/// True for a sentence where the model introduces itself or says what kind of
/// assistant it is. The user asked a question, not for a self-description.
fn is_self_introduction(sentence: &str) -> bool {
    let lower = sentence
        .trim_start()
        .trim_start_matches(['(', '[', '"', '\'', ' ', '\t', '\n'])
        .to_lowercase();
    const STARTS: [&str; 11] = [
        "i am jarvis",
        "i'm jarvis",
        "i am your personal ai",
        "i am your ai",
        "i'm your personal ai",
        "i'm your ai",
        "i am an ai",
        "i'm an ai",
        "as an ai",
        "as a language model",
        "jarvis here",
    ];
    STARTS.iter().any(|start| lower.starts_with(start))
}

/// True when a sentence is model thinking or a note about the chat, not words
/// for the person. All observed leaks start after at least one answer sentence.
fn is_reasoning_sentence(sentence: &str) -> bool {
    let lower = sentence
        .trim_start()
        .trim_start_matches(['(', '[', '"', '\'', ' ', '\t', '\n'])
        .to_lowercase();
    const STARTS: [&str; 48] = [
        "no need to repeat", "now i'll answer", "now i will answer", "the user ", "i already",
        "we already", "we've already", "i've provided", "let me", "let's", "wait,", "wait ", "actually",
        "but it's a new input", "the conversation history",
        "already answered", "same as previous", "i'll just", "i'll give",
        "i'll answer", "i'll keep", "the input is identical", "since the instruction",
        "but i should", "so:", "i should", "i need to", "the previous responses",
        "this is a well-established", "i notice", "note:", "as instructed",
        "same language", "one or two short sentences", "reasoning", "thinking process",
        "this matches the earlier", "this matches the previous",
        "this agrees with the earlier", "this agrees with the previous",
        "this is consistent with the earlier", "this is consistent with the previous",
        "matches the earlier answer", "agrees with the earlier answer",
        "consistent with the earlier answer", "as answered earlier",
        "as mentioned earlier", "as noted earlier",
    ];
    if STARTS.iter().any(|start| lower.starts_with(start)) {
        return true;
    }
    // A question to itself after an answer is model doubt, not an answer.
    sentence.trim_end().ends_with('?') && lower.split_whitespace().count() >= 3
}

/// Keeps a complete answer and drops thinking that starts after it, plus all
/// text that follows the thinking.
fn drop_reasoning_tail(text: &str) -> String {
    let spans = sentence_spans(text);
    if let Some((start, end)) = spans.first() {
        if is_reasoning_sentence(&text[*start..*end]) {
            // A reply that opens with thinking has no answer before it to keep.
            return text.to_string();
        }
    }
    for (index, (start, end)) in spans.iter().enumerate() {
        if index > 0 && is_reasoning_sentence(&text[*start..*end]) {
            return text[..*start].trim_end().to_string();
        }
    }
    text.to_string()
}

/// True when `next` repeats the previous sentence or its short ending, with
/// no new information. Small models often say the answer, then say it again.
fn is_repeated_sentence(previous: &str, next: &str) -> bool {
    if same_sentence(previous, next) {
        return true;
    }
    let prev: Vec<String> = words(previous).iter().map(|word| canonical_word(word)).collect();
    let tail: Vec<String> = words(next).iter().map(|word| canonical_word(word)).collect();
    if !tail.is_empty()
        && tail.len() <= 3
        && tail.iter().all(|word| prev.iter().any(|earlier| earlier == word))
    {
        return true;
    }
    is_paraphrased_sentence(previous, next)
}

fn same_sentence(a: &str, b: &str) -> bool {
    let a_words: Vec<String> = words(a);
    let b_words: Vec<String> = words(b);
    if a_words.is_empty() || b_words.is_empty() {
        return false;
    }
    let a_canon: Vec<String> = a_words.iter().map(|word| canonical_word(word)).collect();
    let b_canon: Vec<String> = b_words.iter().map(|word| canonical_word(word)).collect();
    if a_canon == b_canon {
        return true;
    }
    let mut a_content: Vec<String> = a_canon
        .into_iter()
        .filter(|word| !is_stop_word(word))
        .collect();
    let mut b_content: Vec<String> = b_canon
        .into_iter()
        .filter(|word| !is_stop_word(word))
        .collect();
    a_content.sort();
    b_content.sort();
    a_content.len() >= 2 && a_content == b_content
}

fn words(text: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    for ch in text.chars() {
        if ch.is_alphanumeric() || ch == '\'' || ch == '’' {
            word.extend(ch.to_lowercase());
        } else if !word.is_empty() {
            words.push(std::mem::take(&mut word));
        }
    }
    if !word.is_empty() {
        words.push(word);
    }
    words
}

fn canonical_word(word: &str) -> String {
    match word {
        "equals" | "equal" | "are" | "was" | "were" | "means" | "makes" => "is",
        "authored" | "penned" | "composed" | "author" | "authoring" | "credited"
        | "writing" | "writes" | "written" => "wrote",
        "looks" | "seems" | "appears" => "appear",
        "around" | "approximately" | "roughly" | "nearly" => "about",
        "premiered" | "premiere" | "staged" | "performed" => "performed",
        "celebrated" | "renowned" | "iconic" | "well-known" => "famous",
        _ => word,
    }
    .to_string()
}

/// A second sentence is a paraphrase when most of its content words repeat
/// the sentence before it, and it adds no number, name, or instruction.
fn is_paraphrased_sentence(previous: &str, next: &str) -> bool {
    let previous_content = paraphrase_content(previous);
    let next_content = paraphrase_content(next);
    if previous_content.is_empty() || next_content.is_empty() {
        return false;
    }
    if starts_with_instruction(next) {
        return false;
    }
    let previous_numbers = number_words(previous);
    let next_numbers = number_words(next);
    // A number word replaced by another ("second" to "third") is a new fact.
    // Digits often change only how a date or rounding is written (1595-96 to
    // 1594-1596), so they do not protect a long repeated sentence.
    let previous_unique = unique_count(&previous_content);
    let next_unique = unique_count(&next_content);
    let shared = shared_content_count(&previous_content, &next_content);
    if shared < 2 {
        return false;
    }
    let lost_numbers: Vec<&String> = previous_numbers
        .iter()
        .filter(|number| !next_numbers.iter().any(|new| &new == number))
        .collect();
    let gained_numbers: Vec<&String> = next_numbers
        .iter()
        .filter(|number| !previous_numbers.iter().any(|old| &old == number))
        .collect();
    let number_changed = !lost_numbers.is_empty() && !gained_numbers.is_empty();
    let gained_word_number = next_unique <= 8
        && gained_numbers
            .iter()
            .any(|number| is_number_word(number.as_str()));
    let word_number_changed = lost_numbers
        .iter()
        .chain(gained_numbers.iter())
        .any(|number| is_number_word(number));
    let short_number_change = previous_unique <= 6 || next_unique <= 6;
    // A new number word (for example "A fifth sentence...") adds a fact even
    // when the previous sentence already had the other numbers.
    if gained_word_number
        || (number_changed
            && (word_number_changed || short_number_change)
            && (previous_unique <= 6 || next_unique <= 6))
    {
        return false;
    }
    let union = previous_unique + next_unique - shared;
    let jaccard = shared as f32 / union as f32;
    let previous_covered = shared as f32 / previous_unique as f32;
    let next_covered = shared as f32 / next_unique as f32;
    // A short sentence with a new name is a new fact ("also wrote Hamlet").
    // A long sentence that repeats the old answer and adds a place is a repeat.
    if has_new_name(previous, next) && next_unique <= 6 {
        return false;
    }
    // A short sentence plus a new clause ("..., and ...", "..., but ...") adds
    // a fact. Keep it. A long repeated block with one of those words still goes.
    let comma_clause = has_comma_addition(next) && previous_unique <= 5;
    if comma_clause {
        return false;
    }
    jaccard >= 0.35
        || (shared >= 4 && jaccard >= 0.20)
        || (shared >= 3 && previous_covered >= 0.20)
        || (previous_unique >= 3 && previous_covered >= 0.55)
        || (next_unique >= 2 && next_covered >= 0.70)
}

fn unique_count(words: &[String]) -> usize {
    let mut sorted = words.to_vec();
    sorted.sort();
    sorted.dedup();
    sorted.len()
}

fn has_comma_addition(text: &str) -> bool {
    let lower = text.to_lowercase();
    lower.contains(", and ") || lower.contains(", but ") || lower.contains("; but ")
}

fn paraphrase_content(text: &str) -> Vec<String> {
    words(text)
        .iter()
        .map(|word| canonical_word(word))
        .filter(|word| !is_paraphrase_stop_word(word))
        .map(|word| stem_word(&word))
        .collect()
}

fn is_paraphrase_stop_word(word: &str) -> bool {
    is_stop_word(word)
        || matches!(
            word,
            "not"
                | "no"
                | "because"
                | "than"
                | "our"
                | "ones"
                | "where"
                | "during"
                | "while"
                | "when"
                | "which"
                | "who"
                | "whom"
                | "whose"
                | "how"
                | "why"
        )
}

/// Light stemming so "scatter", "scattered", and "scattering" compare equal.
fn stem_word(word: &str) -> String {
    let mut stem = word.to_string();
    if stem.ends_with("'s") || stem.ends_with("’s") {
        let drop = if stem.ends_with("'s") { 2 } else { 4 };
        stem.truncate(stem.len() - drop);
    }
    let len = stem.chars().count();
    if len > 4 && stem.ends_with("ies") {
        stem.truncate(stem.len() - 3);
        stem.push('y');
    } else if len > 4 && stem.ends_with("ing") {
        stem.truncate(stem.len() - 3);
    } else if len > 4 && stem.ends_with("ed") {
        stem.truncate(stem.len() - 2);
    } else if len >= 4
        && stem.ends_with('s')
        && !stem.ends_with("ss")
        && !stem.ends_with("us")
        && !stem.ends_with("is")
    {
        stem.truncate(stem.len() - 1);
    }
    stem
}

fn shared_content_count(previous: &[String], next: &[String]) -> usize {
    let mut a = previous.to_vec();
    let mut b = next.to_vec();
    a.sort();
    b.sort();
    let (mut i, mut j, mut shared) = (0, 0, 0);
    while i < a.len() && j < b.len() {
        match a[i].cmp(&b[j]) {
            std::cmp::Ordering::Equal => {
                shared += 1;
                i += 1;
                j += 1;
            }
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
        }
    }
    shared
}

fn raw_words(text: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    for ch in text.chars() {
        if ch.is_alphanumeric() || ch == '\'' || ch == '’' {
            word.push(ch);
        } else if !word.is_empty() {
            words.push(std::mem::take(&mut word));
        }
    }
    if !word.is_empty() {
        words.push(word);
    }
    words
}

fn number_words(text: &str) -> Vec<String> {
    raw_words(text)
        .into_iter()
        .filter_map(|word| {
            let lower = word.to_lowercase();
            if lower.chars().any(|ch| ch.is_ascii_digit()) || is_number_word(&lower) {
                Some(lower)
            } else {
                None
            }
        })
        .collect()
}

fn is_number_word(word: &str) -> bool {
    matches!(
        word,
        "zero"
            | "one"
            | "two"
            | "three"
            | "four"
            | "five"
            | "six"
            | "seven"
            | "eight"
            | "nine"
            | "ten"
            | "eleven"
            | "twelve"
            | "thirteen"
            | "fourteen"
            | "fifteen"
            | "sixteen"
            | "seventeen"
            | "eighteen"
            | "nineteen"
            | "twenty"
            | "thirty"
            | "forty"
            | "fifty"
            | "sixty"
            | "seventy"
            | "eighty"
            | "ninety"
            | "hundred"
            | "thousand"
            | "million"
            | "billion"
            | "first"
            | "second"
            | "third"
            | "fourth"
            | "fifth"
            | "sixth"
            | "seventh"
            | "eighth"
            | "ninth"
            | "tenth"
            | "eleventh"
            | "twelfth"
            | "thirteenth"
            | "fourteenth"
            | "fifteenth"
            | "sixteenth"
            | "seventeenth"
            | "eighteenth"
            | "nineteenth"
            | "twentieth"
    )
}

fn has_new_name(previous: &str, next: &str) -> bool {
    let previous_names = proper_names(previous);
    proper_names(next)
        .iter()
        .any(|name| !previous_names.iter().any(|earlier| earlier == name))
}

fn proper_names(text: &str) -> Vec<String> {
    raw_words(text)
        .into_iter()
        .enumerate()
        .filter(|(index, word)| {
            *index > 0
                && !word.ends_with("'s")
                && !word.ends_with("’s")
                && word.chars().next().is_some_and(|ch| ch.is_uppercase())
        })
        .map(|(_, word)| word.to_lowercase())
        .collect()
}

fn starts_with_instruction(text: &str) -> bool {
    let Some(first) = raw_words(text).into_iter().next() else {
        return false;
    };
    matches!(
        first.to_lowercase().as_str(),
        "open"
            | "close"
            | "press"
            | "click"
            | "type"
            | "call"
            | "text"
            | "email"
            | "visit"
            | "go"
            | "use"
            | "try"
            | "see"
            | "set"
            | "add"
            | "remove"
            | "put"
            | "turn"
            | "check"
            | "choose"
            | "select"
            | "enter"
            | "say"
            | "tell"
            | "ask"
            | "run"
            | "start"
            | "stop"
            | "save"
            | "download"
            | "install"
            | "uninstall"
            | "copy"
            | "move"
            | "delete"
            | "send"
            | "buy"
            | "order"
            | "book"
            | "play"
            | "pause"
            | "resume"
            | "cancel"
    )
}

fn is_stop_word(word: &str) -> bool {
    matches!(
        word,
        "a" | "an" | "the" | "is" | "are" | "was" | "were" | "be" | "been" | "being"
            | "equals" | "equal" | "means" | "makes" | "in" | "on" | "at" | "of" | "to"
            | "for" | "from" | "with" | "and" | "or" | "it" | "its" | "this" | "that"
            | "these" | "those" | "there" | "here" | "has" | "have" | "had" | "do"
            | "does" | "did" | "as" | "by"
    )
}

/// True for a sentence cut mid-way, such as "*Romeo and Juliet* (written c.".
fn is_cut_sentence(sentence: &str) -> bool {
    let trimmed = sentence.trim_end().to_lowercase();
    trimmed.ends_with(" c.")
        || trimmed.ends_with(" ca.")
        || sentence.matches('(').count() > sentence.matches(')').count()
}

/// Drops a repeated sentence against any earlier sentence, an incomplete cut
/// sentence, or a short repeated ending. Original words and spacing stay the
/// same when nothing is repeated.
fn drop_repeated_sentences(text: &str) -> String {
    let spans = sentence_spans(text);
    if spans.is_empty() {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0;
    let mut kept: Vec<&str> = Vec::new();
    for (index, (start, end)) in spans.iter().enumerate() {
        let (start, end) = (*start, *end);
        let sentence = &text[start..end];
        if is_cut_sentence(sentence) && index + 1 < spans.len() {
            cursor = end;
            continue;
        }
        let content = strip_third_person_wrapper(sentence);
        if is_self_introduction(content) {
            cursor = end;
            continue;
        }
        let compared = without_name_prefix(content);
        if kept.iter().any(|previous| {
            is_repeated_sentence(previous, content) || is_repeated_sentence(previous, compared)
        }) {
            cursor = end;
            continue;
        }
        out.push_str(&text[cursor..start]);
        out.push_str(content);
        cursor = end;
        kept.push(content);
    }
    out.push_str(&text[cursor..]);
    out.trim().to_string()
}

/// End byte offsets of trimmed sentences. A period before a capital letter is
/// a boundary too, so "four.Four." splits without needing a space.
fn sentence_spans(text: &str) -> Vec<(usize, usize)> {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut spans = Vec::new();
    let mut start = None;
    let mut i = 0;
    while i < chars.len() {
        let (at, ch) = chars[i];
        if ch == '\n' {
            if let Some(begin) = start.take() {
                let end = text[begin..at].trim_end().len() + begin;
                if end > begin {
                    spans.push((begin, end));
                }
            }
            i += 1;
            continue;
        }
        if ch.is_whitespace() {
            i += 1;
            continue;
        }
        let begin = *start.get_or_insert(at);
        let next = chars.get(i + 1).map(|(_, next)| *next);
        let next_word = chars[i + 1..]
            .iter()
            .find(|(_, next)| !next.is_whitespace())
            .map(|(_, next)| *next);
        let boundary = match ch {
            '!' | '?' | '…' => match next {
                None => true,
                Some(next) if next.is_whitespace() => true,
                Some(next) if next.is_alphabetic() && next.is_uppercase() => true,
                _ => false,
            },
            '.' => match next {
                None => true,
                Some(next) if next.is_alphabetic() && next.is_uppercase() => true,
                Some(next) if next.is_whitespace() => next_word.is_some_and(|next| {
                    next.is_uppercase() || matches!(next, '"' | '\'' | '*' | '(')
                }),
                _ => false,
            },
            _ => false,
        };
        if boundary {
            let end = at + ch.len_utf8();
            spans.push((begin, end));
            start = None;
        }
        i += 1;
    }
    if let Some(begin) = start {
        let end = text.trim_end().len();
        if end > begin {
            spans.push((begin, end));
        }
    }
    spans
}

/// Collapses runs of spaces and tabs, and keeps line breaks for sentence
/// splitting. Streaming and finished text use the same rule so they match.
fn collapse_spaces(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut was_space = false;
    for ch in text.chars() {
        if matches!(ch, ' ' | '\t') {
            if !was_space {
                out.push(' ');
            }
            was_space = true;
        } else {
            out.push(ch);
            was_space = ch == '\n';
        }
    }
    out
}

/// Strips tags from deltas as they arrive, holding a possible split tag until
/// the next delta shows whether it is markup or ordinary text.
#[derive(Default)]
pub struct StreamingAnswerCleaner {
    pending: String,
    at_start: bool,
    trailing_space: bool,
}

impl StreamingAnswerCleaner {
    /// Adds one delta and returns the clean words that are ready to speak.
    pub fn push(&mut self, delta: &str) -> String {
        self.pending.push_str(delta);
        let mut out = String::new();
        loop {
            if self.pending.is_empty() {
                break;
            }
            let Some(at) = self.pending.find('<') else {
                let text = std::mem::take(&mut self.pending);
                self.emit(&mut out, &text);
                break;
            };
            if at > 0 {
                let text: String = self.pending.drain(..at).collect();
                self.emit(&mut out, &text);
                continue;
            }
            if let Some(len) = tag_len(&self.pending) {
                let tag = &self.pending[..len];
                // Keep think tags so the spoken path can drop reasoning in
                // front of a closing tag, the same way the final cleaner does.
                if tag == THINK_OPEN || tag == THINK_CLOSE {
                    out.push_str(tag);
                }
                self.pending.drain(..len);
                continue;
            }
            if possible_tag_prefix(&self.pending) {
                break;
            }
            out.push('<');
            self.at_start = false;
            self.trailing_space = false;
            self.pending.drain(..1);
        }
        out
    }

    /// Flushes any text that looked like the start of a tag but never ended.
    pub fn finish(&mut self) -> String {
        let text = std::mem::take(&mut self.pending);
        let mut out = String::new();
        self.emit(&mut out, &text);
        out
    }

    fn emit(&mut self, out: &mut String, text: &str) {
        for ch in text.chars() {
            if matches!(ch, ' ' | '\t') {
                if self.at_start || self.trailing_space {
                    continue;
                }
                out.push(' ');
                self.trailing_space = true;
            } else {
                out.push(ch);
                self.at_start = false;
                self.trailing_space = ch == '\n';
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_are_removed_and_words_are_kept() {
        for (raw, clean) in [
            (
                "Two plus two equals four.<|im_end|>Four.",
                "Two plus two equals four.",
            ),
            (
                "There are seven days in a week.</s>Seven.",
                "There are seven days in a week.",
            ),
            (
                "The sky is blue. <|im_end|>The sky is blue.",
                "The sky is blue.",
            ),
            (
                "<|im_start|>assistant Paris<|im_end|>",
                "assistant Paris",
            ),
            ("Hello </s> world", "Hello world"),
            ("The answer is 2 < 3 and 5 > 4.", "The answer is 2 < 3 and 5 > 4."),
            ("No tags here.", "No tags here."),
        ] {
            assert_eq!(clean_answer_text(raw), clean, "{raw}");
        }
    }

    #[test]
    fn a_tag_split_across_deltas_is_never_spoken() {
        for chunks in [
            vec!["The sky is blue.<", "|im_", "end|>"],
            vec!["The sky is blue.<|im", "_end|>"],
            vec!["<|im_start", "|>Paris"],
        ] {
            let mut cleaner = StreamingAnswerCleaner::default();
            let mut spoken = String::new();
            for chunk in &chunks {
                spoken.push_str(&cleaner.push(chunk));
            }
            spoken.push_str(&cleaner.finish());
            let whole: String = chunks.concat();
            assert_eq!(
                spoken.trim(),
                clean_answer_text(&whole),
                "chunks: {chunks:?}"
            );
            assert!(!spoken.contains('<'), "{spoken}");
            assert!(!spoken.contains("im_end"), "{spoken}");
        }
    }

    #[test]
    fn a_lone_less_than_is_kept() {
        let mut cleaner = StreamingAnswerCleaner::default();
        let mut spoken = cleaner.push("2 < ");
        spoken.push_str(&cleaner.push("3"));
        spoken.push_str(&cleaner.finish());
        assert_eq!(spoken, "2 < 3");
        assert_eq!(clean_answer_text("2 < 3"), "2 < 3");
    }

    #[test]
    fn repeated_real_answers_are_said_once() {
        for (raw, clean) in [
            (
                "Two plus two equals four.Four.",
                "Two plus two equals four.",
            ),
            (
                "There are seven days in a week.Seven.",
                "There are seven days in a week.",
            ),
            (
                "Ten minus four is six.Six.Ten minus four equals six.",
                "Ten minus four is six.",
            ),
            (
                "There are seven days in a week. Seven. A week has seven days.",
                "There are seven days in a week.",
            ),
            (
                "The sky is blue. The sky is blue.",
                "The sky is blue.",
            ),
            (
                "Paris is the capital of France. Paris is the capital of France.",
                "Paris is the capital of France.",
            ),
            (
                "William Shakespeare wrote Romeo and Juliet. William Shakespeare authored Romeo and Juliet.",
                "William Shakespeare wrote Romeo and Juliet.",
            ),
        ] {
            assert_eq!(clean_answer_text(raw), clean, "{raw}");
        }
    }

    #[test]
    fn a_repeat_after_another_sentence_is_dropped() {
        for (raw, clean) in [
            (
                "A spider has eight legs. This is a standard biological trait for spiders. Spiders have eight legs.",
                "A spider has eight legs. This is a standard biological trait for spiders.",
            ),
            (
                "The same answer applies: \"Romeo and Juliet\" was written by William Shakespeare. He is the author of this classic tragedy. William Shakespeare wrote *Romeo and Juliet*.",
                "The same answer applies: \"Romeo and Juliet\" was written by William Shakespeare. He is the author of this classic tragedy.",
            ),
        ] {
            assert_eq!(clean_answer_text(raw), clean, "{raw}");
        }
    }

    #[test]
    fn paraphrased_real_answers_are_said_once() {
        for (raw, clean) in [
            (
                "William Shakespeare wrote *Romeo and Juliet*.William Shakespeare authored the play *Romeo and Juliet*.",
                "William Shakespeare wrote *Romeo and Juliet*.",
            ),
            (
                "The sky appears blue due to Rayleigh scattering, where shorter wavelengths of sunlight are scattered more by the atmosphere, making the sky look blue during the day.The sky is blue because molecules in Earth's atmosphere scatter shorter (blue) wavelengths of sunlight more than longer ones, creating our perception of a blue sky.",
                "The sky appears blue due to Rayleigh scattering, where shorter wavelengths of sunlight are scattered more by the atmosphere, making the sky look blue during the day.",
            ),
        ] {
            assert_eq!(clean_answer_text(raw), clean, "{raw}");
        }
    }

    #[test]
    fn a_paraphrase_that_adds_a_fact_is_kept() {
        for answer in [
            "William Shakespeare wrote Romeo and Juliet. William Shakespeare also wrote Hamlet.",
            "Water boils at 100 degrees Celsius. Water boils at 100 degrees Celsius, but freezes at 0 degrees Celsius.",
        ] {
            assert_eq!(clean_answer_text(answer), answer, "{answer}");
        }
    }

    #[test]
    fn reasoning_before_a_closing_think_tag_is_not_spoken() {
        for (raw, clean) in [
            (
                "No need to repeat; it's already established that William Shakespeare authored \"Romeo and Juliet.\" I'll just restate concisely. No further elaboration needed; the answer is clear and consistent with prior responses.\x3c/think\x3e\nWilliam Shakespeare wrote *Romeo and Juliet*.",
                "William Shakespeare wrote *Romeo and Juliet*.",
            ),
            (
                "\x3cthink\x3e\nNo need to repeat; it's already established that William Shakespeare authored \"Romeo and Juliet.\" I'll just restate concisely. No further elaboration needed; the answer is clear and consistent with prior responses.\n\x3c/think\x3e\n\nWilliam Shakespeare wrote *Romeo and Juliet*.",
                "William Shakespeare wrote *Romeo and Juliet*.",
            ),
            (
                "\x3cthink\x3e\nThe user asks for the capital of France. I know it is Paris.\n\x3c/think\x3e\nThe capital of France is Paris.",
                "The capital of France is Paris.",
            ),
        ] {
            assert_eq!(clean_answer_text(raw), clean, "{raw}");
        }
        for answer in [
            "William Shakespeare wrote *Romeo and Juliet*.",
            "The capital of France is Paris.",
            "The answer is 2 < 3 and 5 > 4.",
        ] {
            assert_eq!(clean_answer_text(answer), answer, "{answer}");
        }
    }

    #[test]
    fn self_introductions_are_not_spoken() {
        for (raw, clean) in [
            (
                "The capital of France is Paris. I am JARVIS, your personal AI assistant.",
                "The capital of France is Paris.",
            ),
            (
                "I am JARVIS, your personal AI assistant. The capital of France is Paris.",
                "The capital of France is Paris.",
            ),
            (
                "The sky is blue.<|im_end|>The sky is blue. I'm Jarvis, your AI assistant.",
                "The sky is blue.",
            ),
        ] {
            assert_eq!(clean_answer_text(raw), clean, "{raw}");
        }
    }

    #[test]
    fn genuinely_different_sentences_both_stay() {
        for answer in [
            "The sky is blue. A week has seven days.",
            "Water boils at 100 degrees Celsius. The moon orbits Earth.",
            "This is the second sentence for turn 0. This is the third sentence for turn 0.",
            "Loaded model: not reported. Engine: not reported.",
        ] {
            assert_eq!(clean_answer_text(answer), answer, "{answer}");
        }
    }

    #[test]
    fn new_information_is_never_removed() {
        for answer in [
            "The first sentence. The second sentence. The third sentence.",
            "Paris is the capital of France. France is in Europe. The capital of France is Paris, and it has many museums.",
            "Water boils at 100 degrees Celsius. Water freezes at 0 degrees Celsius. At high altitude, water boils at a lower temperature.",
            "It is raining. It is raining, and the streets are wet.",
            "A week has seven days. A year has twelve months.",
            "The moon is about 384,400 km from Earth. It is the only natural satellite of Earth. Light takes about 1.3 seconds to reach Earth from the moon.",
            "The sky is blue. The sun is bright. The grass is green.",
        ] {
            assert_eq!(clean_answer_text(answer), answer, "{answer}");
        }
    }

    #[test]
    fn a_long_answer_keeps_its_meaning_after_one_repeat() {
        let answer = "Paris is the capital of France. Paris is the capital of France. France is in Europe. The city has many museums, and the river Seine runs through it.";
        assert_eq!(
            clean_answer_text(answer),
            "Paris is the capital of France. France is in Europe. The city has many museums, and the river Seine runs through it."
        );
    }
}
