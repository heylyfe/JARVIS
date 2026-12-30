use jarvis_core::answer_text::{clean_answer_text, StreamingAnswerCleaner};

/// Shorter parts are held back: "Yes." alone would leave a gap after it.
const MIN_PART: usize = 12;

/// Cuts a reply that is still being written into sentences to say at once.
#[derive(Default)]
pub(crate) struct EarlySpeech {
    text: String,
    said: usize,
    cleaner: StreamingAnswerCleaner,
    closed_think_at: Option<usize>,
    holding_reasoning: bool,
}

impl EarlySpeech {
    /// Adds new words. `say` gets each finished sentence, and returns false
    /// when it has no room; that sentence then waits for the next one.
    pub(crate) fn push(&mut self, words: &str, mut say: impl FnMut(&str) -> bool) {
        let words = self.cleaner.push(words);
        self.text.push_str(&words);
        if self.inside_think() || self.holding_reasoning {
            return;
        }
        let cleaned = clean_answer_text(&self.text);
        let rest = &cleaned[self.said.min(cleaned.len())..];
        let end = rest
            .char_indices()
            .zip(rest.chars().skip(1))
            .filter(|((_, mark), next)| {
                *mark == '\n' || (matches!(mark, '.' | '!' | '?' | '…') && next.is_whitespace())
            })
            .map(|((at, mark), _)| at + mark.len_utf8())
            .find(|end| rest[..*end].trim().chars().count() >= MIN_PART);
        if let Some(end) = end {
            let part = rest[..end].trim();
            if self.closed_think_at.is_none()
                && self.said == 0
                && maybe_hidden_reasoning(part, &rest[end..])
            {
                self.holding_reasoning = true;
                return;
            }
            if say(part) {
                self.said += end;
            }
        }
    }

    /// True while the text is inside an unclosed `<think>` block. A closing
    /// tag resets the spoken offset because `clean_answer_text` drops the
    /// words in front of that tag.
    fn inside_think(&mut self) -> bool {
        let open = self.text.rfind("<think>");
        let close = self.text.rfind("</think>");
        if let Some(at) = close {
            if self.closed_think_at != Some(at) {
                self.closed_think_at = Some(at);
                self.said = 0;
                self.holding_reasoning = false;
            }
        }
        open.is_some_and(|open| close.map_or(true, |close| open > close))
    }

    /// What is left to say of the whole reply.
    pub(crate) fn rest(&mut self, reply: &str) -> String {
        let tail = self.cleaner.finish();
        self.text.push_str(&tail);
        let _ = self.inside_think();
        let cleaned = clean_answer_text(reply);
        let used = clean_answer_text(&self.text);
        let spoken = used[..self.said.min(used.len())].trim();
        cleaned
            .trim()
            .strip_prefix(spoken)
            .unwrap_or(cleaned.trim())
            .trim()
            .to_string()
    }
}

/// The model can write its thinking in front of a closing think tag without
/// an opening tag. A short aside in parentheses after the first sentence, or a
/// sentence that starts like thinking, means the words before the closing tag
/// must wait.
fn maybe_hidden_reasoning(first: &str, after: &str) -> bool {
    if after.trim_start().starts_with('(') {
        return true;
    }
    let first = first.trim_start().to_lowercase();
    [
        "no need to repeat",
        "already answered",
        "the user asks",
        "the conversation history",
        "let me think",
        "thinking process",
        "same as previous",
    ]
    .iter()
    .any(|start| first.starts_with(start))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn speak(reply: &str, room: impl Fn(usize) -> bool) -> (Vec<String>, String) {
        let (mut early, mut said, mut asked) = (EarlySpeech::default(), Vec::new(), 0);
        for word in reply.split_inclusive(' ') {
            early.push(word, |part| {
                asked += 1;
                let fits = room(asked);
                if fits {
                    said.push(part.to_string());
                }
                fits
            });
        }
        let rest = early.rest(reply);
        (said, rest)
    }

    #[test]
    fn sentences_are_said_early_and_the_rest_later() {
        let (said, rest) = speak(
            "Yes. Paris is the capital. It has 2.1 million people! Anything else",
            |_| true,
        );
        assert_eq!(
            said,
            ["Yes. Paris is the capital.", "It has 2.1 million people!"]
        );
        assert_eq!(rest, "Anything else");
        assert_eq!(
            speak("Bien sûr, monsieur.", |_| true).1,
            "Bien sûr, monsieur."
        );
    }

    #[test]
    fn tags_split_across_words_are_never_said_and_do_not_repeat_the_reply() {
        let reply = "The sky is blue.<|im_end|>The sky is blue.";
        let (said, rest) = speak(reply, |_| true);
        assert!(said.iter().all(|part| !part.contains('<')), "{said:?}");
        assert!(!rest.contains('<'), "{rest}");
        assert_eq!(
            format!("{} {rest}", said.join(" ")).trim(),
            "The sky is blue."
        );
    }

    #[test]
    fn spoken_text_uses_the_same_guards_as_the_final_cleaner() {
        let repeat = "William Shakespeare is the author of *Romeo and Juliet*. (Note: This was already answered in the previous turn, but I'll repeat it as per the new input.)</think>William Shakespeare authored *Romeo and Juliet*.";
        let (said, rest) = speak(repeat, |_| true);
        let all = format!("{} {rest}", said.join(" ")).trim().to_string();
        assert_eq!(
            all, "William Shakespeare authored *Romeo and Juliet*.",
            "the repeated sentence was spoken: {all:?}"
        );

        let reasoning = "Paris is the capital of France. (Already answered earlier, but repeating as per input pattern.) Actually, I should just answer directly. The user asks again \"What is the capital of France?\" - same as before. I'll give the same short answer. But wait, let me check: The conversation history shows many repeated questions about \"Who wrote Romeo and Juliet?\" and each time I responded with William Shakespeare. Now it's a new question about Paris. So I just need to answer that.</think>Paris is the capital of France.";
        let (said, rest) = speak(reasoning, |_| true);
        let all = format!("{} {rest}", said.join(" ")).trim().to_string();
        assert_eq!(
            all, "Paris is the capital of France.",
            "reasoning before the closing think tag was spoken: {all:?}"
        );
    }

    #[test]
    fn nothing_is_lost_when_there_is_no_room() {
        let reply = "The first sentence. The second sentence. The third sentence.";
        let (said, rest) = speak(reply, |asked| asked > 1);
        assert_eq!(format!("{} {rest}", said.join(" ")), reply);
        assert_eq!(speak(reply, |_| false), (vec![], reply.to_string()));
    }
}
