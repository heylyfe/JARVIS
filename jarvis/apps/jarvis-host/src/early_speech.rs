use jarvis_core::answer_text::{clean_answer_text, StreamingAnswerCleaner};

/// Later short parts are held back: "Yes." alone would leave a gap after it.
const MIN_PART: usize = 12;

const THINK_OPEN: &str = concat!("<", "think>");
const THINK_CLOSE: &str = concat!("</", "think>");

const REASONING_STARTS: [&str; 21] = [
    "no need to repeat",
    "already answered",
    "we already",
    "we've already",
    "the user asks",
    "the conversation history",
    "let me think",
    "thinking process",
    "same as previous",
    "this matches the earlier",
    "this matches the previous",
    "this agrees with the earlier",
    "this agrees with the previous",
    "this is consistent with the earlier",
    "this is consistent with the previous",
    "matches the earlier answer",
    "agrees with the earlier answer",
    "consistent with the earlier answer",
    "as answered earlier",
    "as mentioned earlier",
    "as noted earlier",
];

/// Cuts a reply that is still being written into sentences to say at once.
#[derive(Default)]
pub(crate) struct EarlySpeech {
    text: String,
    said: usize,
    cleaner: StreamingAnswerCleaner,
    closed_think_at: Option<usize>,
    spoke_any: bool,
}

impl EarlySpeech {
    /// Adds new words. `say` gets each finished sentence, and returns false
    /// when it has no room; that sentence then waits for the next one.
    pub(crate) fn push(&mut self, words: &str, mut say: impl FnMut(&str) -> bool) {
        let words = self.cleaner.push(words);
        self.text.push_str(&words);
        if self.inside_think() {
            return;
        }
        let cleaned = clean_answer_text(&self.text);
        let rest = &cleaned[self.said.min(cleaned.len())..];
        let Some(end) = sentence_end(rest, self.spoke_any) else {
            return;
        };
        let part = rest[..end].trim();
        if part.is_empty() || sentence_is_cut(part) {
            return;
        }
        if !self.spoke_any && self.closed_think_at.is_none() && looks_like_reasoning(part) {
            // The reply opens with thinking, not an answer. Skip it without
            // waiting: a closing think tag or a later plain sentence decides.
            self.said += end;
            return;
        }
        if say(part) {
            self.said += end;
            self.spoke_any = true;
        }
    }

