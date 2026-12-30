//! Turns model output into words a person can hear or read.
//!
//! Small models sometimes leak chat-template or control markers such as
//! `<|im_end|>` or `</s>` into an answer. They are markup, not words.

const MAX_TAG_BYTES: usize = 128;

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
    let mut rest = match text.rfind("</think>") {
        Some(at) => &text[at + "</think>".len()..],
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
    drop_repeated_sentences(&cleaned)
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
        "authored" | "penned" => "wrote",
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
    if next_content
        .first()
        .is_some_and(|first| !previous_content.iter().any(|earlier| earlier == first))
    {
        return false;
    }
    let shared = shared_content_count(&previous_content, &next_content);
    if shared < 2 || shared * 5 < next_content.len() * 3 {
        return false;
    }
    if has_new_number(previous, next)
        || has_new_name(previous, next)
        || starts_with_instruction(next)
    {
        return false;
    }
    true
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
            "because"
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

fn has_new_number(previous: &str, next: &str) -> bool {
    let number_words = |text: &str| -> Vec<String> {
        raw_words(text)
            .into_iter()
            .filter_map(|word| {
                let lower = word.to_lowercase();
                if lower.chars().any(|ch| ch.is_ascii_digit())
                    || is_number_word(&lower)
                {
                    Some(lower)
                } else {
                    None
                }
            })
            .collect()
    };
    let previous_numbers = number_words(previous);
    number_words(next)
        .iter()
        .any(|number| !previous_numbers.iter().any(|earlier| earlier == number))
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

/// Drops an immediately repeated sentence, or a short repeated ending, while
/// keeping every sentence that adds words. The original words and spacing stay
/// the same when nothing is repeated.
fn drop_repeated_sentences(text: &str) -> String {
    let spans = sentence_spans(text);
    if spans.len() < 2 {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0;
    let mut kept: Vec<&str> = Vec::new();
    for (start, end) in spans {
        let sentence = &text[start..end];
        if kept.iter().any(|previous| is_repeated_sentence(previous, sentence)) {
            cursor = end;
            continue;
        }
        out.push_str(&text[cursor..start]);
        out.push_str(sentence);
        cursor = end;
        kept.push(sentence);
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
        let boundary = matches!(ch, '.' | '!' | '?' | '…')
            && match next {
                None => true,
                Some(next) if next.is_whitespace() => true,
                Some(next) if next.is_alphabetic() && next.is_uppercase() => true,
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
                if tag == "<think>" || tag == "</think>" {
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
                "No need to repeat; it's already established that William Shakespeare authored \"Romeo and Juliet.\" I'll just restate concisely. No further elaboration needed; the answer is clear and consistent with prior responses.</think>\nWilliam Shakespeare wrote *Romeo and Juliet*.",
                "William Shakespeare wrote *Romeo and Juliet*.",
            ),
            (
                "<think>\nNo need to repeat; it's already established that William Shakespeare authored \"Romeo and Juliet.\" I'll just restate concisely. No further elaboration needed; the answer is clear and consistent with prior responses.\n</think>\n\nWilliam Shakespeare wrote *Romeo and Juliet*.",
                "William Shakespeare wrote *Romeo and Juliet*.",
            ),
            (
                "<think>\nThe user asks for the capital of France. I know it is Paris.\n</think>\nThe capital of France is Paris.",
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
