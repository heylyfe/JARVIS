//! "When the download is done, open the folder": waits for something to show on
//! the screen. Fixed rules over the names on the screen decide, at every
//! change, without a model: LFM 3 1.7B got only 29 to 35 of 48 practice cases
//! right and often said yes too early. What the rules cannot tell is refused at once.

use crate::phrases::{after, bare, is_verb, spoken, typed_text, CLICK, NEXT};
use std::collections::HashSet;
use std::time::Instant;

const WHEN: &[&str] = &[
    "when ",
    "whenever ",
    "once ",
    "as soon as ",
    "wait until ",
    "wait till ",
    "quand ",
    "lorsque ",
    "dès que ",
    "dès qu'",
    "attends que ",
    "attends qu'",
];

/// All that these ask for is to be told.
const TELL_ME: &[&str] = &[
    "tell me",
    "let me know",
    "notify me",
    "warn me",
    "ping me",
    "dis-moi",
    "dis moi",
    "préviens-moi",
    "préviens moi",
];

/// "When the download is done, open the folder" as what to wait for on the
/// screen and what to do then. The second is empty when the person only wants
/// to be told.
pub(crate) fn request(text: &str) -> Option<(String, String)> {
    let said = spoken(text);
    let (what, then) = match after(&said, WHEN) {
        Some(rest) => {
            let words: Vec<&str> = rest.split(' ').collect();
            let split = (2..words.len()).find(|at| {
                let word = bare(words[*at]);
                let before = words[at - 1];
                // Not "when the file is open".
                let state = ["is", "are", "be", "to", "est", "sont", "not", "pas"];
                before.ends_with(',')
                    || word == "then"
                    || word == "puis"
                    || ((is_verb(&word) || TELL_ME.iter().any(|tell| tell.starts_with(&word)))
                        && !state.contains(&bare(before).as_str()))
            })?;
            let skip = words[split..]
                .iter()
                .take_while(|word| NEXT.contains(&bare(word).as_str()))
                .count();
            // "wait until it is done and open it"
            let end = split - usize::from(NEXT.contains(&bare(words[split - 1]).as_str()));
            (words[..end].join(" "), words[split + skip..].join(" "))
        }
        None => {
            if !is_verb(said.split(' ').next()?) && after(&format!("{said} "), TELL_ME).is_none()
                || typed_text(text).is_some()
                || [
                    "search ", "look ", "find ", "write ", "say ", "cherche ", "écris ",
                ]
                .iter()
                .any(|start| said.starts_with(start))
            {
                return None;
            }
            let (at, when) = WHEN
                .iter()
                .filter_map(|when| Some((said.find(&format!(" {when}"))?, when)))
                .min_by_key(|(at, _)| *at)?;
            let what = &said[at + 1 + when.len()..];
            (what.to_string(), said[..at].to_string())
        }
    };
    let mut what = what.trim_end_matches(',').to_string();
    // "Click Next when it appears."
    if let (Some(rest), Some(name)) = (what.strip_prefix("it "), after(&then, CLICK)) {
        what = format!("{name} {rest}");
    }
    let words: Vec<&str> = what.split(' ').collect();
    // "When is the match" and "tell me when the match is" are questions.
    let asks = [
        "is", "are", "was", "do", "does", "did", "will", "can", "est", "est-ce", "sont",
    ];
    if words.len() < 2 || then.is_empty() || asks.contains(&words[0]) {
        return None;
    }
    if asks.contains(words.last()?) {
        return None;
    }
    let then = as_said(text, &then);
    let tell = TELL_ME.contains(&spoken(&then).as_str());
    Some((what, if tell { String::new() } else { then }))
}

/// The same words with their capitals.
fn as_said(text: &str, part: &str) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    let count = part.split(' ').count();
    words
        .windows(count)
        .map(|words| words.join(" "))
        .find(|words| bare(&words.replace('’', "'")) == bare(part))
        .unwrap_or_else(|| part.to_string())
}

pub(crate) const CANNOT: &str =
    "I can't see when that happens. Tell me which word will show on the screen, such as: when Finish shows up.";