    /// True while the text is inside an unclosed think block. A closing
    /// tag resets the spoken offset because `clean_answer_text` drops the
    /// words in front of that tag.
    fn inside_think(&mut self) -> bool {
        let open = self.text.rfind(THINK_OPEN);
        let close = self.text.rfind(THINK_CLOSE);
        if let Some(at) = close {
            if self.closed_think_at != Some(at) {
                self.closed_think_at = Some(at);
                if self.spoke_any {
                    // An answer came before the reasoning. Do not say the
                    // restarted answer after the closing tag a second time.
                    self.said = usize::MAX;
                } else {
                    self.said = 0;
                }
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
        let cleaned = cleaned.trim();
        let spoken = used[..self.said.min(used.len())].trim();
        if let Some(rest) = cleaned.strip_prefix(spoken) {
            return rest.trim().to_string();
        }
        // Cleaning during the stream and at the end can differ a little.
        // Remove the longest shared prefix so already spoken words are not said again.
        let common: usize = spoken
            .chars()
            .zip(cleaned.chars())
            .take_while(|(a, b)| a == b)
            .map(|(ch, _)| ch.len_utf8())
            .sum();
        cleaned[common..].trim_start().to_string()
    }
}

/// End of the first complete sentence. A first sentence is released at once,
/// even when the stream stops right after its full stop. Later parts wait for
/// MIN_PART characters so a short "Yes." does not leave a gap.
fn sentence_end(rest: &str, spoken_any: bool) -> Option<usize> {
    let mut chars = rest.char_indices().peekable();
    while let Some((at, mark)) = chars.next() {
        let next = chars.peek().map(|(_, next)| *next);
        let boundary = mark == '\n'
            || (matches!(mark, '.' | '!' | '?' | '…')
                && match next {
                    // Release the first sentence even when its full stop ends
                    // the chunk. Later short parts wait for a later chunk or
                    // the final reply, so "Gemma knows." stays in the rest.
                    None => !spoken_any,
                    Some(next) => next.is_whitespace() || next.is_uppercase(),
                });
        if boundary {
            let end = at + mark.len_utf8();
            let long_enough = !spoken_any || rest[..end].trim().chars().count() >= MIN_PART;
            if long_enough {
                return Some(end);
            }
        }
    }
    None
}

/// True for a sentence cut mid-way, such as "*Romeo and Juliet* (written c.".
fn sentence_is_cut(sentence: &str) -> bool {
    let trimmed = sentence.trim_end().to_lowercase();
    trimmed.ends_with(" c.")
        || trimmed.ends_with(" ca.")
        || sentence.matches('(').count() > sentence.matches(')').count()
}

fn looks_like_reasoning(sentence: &str) -> bool {
    let sentence = sentence
        .trim_start()
        .trim_start_matches(['(', '[', '"', '\'', ' ', '\t', '\n'])
        .to_lowercase();
    REASONING_STARTS
        .iter()
        .any(|start| sentence.starts_with(start))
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
            [
                "Yes.",
                "Paris is the capital.",
                "It has 2.1 million people!"
            ]
        );
        assert_eq!(rest, "Anything else");
        let (said, rest) = speak("Bien sûr, monsieur.", |_| true);
        assert_eq!(format!("{} {rest}", said.join(" ")).trim(), "Bien sûr, monsieur.");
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
        let repeat = "William Shakespeare is the author of *Romeo and Juliet*. (Note: This was already answered in the previous turn, but I'll repeat it as per the new input.)\x3c/think\x3eWilliam Shakespeare authored *Romeo and Juliet*.";
        let (said, rest) = speak(repeat, |_| true);
        let all = format!("{} {rest}", said.join(" ")).trim().to_string();
        assert_eq!(
            all, "William Shakespeare is the author of *Romeo and Juliet*.",
            "the first normal sentence was not released at once: {all:?}"
        );

        let reasoning = "Paris is the capital of France. (Already answered earlier, but repeating as per input pattern.) Actually, I should just answer directly. The user asks again \"What is the capital of France?\" - same as before. I'll give the same short answer. But wait, let me check: The conversation history shows many repeated questions about \"Who wrote Romeo and Juliet?\" and each time I responded with William Shakespeare. Now it's a new question about Paris. So I just need to answer that.\x3c/think\x3eParis is the capital of France.";
        let (said, rest) = speak(reasoning, |_| true);
        let all = format!("{} {rest}", said.join(" ")).trim().to_string();
        assert_eq!(
            all, "Paris is the capital of France.",
            "reasoning before the closing think tag was spoken: {all:?}"
        );
    }

    #[test]
    fn a_reasoning_opener_is_skipped_without_wait() {
        let reply = "No need to repeat; this was already answered. The capital of France is Paris.";
        let (mut early, mut said) = (EarlySpeech::default(), Vec::new());
        let mut say = |part: &str| {
            said.push(part.to_string());
            true
        };
        for word in reply.split_inclusive(' ') {
            early.push(word, &mut say);
        }
        assert_eq!(said, ["The capital of France is Paris."]);
        assert_eq!(early.rest(reply), "");
    }

    #[test]
    fn a_meta_sentence_about_an_earlier_answer_is_not_spoken() {
        let reply = "The Moon is approximately 384,400 kilometers (239,000 miles) from Earth on average, as it orbits at an elliptical distance. This matches the earlier answer about lunar distance.";
        let first = "The Moon is approximately 384,400 kilometers (239,000 miles) from Earth on average, as it orbits at an elliptical distance.";
        assert_eq!(clean_answer_text(reply), first);
        let (said, rest) = speak(reply, |_| true);
        assert_eq!(said, [first]);
        assert_eq!(rest, "");
    }

    #[test]
    fn a_normal_opener_is_not_delayed() {
        let reply = "Paris is the capital of France. It has many museums.";
        let (mut early, mut said) = (EarlySpeech::default(), Vec::new());
        let mut say = |part: &str| {
            said.push(part.to_string());
            true
        };
        for word in reply.split_inclusive(' ') {
            early.push(word, &mut say);
        }
        assert_eq!(said, ["Paris is the capital of France."]);
        assert_eq!(early.rest(reply), "It has many museums.");
    }

