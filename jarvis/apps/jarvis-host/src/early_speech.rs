use jarvis_core::answer_text::{clean_answer_text, StreamingAnswerCleaner};

/// Shorter parts are held back: "Yes." alone would leave a gap after it.
const MIN_PART: usize = 12;

/// Cuts a reply that is still being written into sentences to say at once.
#[derive(Default)]
pub(crate) struct EarlySpeech {
    text: String,
    said: usize,
    cleaner: StreamingAnswerCleaner,
}

impl EarlySpeech {
    /// Adds new words. `say` gets each finished sentence, and returns false
    /// when it has no room; that sentence then waits for the next one.
    pub(crate) fn push(&mut self, words: &str, mut say: impl FnMut(&str) -> bool) {
        let words = self.cleaner.push(words);
        self.text.push_str(&words);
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
            if say(rest[..end].trim()) {
                self.said += end;
            }
        }
    }

    /// What is left to say of the whole reply.
    pub(crate) fn rest(&mut self, reply: &str) -> String {
        let tail = self.cleaner.finish();
        self.text.push_str(&tail);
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
    fn nothing_is_lost_when_there_is_no_room() {
        let reply = "The first sentence. The second sentence. The third sentence.";
        let (said, rest) = speak(reply, |asked| asked > 1);
        assert_eq!(format!("{} {rest}", said.join(" ")), reply);
        assert_eq!(speak(reply, |_| false), (vec![], reply.to_string()));
    }
}
