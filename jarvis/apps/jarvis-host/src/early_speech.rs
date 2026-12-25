/// Shorter parts are held back: "Yes." alone would leave a gap after it.
const MIN_PART: usize = 12;

/// Cuts a reply that is still being written into sentences to say at once.
#[derive(Default)]
pub(crate) struct EarlySpeech {
    text: String,
    said: usize,
}

impl EarlySpeech {
    /// Adds new words. `say` gets each finished sentence, and returns false
    /// when it has no room; that sentence then waits for the next one.
    pub(crate) fn push(&mut self, words: &str, mut say: impl FnMut(&str) -> bool) {
        self.text.push_str(words);
        let rest = &self.text[self.said..];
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
    pub(crate) fn rest<'a>(&self, reply: &'a str) -> &'a str {
        reply
            .trim()
            .strip_prefix(self.text[..self.said].trim())
            .unwrap_or(reply)
            .trim()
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
        let rest = early.rest(reply).to_string();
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
    fn nothing_is_lost_when_there_is_no_room() {
        let reply = "The first sentence. The second sentence. The third sentence.";
        let (said, rest) = speak(reply, |asked| asked > 1);
        assert_eq!(format!("{} {rest}", said.join(" ")), reply);
        assert_eq!(speak(reply, |_| false), (vec![], reply.to_string()));
    }
}
