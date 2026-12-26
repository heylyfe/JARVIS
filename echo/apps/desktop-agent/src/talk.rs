//! One conversation with the model for each task. The first question holds the
//! whole screen; each later one only what is new: results, changed items and
//! the new picture. The start of the conversation never changes, so an engine
//! or service can reuse its work on it and answers sooner.

use crate::phrases::CHANGED;
use crate::planner::WORDS;
use crate::prompt::{context_with_details_and_image, untrusted, REPLY};
use crate::{small, PlanContext};
use std::collections::{BTreeMap, HashSet};

/// In characters. With the instructions and the answer this fits a context of
/// 4096 tokens for the small model and 8192 for a bigger one.
pub(crate) const SMALL_LIMIT: usize = 7_000;
pub(crate) const LOCAL_LIMIT: usize = 12_000;
pub(crate) const CLOUD_LIMIT: usize = 60_000;
/// Items of the screen that one question may list.
const MAX_ITEMS: usize = 150;
/// Of its own earlier answers, what a new conversation starts with.
const KEPT_REPLIES: usize = 8;

/// Starts a line of the history that names a command of the request before.
pub(crate) const DONE: &str = "already done: ";

fn without_words(task: &str) -> &str {
    task.split(WORDS).next().unwrap_or_default()
}

/// LFM 3 1.7B followed 9 of 10 changes this way, 8 with a line between.
fn in_a_row(task: &str) -> String {
    task.replace(CHANGED, ". ")
}

pub(crate) struct Said {
    pub by_model: bool,
    pub text: String,
    pub jpeg: Option<Vec<u8>>,
}

pub(crate) struct Talk {
    /// For a small model: `small.rs` says how.
    pub small: bool,
    limit: usize,
    /// Pictures in one conversation. Each is sent again with every question.
    pictures: usize,
    task: String,
    said: Vec<Said>,
    replies: Vec<String>,
    /// The items the model knows, by number.
    items: BTreeMap<i64, String>,
    /// Results the model knows.
    results: usize,
}