    #[test]
    fn nothing_is_lost_when_there_is_no_room() {
        let reply = "The first sentence. The second sentence. The third sentence.";
        let (said, rest) = speak(reply, |asked| asked > 1);
        assert_eq!(format!("{} {rest}", said.join(" ")).trim(), reply);
        assert_eq!(speak(reply, |_| false), (vec![], reply.to_string()));
    }

    #[test]
    fn soak_repeat_kinds_are_dropped_with_exact_report_text() {
        for (kind, reply, clean) in [
            ("paraphrase", r#"The sky appears blue because Earth's atmosphere scatters shorter wavelengths of sunlight—blue and violet light—more than longer wavelengths like red and yellow. The sky looks blue due to Rayleigh scattering: sunlight interacts with atmospheric molecules, scattering blue light in all directions more efficiently than other colors. This scattered blue light reaches our eyes from every part of the sky."#, r#"The sky appears blue because Earth's atmosphere scatters shorter wavelengths of sunlight—blue and violet light—more than longer wavelengths like red and yellow."#),
            ("same sentence twice in a row", r#"Paris is the capital city of France. It serves as the political, economic, cultural, and historical center of the country, home to landmarks like the Eiffel Tower, Louvre Museum, and Notre-Dame Cathedral. Paris is the capital city of France. It serves as the political, economic, cultural, and historical center of the country, home to landmarks like the Eiffel Tower, Louvre Museum, and Notre-Dame Cathedral."#, r#"Paris is the capital city of France. It serves as the political, economic, cultural, and historical center of the country, home to landmarks like the Eiffel Tower, Louvre Museum, and Notre-Dame Cathedral."#),
            ("split mid-way", r#"William Shakespeare is credited as the author of *Romeo and Juliet* (written c. Shakespeare wrote *Romeo and Juliet*, a tragedy about two young lovers from feuding families in Verona, Italy. It was first performed around 1595-96 at the Globe Theatre and is one of the most celebrated works in English literature."#, r#"Shakespeare wrote *Romeo and Juliet*, a tragedy about two young lovers from feuding families in Verona, Italy. It was first performed around 1595-96 at the Globe Theatre and is one of the most celebrated works in English literature."#),
            ("tail repeated", r#"William Shakespeare is credited with writing *Romeo and Juliet*. The play was written around 1594–1596 and premiered on March 1, 1596, at the Globe Theatre in London. It remains one of the most famous works of English literature. William Shakespeare wrote *Romeo and Juliet*, a tragedy set in Verona, Italy, first performed around 1595–96 at the Globe Theatre. It's one of the most celebrated works in English literature."#, r#"William Shakespeare is credited with writing *Romeo and Juliet*. The play was written around 1594–1596 and premiered on March 1, 1596, at the Globe Theatre in London. It remains one of the most famous works of English literature."#),
            ("tool answer between", r#"On average, the Moon orbits Earth at about **384,400 kilometers** (238,855 miles). Its distance varies due to its elliptical orbit—closest at roughly 363,300 km and farthest at about 405,500 km during apogee. This variation is measured in lunar distances or light-seconds. On average, the Moon is approximately **384,400 kilometers** (about 238,855 miles) from Earth. This distance varies slightly due to its elliptical orbit—closest at about 363,300 km and farthest at about 405,500 km during apogee."#, r#"On average, the Moon orbits Earth at about **384,400 kilometers** (238,855 miles). Its distance varies due to its elliptical orbit—closest at roughly 363,300 km and farthest at about 405,500 km during apogee. This variation is measured in lunar distances or light-seconds."#),
        ] {
            let (said, rest) = speak(reply, |_| true);
            let spoken = format!("{} {rest}", said.join(" ")).trim().to_string();
            assert_eq!(clean_answer_text(reply), clean, "{kind}");
            assert_eq!(spoken, clean, "{kind}");
        }
    }

    #[test]
    fn soak_reasoning_shapes_are_dropped_with_exact_report_text() {
        for (shape, reply, clean) in [
            ("after two sentences, no closing think tag", r#"The Moon averages about 384,400 kilometers (239,000 miles) from Earth. This distance varies slightly because the Moon's orbit is elliptical. Now I'll answer directly in one or two short sentences, same language as input (English). The user previously asked similar questions; just need to give concise answer. I already gave that earlier but now it's repeated? Actually previous: "What is the capital of France?" then "How far away is the moon?" then "Why is the sky blue?" etc. Now again "Who wrote Romeo and Juliet?" multiple times, but this one is "What is the capital of France?" which I already answered earlier. But it's a new input line? The user gave same as before? Let me check: The conversation history shows many repeated queries about Romeo and Juliet, but also other topics. Wait let's scroll: - First: "Language: en Input: What is the capital of France?" -> I answered Paris. - Then another same? Actually after that there were several others. But now at the end: "Input: What is the capital of France?" appears earlier."#, r#"The Moon averages about 384,400 kilometers (239,000 miles) from Earth. This distance varies slightly because the Moon's orbit is elliptical."#),
            ("question to itself after one sentence", r#"The average distance from Earth to the Moon is about 384,400 km (238,855 miles), which varies slightly due to orbital elliipses; during a full moon, it can range roughly between 363,300 km and 405,500 km. This distance is measured from the center of the Moon to the surface of Earth's orbit around the Sun? Actually, more precisely: the average Earth-Moon distance is about 384,400 km (238,855 miles). At its closest approach (perigee), it's about 363,300 km; at farthest (apogee), about 405,500 km. I'll give a concise answer in one or two short sentences as instructed. On average, the Moon is about **384,400 km** (or **238,855 miles**) away from Earth. This distance varies slightly because the Moon's orbit is elliptical—closest at about 363,300 km and farthest at about 405,500 km during apogee."#, r#"The average distance from Earth to the Moon is about 384,400 km (238,855 miles), which varies slightly due to orbital elliipses; during a full moon, it can range roughly between 363,300 km and 405,500 km."#),
            ("prompt and plan after three sentences", r#"Jupiter is the largest planet in our solar system by both mass and volume. It's a gas giant composed primarily of hydrogen and helium, with an equatorial diameter of about 139,820 km (86,680 miles). Its immense size makes it the most prominent feature of the inner Solar System. The user asks: "What is the largest planet in the solar system?" I need to answer directly. The previous responses already covered this question multiple times; I just need to give a concise answer again. Since the instruction says return only the answer text, one or two short sentences, same language (English). So:

But I should keep it short. Let me craft one or two sentences. Jupiter holds the title of the largest planet in our solar system by both mass and volume."#, r#"Jupiter is the largest planet in our solar system by both mass and volume. It's a gas giant composed primarily of hydrogen and helium, with an equatorial diameter of about 139,820 km (86,680 miles). Its immense size makes it the most prominent feature of the inner Solar System."#),
            ("parenthetical note after two sentences", r#"William Shakespeare authored *Romeo and Juliet*, a tragedy set in Verona, Italy during the Renaissance period. It was first performed at the Globe Theatre around 1595–96 and remains one of the most celebrated works in English literature. (Note: The user has asked this question multiple times with identical input "Who wrote Romeo and Juliet?" and I've provided consistent answers. William Shakespeare authored *Romeo and Juliet*, a tragedy set in Verona, Italy during the Renaissance period. It was first performed at the Globe Theatre around 1595–96 and remains one of the most celebrated works in English literature."#, r#"William Shakespeare authored *Romeo and Juliet*, a tragedy set in Verona, Italy during the Renaissance period. It was first performed at the Globe Theatre around 1595–96 and remains one of the most celebrated works in English literature."#),
            ("meta note after two sentences", r#"Paris is the capital city of France, located on the banks of the Seine River. It serves as the country's political, cultural, economic, and administrative center. We already answered this earlier in our conversation—no need to repeat it here."#, r#"Paris is the capital city of France, located on the banks of the Seine River. It serves as the country's political, cultural, economic, and administrative center."#),
        ] {
            let (said, rest) = speak(reply, |_| true);
            let spoken = format!("{} {rest}", said.join(" ")).trim().to_string();
            assert_eq!(clean_answer_text(reply), clean, "{shape}");
            assert_eq!(spoken, clean, "{shape}");
        }
    }

    #[test]
    fn a_self_introduction_after_the_answer_is_not_spoken() {
        let reply = "The capital of France is Paris. I am JARVIS, your personal AI assistant.";
        let (mut early, mut said) = (EarlySpeech::default(), Vec::new());
        let mut say = |part: &str| {
            said.push(part.to_string());
            true
        };
        for word in reply.split_inclusive(' ') {
            early.push(word, &mut say);
        }
        assert_eq!(said, ["The capital of France is Paris."]);
        assert_eq!(early.rest(reply), "");
    }

    #[test]
    fn soak_third_person_wrappers_are_not_spoken() {
        for (kind, reply, clean) in [
            (
                "jarvis reports",
                r#"Jarvis reports that Jupiter is the largest planet in our solar system."#,
                r#"Jupiter is the largest planet in our solar system."#,
            ),
            (
                "as JARVIS, I confirm",
                r#"As JARVIS, I confirm that **Paris** is the capital city of France."#,
                r#"**Paris** is the capital city of France."#,
            ),
            (
                "jarvis confirms again colon",
                r#"Jarvis confirms again: *Romeo and Juliet* was written by William Shakespeare, a playwright of the Elizabethan era, and premiered at the Globe Theatre in 1594."#,
                r#"*Romeo and Juliet* was written by William Shakespeare, a playwright of the Elizabethan era, and premiered at the Globe Theatre in 1594."#,
            ),
            (
                "jarvis reiterates colon",
                r#"Jarvis reiterates: William Shakespeare authored *Romeo and Juliet*, a classic tragedy about two young lovers from Verona, first performed at the Globe Theatre in 1594."#,
                r#"William Shakespeare authored *Romeo and Juliet*, a classic tragedy about two young lovers from Verona, first performed at the Globe Theatre in 1594."#,
            ),
            (
                "jarvis confirms again Paris",
                r#"Jarvis confirms again: Paris is the capital city of France, serving as its political, cultural, and economic center along the Seine River."#,
                r#"Paris is the capital city of France, serving as its political, cultural, and economic center along the Seine River."#,
            ),
            (
                "jarvis confirms again that",
                r#"Jarvis confirms again that William Shakespeare authored *Romeo and Juliet*."#,
                r#"William Shakespeare authored *Romeo and Juliet*."#,
            ),
            (
                "jarvis reiterates that",
                r#"Jarvis reiterates that **William Shakespeare** authored *Romeo and Juliet*."#,
                r#"**William Shakespeare** authored *Romeo and Juliet*."#,
            ),
        ] {
            let (said, rest) = speak(reply, |_| true);
            let spoken = format!("{} {rest}", said.join(" ")).trim().to_string();
            assert_eq!(clean_answer_text(reply), clean, "{kind}");
            assert_eq!(spoken, clean, "{kind}");
        }
        for (kind, reply, clean) in [
            (
                "wrapped repeat after plain sentence",
                r#"William Shakespeare authored *Romeo and Juliet*. Jarvis confirms again that William Shakespeare authored *Romeo and Juliet*."#,
                r#"William Shakespeare authored *Romeo and Juliet*."#,
            ),
            (
                "wrapped bold repeat after plain sentence",
                r#"William Shakespeare authored *Romeo and Juliet*. Jarvis confirms that **William Shakespeare** authored *Romeo and Juliet*."#,
                r#"William Shakespeare authored *Romeo and Juliet*."#,
            ),
            (
                "user name before repeated sentence",
                r#"William Shakespeare authored *Romeo and Juliet*. Nate, William Shakespeare authored *Romeo and Juliet*."#,
                r#"William Shakespeare authored *Romeo and Juliet*."#,
            ),
        ] {
            let (said, rest) = speak(reply, |_| true);
            let spoken = format!("{} {rest}", said.join(" ")).trim().to_string();
            assert_eq!(clean_answer_text(reply), clean, "{kind}");
            assert_eq!(spoken, clean, "{kind}");
        }
    }
}