#[derive(Debug, PartialEq)]
enum Sign {
    /// These words together in one name.
    Shows(Vec<String>),
    /// Something with these words came to its end.
    Done(Vec<String>),
    Failed,
    /// Something new with these words, such as a message from Bob.
    New(Vec<String>),
}

const SHOWS: &[&str] = &[
    "appears",
    "appear",
    "appeared",
    "shows",
    "show",
    "comes",
    "pops",
    "visible",
    "there",
    "apparaît",
    "affiche",
    "là",
];
const ENDS: &[&str] = &[
    "done",
    "finished",
    "finishes",
    "complete",
    "completed",
    "completes",
    "over",
    "ends",
    "ended",
    "ready",
    "installed",
    "downloaded",
    "uploaded",
    "exported",
    "pass",
    "passes",
    "fini",
    "finie",
    "finit",
    "terminé",
    "terminée",
    "prêt",
    "prête",
    "installé",
    "téléchargé",
];
const FAILS: &[&str] = &[
    "error", "errors", "fails", "failed", "fail", "erreur", "erreurs", "échoue", "échoué", "échec",
];
const SAYS: &[&str] = &[
    "writes", "write", "answers", "replies", "reply", "calls", "messages", "message", "mail",
    "mails", "email", "emails", "sends", "joins", "written", "wrote", "écrit", "répond", "appelle",
    "envoie", "rejoint",
];
/// Say nothing about what to look for.
const FILLERS: &[&str] = &[
    "the", "a", "an", "my", "is", "are", "has", "have", "been", "be", "to", "on", "of", "in", "up",
    "back", "me", "i", "get", "gets", "got", "from", "new", "with", "and", "screen", "button",
    "window", "tab", "icon", "le", "la", "les", "l", "un", "une", "mon", "ma", "est", "sont", "a",
    "été", "s", "du", "de", "des", "m", "je", "j", "reçois", "bouton", "fenêtre", "se",
];
/// Nothing on the screen is called this.
const NOBODY: &[&str] = &[
    "someone",
    "somebody",
    "something",
    "anyone",
    "it",
    "they",
    "quelqu",
];

fn words(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_string)
        .collect()
}

fn sign(what: &str) -> Option<Sign> {
    let all = words(what);
    let has = |list: &[&str]| all.iter().any(|word| list.contains(&word.as_str()));
    let about: Vec<String> = all
        .iter()
        .filter(|word| {
            ![FILLERS, SHOWS, ENDS, SAYS]
                .iter()
                .any(|list| list.contains(&word.as_str()))
        })
        .cloned()
        .collect();
    if has(FAILS) {
        return Some(Sign::Failed);
    }
    if has(NOBODY) {
        return None;
    }
    if has(SHOWS) {
        // "When Done shows up": here that word is the name.
        let name: Vec<String> = all
            .iter()
            .filter(|word| ![FILLERS, SHOWS].iter().any(|l| l.contains(&word.as_str())))
            .cloned()
            .collect();
        return (!name.is_empty()).then_some(Sign::Shows(name));
    }
    if about.is_empty() {
        return None;
    }
    if has(ENDS) {
        return Some(Sign::Done(about));
    }
    has(SAYS).then_some(Sign::New(about))
}

/// "43 %", "3 of 5", "Installing..." and a Pause or Stop button.
fn runs(line: &str, words: &[String]) -> bool {
    let number = |at: usize| words.get(at).and_then(|word| word.parse::<u64>().ok());
    let part = (0..words.len()).any(|at| {
        let full = match words.get(at + 1).map(String::as_str) {
            Some("of" | "sur") => number(at + 2),
            _ => None,
        };
        full.is_some_and(|full| number(at).is_some_and(|part| part < full))
    });
    let percent = line
        .split('%')
        .next()
        .filter(|before| before.len() < line.len());
    let percent = percent
        .and_then(|before| before.split_whitespace().last())
        .map(|last| last.trim_matches(|c: char| !c.is_ascii_digit()))
        .and_then(|number| number.split(['.', ',']).next()?.parse::<u64>().ok());
    let busy = words.iter().enumerate().any(|(at, word)| {
        word.len() > 5
            && word.ends_with("ing")
            && (line.contains("...") || line.contains('…') || (at > 0 && words[at - 1] == "is"))
    });
    part || busy
        || percent.is_some_and(|percent| percent < 100)
        || (words.len() == 2 && ["pause", "stop"].contains(&words[1].as_str()))
}