/// Sends the conversation and hands over the answer while it is written.
type Send<'a> = &'a mut dyn FnMut(&[Said], OnChunk<'_>) -> Result<String, String>;
type OnChunk<'a> = &'a mut dyn FnMut(&str) -> Result<(), String>;

impl Talk {
    pub fn new(limit: usize, pictures: usize) -> Self {
        Self {
            small: false,
            limit,
            pictures,
            task: String::new(),
            said: Vec::new(),
            replies: Vec::new(),
            items: BTreeMap::new(),
            results: 0,
        }
    }

    /// The task is over.
    pub fn clear(&mut self) {
        *self = Self {
            small: self.small,
            ..Self::new(self.limit, self.pictures)
        };
    }

    /// Asks for the next lines. `send` gets the whole conversation; its last
    /// entry is the new question, and the only one when it starts anew.
    /// (A small model's worked examples are not in it.)
    /// A conversation that breaks off before its answer starts once more with
    /// the whole screen: a program may have ended, or the text got too long.
    pub fn ask(
        &mut self,
        task: &str,
        context: &PlanContext,
        picture: bool,
        on_chunk: &mut dyn FnMut(&str) -> Result<(), String>,
        send: Send<'_>,
    ) -> Result<String, String> {
        if self.task != task {
            let replies = std::mem::take(&mut self.replies);
            let before = without_words(&self.task);
            let changed = !before.is_empty()
                && without_words(task)
                    .strip_prefix(before)
                    .is_some_and(|more| more.starts_with(CHANGED));
            self.clear();
            if changed {
                self.replies = replies;
            }
            self.task = task.into();
        }
        loop {
            self.look(context, picture);
            let mut heard = String::new();
            let result = send(&self.said, &mut |chunk| {
                heard.push_str(chunk);
                on_chunk(chunk)
            });
            match result {
                Ok(reply) => {
                    self.replies.push(reply.clone());
                    self.said.push(Said {
                        by_model: true,
                        text: reply.clone(),
                        jpeg: None,
                    });
                    return Ok(reply);
                }
                Err(error) => {
                    let first = !self.said.iter().any(|said| said.by_model);
                    self.said.clear();
                    if first || !heard.is_empty() || error == crate::CANCELLED {
                        if !heard.is_empty() {
                            self.replies.push(heard);
                        }
                        return Err(error);
                    }
                }
            }
        }
    }

    /// Adds the next question.
    fn look(&mut self, context: &PlanContext, picture: bool) {
        let jpeg = context
            .frame_jpeg
            .clone()
            .filter(|jpeg| picture && !jpeg.is_empty());
        let items = self.list(context);
        let mut text = match self.small {
            true => self.small_news(context, &items),
            false => self.news(context, &items, jpeg.is_some()),
        };
        let length: usize = self.said.iter().map(|said| said.text.len()).sum();
        let pictures = self.said.iter().filter(|said| said.jpeg.is_some()).count();
        if self.said.is_empty()
            || length + text.len() > self.limit
            || (jpeg.is_some() && pictures >= self.pictures)
        {
            self.said.clear();
            text = match self.small {
                true => self.small_whole(context, &items),
                false => {
                    context_with_details_and_image(&self.task, context, picture, &self.earlier())
                }
            };
        }
        self.items = items;
        self.results = context.history.len();
        self.said.push(Said {
            by_model: false,
            text,
            jpeg,
        });
    }

    fn earlier(&self) -> String {
        let from = self.replies.len().saturating_sub(KEPT_REPLIES);
        self.replies[from..]
            .join("\n")
            .chars()
            .take(2_000)
            .collect()
    }

    fn small_whole(&self, context: &PlanContext, items: &BTreeMap<i64, String>) -> String {
        let mut text = format!("Task: {}\nOn the screen:\n", in_a_row(&self.task));
        text.extend(items.values().map(|line| format!("{line}\n")));
        let mut done = self.earlier();
        // A change to a finished request brings its commands along here.
        if self.replies.is_empty() {
            let old = context.history.iter();
            done = old
                .filter_map(|line| line.strip_prefix(DONE))
                .collect::<Vec<_>>()
                .join("\n");
        }
        if !done.is_empty() {
            text.push_str(&format!("Already done:\n{done}\n"));
        }
        text + small::button_hint(&self.task) + "Next command?"
    }

    fn small_news(&self, context: &PlanContext, items: &BTreeMap<i64, String>) -> String {
        let missing = |from: &BTreeMap<i64, String>, of: &BTreeMap<i64, String>| {
            let known: HashSet<&String> = from.values().collect();
            let lines = of.values().filter(|line| !known.contains(line));
            lines.cloned().collect::<Vec<_>>()
        };
        let mut text = match missing(&self.items, items) {
            new if new.is_empty() => "Nothing new on the screen.\n".to_string(),
            new => format!("New on the screen:\n{}\n", new.join("\n")),
        };
        let gone = missing(items, &self.items);
        if !gone.is_empty() {
            text.push_str(&format!("Gone: {}\n", gone.join(", ")));
        }
        // That a command ran is nothing new to it, anything else is.
        let results = context.history.get(self.results..).unwrap_or_default();
        for result in results.iter().filter(|result| !result.ends_with(" ok")) {
            text.extend(result.chars().take(200));
            text.push('\n');
        }
        let task = in_a_row(without_words(&self.task));
        text.push_str(small::button_hint(&task));
        text + &format!("Task: {task}. Next command?")
    }

    fn list(&self, context: &PlanContext) -> BTreeMap<i64, String> {
        match &context.elements {
            Some(table) if self.small => (0..).zip(small::items(table, MAX_ITEMS)).collect(),
            _ => items(context),
        }
    }

    fn news(&self, context: &PlanContext, items: &BTreeMap<i64, String>, picture: bool) -> String {
        let mut text = String::new();
        let results = context.history.get(self.results..).unwrap_or_default();
        untrusted(&mut text, "NEW RESULTS", results);
        let mut lines: Vec<String> = items
            .iter()
            .filter(|(number, line)| self.items.get(number) != Some(line))
            .map(|(_, line)| line.clone())
            .collect();
        let gone: Vec<String> = self
            .items
            .keys()
            .filter(|number| !items.contains_key(number))
            .map(|number| format!("#{number}"))
            .collect();
        // Another window: a list of differences would only confuse.
        if (lines.len() + gone.len()) * 2 > items.len().max(self.items.len()) {
            let all: Vec<String> = items.values().cloned().collect();
            untrusted(
                &mut text,
                "ITEMS ON THE SCREEN NOW (forget the earlier ones)",
                &all,
            );
        } else if !lines.is_empty() || !gone.is_empty() {
            if !gone.is_empty() {
                lines.push(format!("no longer there: {}", gone.join(" ")));
            }
            untrusted(
                &mut text,
                "CHANGED ITEMS (all others are still there)",
                &lines,
            );
        } else if context.elements.is_some() {
            text.push_str("The items on the screen did not change.\n");
        }
        if picture {
            text.push_str("The attached picture is the screen now; use only this one.\n");
        }
        text.push_str(REPLY);
        text
    }
}

fn items(context: &PlanContext) -> BTreeMap<i64, String> {
    let Some(table) = &context.elements else {
        return BTreeMap::new();
    };
    let numbers = table.elements.iter().map(|(number, _)| *number);
    numbers.zip(table.lines("pixels", MAX_ITEMS)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn screen(names: &[(i64, &str)], results: &[&str]) -> PlanContext {
        let elements: Vec<_> = names
            .iter()
            .map(|(n, name)| {
                json!({"n": n, "role": "button", "title": name,
                    "x": 10, "y": 10 * n, "w": 40, "h": 8})
            })
            .collect();
        let table =
            json!({"table": "t1", "frame_seq": 1, "frame": [400, 300], "elements": elements});
        PlanContext {
            frame_seq: Some(1),
            frame_width: Some(400),
            frame_height: Some(300),
            frame_jpeg: Some(b"picture".to_vec()),
            elements: freefall_lines::elements::parse_table(table.as_object().unwrap()).ok(),
            history: results.iter().map(|line| line.to_string()).collect(),
            ..PlanContext::default()
        }
    }

    /// Asks once and returns how much was sent, and the new question.
    fn ask(talk: &mut Talk, context: &PlanContext, picture: bool) -> (usize, String) {
        let mut sent = (0, String::new());
        talk.ask(
            "open mail",
            context,
            picture,
            &mut |_| Ok(()),
            &mut |said, _| {
                sent = (said.len(), said.last().unwrap().text.clone());
                Ok("press f5".into())
            },
        )
        .unwrap();
        sent
    }

    const FIVE: [(i64, &str); 5] = [
        (1, "One"),
        (2, "Two"),
        (3, "Three"),
        (4, "Four"),
        (5, "Five"),
    ];

    #[test]
    fn later_questions_hold_only_what_is_new() {
        let mut talk = Talk::new(CLOUD_LIMIT, 4);
        let (sent, first) = ask(&mut talk, &screen(&FIVE, &[]), false);
        assert_eq!(sent, 1);
        assert!(first.contains("Task: open mail") && first.contains("Five"));

        let mut next = FIVE.to_vec();
        next[1].1 = "Sent";
        next.pop();
        let (sent, news) = ask(&mut talk, &screen(&next, &["c_1 ok"]), false);
        assert_eq!(sent, 3);
        assert!(news.contains("c_1 ok") && news.contains("#2 button \"Sent\""));
        assert!(news.contains("no longer there: #5"), "{news}");
        assert!(!news.contains("Three") && !news.contains("Task:"), "{news}");

        let (_, news) = ask(&mut talk, &screen(&next, &["c_1 ok", "c_2 ok"]), false);
        assert!(
            news.contains("did not change") && !news.contains("c_1"),
            "{news}"
        );

        let (_, news) = ask(&mut talk, &screen(&[(1, "Save"), (2, "No")], &[]), false);
        assert!(news.contains("forget the earlier ones") && news.contains("Save"));

        talk.clear();
        assert_eq!(ask(&mut talk, &screen(&FIVE, &[]), false).0, 1);
    }

    #[test]
    fn a_small_model_gets_names_and_the_task_each_time() {
        let mut talk = Talk::new(CLOUD_LIMIT, 1);
        talk.small = true;
        let (_, first) = ask(&mut talk, &screen(&FIVE, &[]), false);
        assert!(first.starts_with("Task: open mail\nOn the screen:\nbutton \"One\"\n"));
        // The numbers moved, but only one name is new.
        let next = [(1, "New"), (2, "One"), (3, "Two"), (4, "Four"), (5, "Five")];
        let (sent, news) = ask(&mut talk, &screen(&next, &["c_1 ok"]), false);
        assert_eq!(sent, 3);
        assert_eq!(
            news,
            "New on the screen:\nbutton \"New\"\nGone: button \"Three\"\n\
             Task: open mail. Next command?"
        );
        talk.clear();
        assert!(talk.small);
    }

    #[test]
    fn a_long_talk_starts_anew_with_the_whole_screen_and_its_own_lines() {
        let context = screen(&FIVE, &["c_1 ok"]);
        let mut talk = Talk::new(500, 4);
        ask(&mut talk, &context, false);
        let (sent, text) = ask(&mut talk, &context, false);
        assert_eq!(sent, 1);
        assert!(text.contains("Three") && text.contains("press f5") && text.contains("c_1 ok"));

        let mut talk = Talk::new(CLOUD_LIMIT, 2);
        let sent: Vec<usize> = (0..3).map(|_| ask(&mut talk, &context, true).0).collect();
        assert_eq!(sent, [1, 3, 1], "two pictures at most");
    }

    #[test]
    fn a_broken_talk_starts_once_more_but_never_repeats_lines_that_ran() {
        let context = screen(&FIVE, &[]);
        let mut talk = Talk::new(CLOUD_LIMIT, 4);
        ask(&mut talk, &context, false);
        let mut sizes = Vec::new();
        let result = talk.ask(
            "open mail",
            &context,
            false,
            &mut |_| Ok(()),
            &mut |said, _| {
                sizes.push(said.len());
                if said.len() > 1 {
                    return Err("it ended".into());
                }
                Ok("press f6".into())
            },
        );
        assert_eq!((result.unwrap().as_str(), sizes), ("press f6", vec![3, 1]));

        let mut asked = 0;
        let result = talk.ask(
            "open mail",
            &context,
            false,
            &mut |_| Ok(()),
            &mut |_, on_chunk| {
                asked += 1;
                on_chunk("press f7\n")?;
                Err("it ended".into())
            },
        );
        assert!(result.is_err() && asked == 1);
        assert!(ask(&mut talk, &context, false).1.contains("press f7"));
    }

    #[test]
    fn a_changed_task_keeps_what_was_done() {
        let changed = format!("open mail{CHANGED}no, the calendar{WORDS}Tern");
        let question = |talk: &mut Talk, task: &str, context: &PlanContext| {
            let mut sent = String::new();
            talk.ask(task, context, false, &mut |_| Ok(()), &mut |said, _| {
                sent = said.last().unwrap().text.clone();
                Ok("click @\"Mail\"".into())
            })
            .unwrap();
            sent
        };
        let mut talk = Talk::new(LOCAL_LIMIT, 1);
        talk.small = true;
        let context = screen(&[(1, "Mail")], &["c_1 ok"]);
        question(&mut talk, "open mail", &context);
        let next = question(&mut talk, &changed, &context);
        assert!(
            next.starts_with("Task: open mail. no, the calendar"),
            "{next}"
        );
        assert!(next.contains("Already done:\nclick @\"Mail\"\n"), "{next}");

        // After the end only the session still knows.
        talk.clear();
        let context = screen(&[(1, "Mail")], &["already done: press ctrl+t"]);
        let next = question(&mut talk, &changed, &context);
        assert!(next.contains("Already done:\npress ctrl+t\n"), "{next}");
        assert!(!question(&mut talk, "write a note", &context).contains("Mail\"\nNext"));
    }
}