fn ended(line: &str, words: &[String]) -> bool {
    let signs = [
        "done",
        "complete",
        "completed",
        "finished",
        "finish",
        "success",
        "successful",
        "successfully",
        "passed",
        "uploaded",
        "downloaded",
        "installed",
        "exported",
        "saved",
        "replay",
        "terminé",
        "terminée",
        "terminés",
        "fini",
        "finie",
        "réussi",
        "réussie",
        "revoir",
        "téléchargé",
        "installé",
    ];
    let phrases = [
        "up to date",
        "show in folder",
        "open file",
        "open folder",
        "à jour",
        "ouvrir le dossier",
        "100 %",
        "100%",
    ];
    words.iter().any(|word| signs.contains(&word.as_str()))
        || phrases.iter().any(|phrase| line.contains(phrase))
}

fn failed(line: &str, words: &[String]) -> bool {
    let none = |at: usize| {
        at > 0 && ["0", "no", "without", "sans", "aucune"].contains(&words[at - 1].as_str())
    };
    line.contains("went wrong")
        || words
            .iter()
            .enumerate()
            .any(|(at, word)| FAILS.contains(&word.as_str()) && !none(at))
}

/// "download" and "Downloaded" begin the same.
fn alike(a: &str, b: &str) -> bool {
    let start = |word: &str| word.chars().take(5).collect::<String>();
    start(a) == start(b)
}

pub(crate) struct Waits {
    pub since: Instant,
    sign: Sign,
    /// Every line since the start, so that only news counts.
    seen: HashSet<String>,
    windows: HashSet<String>,
    ran: bool,
}

impl Waits {
    /// None when the rules cannot tell when this happens.
    pub fn new(what: &str) -> Option<Self> {
        Some(Self {
            since: Instant::now(),
            sign: sign(what)?,
            seen: HashSet::new(),
            windows: HashSet::new(),
            ran: false,
        })
    }

    /// True once it has happened. `lines` is all there is in this window now.
    pub fn look(&mut self, window: &str, lines: &[String]) -> bool {
        // What a window shows at first is not news, it only came into view.
        let first = self.windows.insert(window.to_string());
        let mut happened = false;
        for line in lines {
            let line = line.to_lowercase();
            if self.seen.contains(&line) {
                continue;
            }
            let words = words(&line);
            let all = |about: &[String]| about.iter().all(|word| words.contains(word));
            let runs = runs(&line, &words);
            happened |= match &self.sign {
                Sign::Shows(about) => all(about),
                Sign::Failed => !first && failed(&line, &words),
                Sign::New(about) => {
                    !first
                        && all(about)
                        && !["typing", "écrit"]
                            .iter()
                            .any(|w| words.contains(&w.to_string()))
                }
                Sign::Done(about) => {
                    let same = about.iter().any(|a| words.iter().any(|b| alike(a, b)));
                    ended(&line, &words)
                        && !runs
                        && !failed(&line, &words)
                        && (same || (self.ran && !first))
                }
            };
            self.ran |= runs;
            self.seen.insert(line);
        }
        happened
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_to_wait_is_split_in_what_and_then() {
        for (said, what, then) in [
            (
                "When the download is done, open Downloads",
                "the download is done",
                "open Downloads",
            ),
            (
                "when the download is done open the folder",
                "the download is done",
                "open the folder",
            ),
            (
                "when the file is open press play",
                "the file is open",
                "press play",
            ),
            (
                "wait until the build fails and then tell me",
                "the build fails",
                "",
            ),
            ("Tell me when Bob writes back.", "bob writes back", ""),
            (
                "click Continue when it appears",
                "continue appears",
                "click Continue",
            ),
            (
                "As soon as Next shows up, click Next",
                "next shows up",
                "click Next",
            ),
            (
                "quand le téléchargement est fini, ouvre Chrome",
                "le téléchargement est fini",
                "ouvre Chrome",
            ),
            ("dis-moi quand Anna répond", "anna répond", ""),
        ] {
            assert_eq!(request(said), Some((what.into(), then.into())), "{said}");
        }
        for said in [
            "when is the match",
            "tell me when the match is",
            "type call me when you can",
            "search for when the shop opens",
            "open Notepad and type hello",
            "wait",
            "wait, make that four",
        ] {
            assert_eq!(request(said), None, "{said}");
        }
    }

    /// What is on the screen first, then what replaces it, and if it happened.
    #[test]
    fn it_tells_when_it_happened_and_not_before() {
        #[rustfmt::skip]
        let cases = [
            ("the download is done", "text \"setup.exe - 43 % - 2 min left\"", "text \"setup.exe - 98 %\"", false),
            ("the download is done", "text \"setup.exe - 98 %\"", "button \"Show in folder\"", true),
            ("the download is done", "tab \"Home\"", "button \"Done\"", false),
            ("the download is done", "tab \"Home\"", "text \"Download complete\"", true),
            ("the save button appears", "button \"Open\"", "button \"Save\"", true),
            ("the save button appears", "button \"Open\"", "button \"Cancel\"", false),
            ("Done shows up", "text \"Busy\"", "text \"Done.\"", true),
            ("the video ends", "button \"Pause\"", "button \"Replay\"", true),
            ("the video ends", "button \"Pause\"", "slider \"12:03 of 24:10\"", false),
            ("Bob writes back", "listitem \"Bob: hi\"", "listitem \"Bob: ok see you at 8\"", true),
            ("Bob writes back", "listitem \"Bob: hi\"", "text \"Bob is typing\"", false),
            ("Bob writes back", "listitem \"Bob: hi\"", "listitem \"Alice: ok\"", false),
            ("I get a mail from Anna", "listitem \"Drafts\"", "listitem \"Anna Weber, Trip plan\"", true),
            ("the installation is finished", "text \"Installing...\"", "text \"Setup has finished installing Blender\"", true),
            ("the installation is finished", "tab \"Home\"", "button \"Install\"", false),
            ("le téléchargement est fini", "text \"Téléchargement 97 %\"", "text \"Téléchargement terminé\"", true),
            ("the upload is done", "text \"Uploading 2 of 5\"", "text \"Uploading 3 of 5\"", false),
            ("the upload is done", "text \"Uploading 5 of 5\"", "text \"5 files uploaded\"", true),
            ("the build fails", "text \"Building...\"", "text \"Build failed: 2 errors\"", true),
            ("the build fails", "text \"Building...\"", "text \"Build succeeded, 0 errors\"", false),
            ("the tests pass", "text \"Running tests...\"", "text \"42 passed, 0 failed\"", true),
            ("the tests pass", "text \"Running tests...\"", "text \"40 passed, 2 failed\"", false),
            ("an error comes up", "tab \"Home\"", "text \"Something went wrong\"", true),
            ("the update is done", "text \"Installing updates 70 %\"", "text \"You are up to date\"", true),
            ("the update is done", "text \"Checking for updates\"", "text \"Updates available\"", false),
        ];
        for (what, before, now, happened) in cases {
            let mut waits = Waits::new(what).unwrap();
            assert!(!waits.look("1:2", &[before.into()]), "{what}: {before}");
            assert!(!waits.look("1:2", &[before.into()]), "nothing new");
            assert_eq!(waits.look("1:2", &[now.into()]), happened, "{what}: {now}");
        }
        // Another window that comes to the front brings no news.
        let mut waits = Waits::new("Bob writes back").unwrap();
        assert!(!waits.look("1:2", &["listitem \"Alice\"".into()]));
        assert!(!waits.look("3:4", &["listitem \"Bob: hi\"".into()]));
        // It shows already.
        let mut waits = Waits::new("Next shows up").unwrap();
        assert!(waits.look("1:2", &["button \"Next\"".into()]));
    }

    #[test]
    fn what_no_name_on_the_screen_tells_is_refused() {
        for what in [
            "the page has loaded",
            "someone joins the call",
            "i get home",
            "it is dark",
        ] {
            assert!(Waits::new(what).is_none(), "{what}");
        }
    }
}
