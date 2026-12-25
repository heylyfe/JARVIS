//! The rows of the menu that picks an engine, and then one of its models.

use crate::models::{has_address, Kind, Pick, Slot, Source};
use ai_cli::Model;

/// A long list shows this many until someone asks for all of them.
const FIRST: usize = 8;
/// And this many for each engine while someone searches.
const FOUND: usize = 40;
/// The place that is no engine: the starred models.
pub const STARRED: &str = "starred";

/// How a source answered when it was asked for its models.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    Ready,
    Asking,
    /// The program is not on this PC.
    Missing,
    /// The engine does not run now.
    Off,
    Failed(String),
}

pub struct Listed {
    pub source: Source,
    pub models: Vec<Model>,
    pub answer: Answer,
}

pub struct Menu {
    pub slot: Slot,
    pub now: Option<Pick>,
    pub listed: Vec<Listed>,
    pub starred: Vec<Pick>,
}

/// The left side: what can run a model.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Side {
    /// No engine. It is picked at once.
    None {
        name: String,
        now: bool,
    },
    Starred,
    Head(String),
    Engine(Engine),
    /// Adds one of this kind.
    Add(Kind),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Engine {
    pub source: Source,
    pub now: bool,
    /// An engine on this PC that answered.
    pub runs: bool,
    pub missing: bool,
}

impl Side {
    /// What Narrator reads.
    pub fn words(&self) -> String {
        match self {
            Self::None { name, now } => format!("{name}{}", if *now { ", in use" } else { "" }),
            Self::Starred => "Starred".into(),
            Self::Head(name) => name.clone(),
            Self::Engine(engine) => {
                let mut words = engine.source.name.clone();
                for (is, word) in [
                    (engine.runs, ", running"),
                    (engine.missing, ", not on this PC"),
                    (engine.now, ", in use"),
                ] {
                    words += if is { word } else { "" };
                }
                words
            }
            Self::Add(Kind::Own) => "Add your own".into(),
            Self::Add(_) => "Add a CLI".into(),
        }
    }

    /// The page it opens on the right.
    pub fn place(&self) -> Option<String> {
        match self {
            Self::Starred => Some(STARRED.into()),
            Self::Engine(engine) => Some(engine.source.key()),
            _ => None,
        }
    }

    pub fn can_press(&self) -> bool {
        !matches!(self, Self::Head(_))
    }
}

/// The right side: the models.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Row {
    /// The heading of an engine, and a word at its end.
    Head(Head),
    Model(Line),
    Note(String),
    /// Shows all models of the engine with this key.
    More(String, usize),
    Remove(Source),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Head {
    pub name: String,
    /// The engine whose logo it has.
    pub of: Option<Pick>,
    pub end: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub pick: Pick,
    pub name: String,
    /// The engine, on a row that is not under its heading.
    pub from: String,
    pub default: bool,
    pub now: bool,
    /// `None` where a star makes no sense.
    pub star: Option<bool>,
}

impl Row {
    /// What Narrator reads.
    pub fn words(&self) -> String {
        match self {
            Self::Head(head) => head.name.clone(),
            Self::Note(words) => words.clone(),
            Self::More(_, count) => format!("Show all {count} models"),
            Self::Remove(source) => format!("Remove {} from this list", source.name),
            Self::Model(line) => {
                let mut words = line.name.clone();
                if !line.from.is_empty() {
                    words += &format!(", {}", line.from);
                }
                for (is, word) in [
                    (line.default, ", default"),
                    (line.now, ", in use"),
                    (line.star == Some(true), ", starred"),
                ] {
                    words += if is { word } else { "" };
                }
                words
            }
        }
    }

    pub fn can_press(&self) -> bool {
        !matches!(self, Self::Head(_) | Self::Note(_))
    }
}

/// What an engine is good for, and where a request goes.
fn about(source: &Source) -> String {
    match &*source.engine {
        "strata" => "Runs big models from its own list on your graphics card.".into(),
        "llama.cpp" => "Runs any model file that ends in .gguf, such as LFM 3.".into(),
        "unsloth" => "Runs the models you have in Unsloth.".into(),
        "magnitude" => "Runs most model files that end in .gguf, such as Gemma 4.".into(),
        "radiance" => "It only runs on Linux for now.".into(),
        "other" if source.address.is_empty() => "An engine on this PC.".into(),
        "other" => format!("Your own engine, at {}.", source.address),
        "claude code" => "Uses your Claude plan. Requests go to Anthropic.".into(),
        "codex" => "Uses your ChatGPT plan. Requests go to OpenAI.".into(),
        "cli" => format!(
            "Runs {}. Requests go to the service it uses.",
            source.address
        ),
        "claude api" => "You pay for each request. The key is in ECHO_CLAUDE_KEY.".into(),
        "openai api" => "You pay for each request. The key is in ECHO_OPENAI_KEY.".into(),
        "mistral api" => "You pay for each request. The key is in MISTRAL_API_KEY.".into(),
        _ => "Any service that talks like OpenAI's. The key is in ECHO_CLOUD_KEY.".into(),
    }
}

impl Menu {
    pub fn side(&self) -> Vec<Side> {
        let mut side = vec![Side::None {
            name: self.slot.none().1.into(),
            now: self.now.is_none(),
        }];
        if !self.starred_rows().is_empty() {
            side.push(Side::Starred);
        }
        let groups: [(&str, &[Kind], Option<Kind>); 3] = [
            ("On this PC", &[Kind::Local, Kind::Own], Some(Kind::Own)),
            (
                "With your plan",
                &[Kind::Program, Kind::Added],
                Some(Kind::Added),
            ),
            ("With an API key", &[Kind::Key], None),
        ];
        for (name, kinds, add) in groups {
            side.push(Side::Head(name.into()));
            let of = self.listed.iter();
            let of = of.filter(|listed| kinds.contains(&listed.source.kind));
            side.extend(of.map(|listed| {
                let source = listed.source.clone();
                Side::Engine(Engine {
                    now: self.now.as_ref().is_some_and(|now| uses(now, &source)),
                    runs: matches!(source.kind, Kind::Local | Kind::Own)
                        && listed.answer == Answer::Ready,
                    missing: listed.answer == Answer::Missing,
                    source,
                })
            }));
            side.extend(add.map(Side::Add));
        }
        side
    }

    /// The page to open with: what is used now, or else what runs.
    pub fn start(&self) -> String {
        let side = self.side();
        let engine = |fits: fn(&Engine) -> bool| {
            side.iter()
                .find(|side| matches!(side, Side::Engine(engine) if fits(engine)))
        };
        let start = engine(|engine| engine.now)
            .or(engine(|engine| engine.runs))
            .or(engine(|_| true));
        start.and_then(Side::place).unwrap_or_default()
    }

    fn line(&self, source: &Source, model: &Model, starred_part: bool) -> Line {
        let pick = source.pick(&model.id);
        Line {
            name: model.name.clone(),
            from: if starred_part {
                source.name.clone()
            } else {
                String::new()
            },
            default: model.default && !starred_part,
            now: self.now.as_ref() == Some(&pick),
            star: Some(self.starred.contains(&pick)),
            pick,
        }
    }

    /// The models at `place`, or those of every engine that fit the search.
    /// `all_of` are the keys of engines whose long list is shown whole.
    pub fn rows(&self, place: &str, query: &str, all_of: &[String]) -> Vec<Row> {
        let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
        let mut rows = Vec::new();
        if !words.is_empty() {
            for listed in &self.listed {
                self.found_rows(listed, &words, &mut rows);
            }
            if rows.is_empty() {
                rows.push(Row::Note("No model has these words.".into()));
            }
        } else if place == STARRED {
            rows.push(Row::Head(Head {
                name: "Starred".into(),
                of: None,
                end: String::new(),
            }));
            rows.extend(self.starred_rows());
        } else if let Some(listed) = self.listed.iter().find(|l| l.source.key() == place) {
            self.page_rows(listed, all_of.contains(&listed.source.key()), &mut rows);
        }
        rows
    }

    fn starred_rows(&self) -> Vec<Row> {
        let found = self.starred.iter().filter_map(|pick| {
            let listed = self.listed.iter().find(|l| uses(pick, &l.source))?;
            let model = listed.models.iter().find(|model| model.id == pick.model)?;
            Some(Row::Model(self.line(&listed.source, model, true)))
        });
        found.collect()
    }

    fn found_rows(&self, listed: &Listed, words: &[String], rows: &mut Vec<Row>) {
        let source = &listed.source;
        if listed.answer == Answer::Missing {
            return;
        }
        let fits = |model: &&Model| {
            let text = format!("{} {} {}", source.name, model.name, model.id).to_lowercase();
            words.iter().all(|word| text.contains(word))
        };
        let models = listed.models.iter().filter(fits).take(FOUND);
        let models = models.map(|model| Row::Model(self.line(source, model, false)));
        let mut models = models.peekable();
        if models.peek().is_some() {
            rows.push(Row::Head(Head {
                name: source.name.clone(),
                of: Some(source.pick("")),
                end: String::new(),
            }));
            rows.extend(models);
        }
    }

    fn page_rows(&self, listed: &Listed, all: bool, rows: &mut Vec<Row>) {
        let Listed {
            source,
            models,
            answer,
        } = listed;
        let on_pc = matches!(source.kind, Kind::Local | Kind::Own);
        rows.push(Row::Head(Head {
            name: source.name.clone(),
            of: Some(source.pick("")),
            end: match answer {
                Answer::Ready if on_pc => "Running",
                Answer::Asking => "Looking for models",
                Answer::Off => "Not running",
                Answer::Missing => "Not on this PC",
                _ => "",
            }
            .into(),
        }));
        rows.push(Row::Note(about(source)));
        match answer {
            Answer::Missing => {
                let how = "Install it and sign in. Then its models show here.";
                rows.push(Row::Note(how.into()));
                return;
            }
            Answer::Off if models.is_empty() => {
                let how = "Start it, then open this menu again. Its models show here.";
                rows.push(Row::Note(how.into()));
            }
            Answer::Off => {
                let how = "It had these models the last time. Start it before you use Echo.";
                rows.push(Row::Note(how.into()));
            }
            Answer::Failed(why) if on_pc => rows.push(Row::Note(why.clone())),
            Answer::Failed(why) => rows.push(Row::Note(format!("It did not answer: {why}"))),
            Answer::Ready | Answer::Asking => {}
        }
        let now = self.now.as_ref().filter(|now| uses(now, source));
        let is_now = |model: &Model| now.is_some_and(|now| now.model == model.id);
        // One that was typed, or that the engine lost since.
        let typed = now.filter(|now| !now.model.is_empty() && !models.iter().any(is_now));
        if let Some(now) = typed {
            let model = Model {
                id: now.model.clone(),
                name: now.model.clone(),
                default: false,
            };
            rows.push(Row::Model(self.line(source, &model, false)));
        }
        // Not for the sake of two more rows.
        let most = match all || models.len() <= FIRST + 2 {
            true => models.len(),
            false => FIRST,
        };
        // The one in use and the default stay in sight.
        let first = |model: &&Model| model.default || is_now(model);
        let mut order: Vec<&Model> = models.iter().collect();
        if most < models.len() {
            order.sort_by_key(|model| !first(model));
        }
        let shown = order.iter().take(most);
        rows.extend(shown.map(|model| Row::Model(self.line(source, model, false))));
        if most < models.len() {
            rows.push(Row::More(source.key(), models.len()));
        }
        let plain = |name: &str| {
            Row::Model(Line {
                star: None,
                ..self.line(
                    source,
                    &Model {
                        id: String::new(),
                        name: name.into(),
                        default: false,
                    },
                    false,
                )
            })
        };
        if has_address(&source.engine) {
            rows.push(plain(match source.kind {
                Kind::Own => "Type the model's name",
                _ => "Type an address and a model",
            }));
        } else if models.is_empty() && *answer == Answer::Ready {
            // It works, but has nothing to choose.
            rows.push(plain("Its own model"));
        }
        if matches!(source.kind, Kind::Added | Kind::Own) {
            rows.push(Row::Remove(source.clone()));
        }
    }
}

fn uses(pick: &Pick, source: &Source) -> bool {
    (&pick.engine, &pick.address) == (&source.engine, &source.address)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(name: &str, engine: &str, address: &str, kind: Kind) -> Source {
        Source {
            name: name.into(),
            engine: engine.into(),
            address: address.into(),
            kind,
        }
    }

    fn model(id: &str, default: bool) -> Model {
        Model {
            id: id.into(),
            name: id.to_uppercase(),
            default,
        }
    }

    fn menu() -> Menu {
        let many = (0..30).map(|n| model(&format!("m{n}"), n == 20)).collect();
        let tool = source("Tool", "cli", "tool acp", Kind::Added);
        let claude = source("Claude Code", "claude code", "", Kind::Program);
        let codex = source("Codex", "codex", "", Kind::Program);
        let mine = source("Mine", "other", "http://127.0.0.1:9", Kind::Own);
        let strata = source("Strata", "strata", "", Kind::Local);
        let listed = |source, models, answer| Listed {
            source,
            models,
            answer,
        };
        Menu {
            slot: Slot::Bigger,
            now: Some(tool.pick("m25")),
            starred: vec![claude.pick("opus"), claude.pick("gone")],
            listed: vec![
                listed(strata, vec![], Answer::Off),
                listed(mine, vec![model("fp8", false)], Answer::Ready),
                listed(claude, vec![model("opus", true)], Answer::Ready),
                listed(codex, vec![model("luna", false)], Answer::Missing),
                listed(tool, many, Answer::Ready),
            ],
        }
    }

    fn words(rows: &[Row]) -> String {
        let words: Vec<String> = rows.iter().map(Row::words).collect();
        words.join("|")
    }

    #[test]
    fn engines_stand_on_the_left() {
        let mut menu = menu();
        let side = |menu: &Menu| {
            let words: Vec<String> = menu.side().iter().map(Side::words).collect();
            words.join("|")
        };
        let expected = "Off|Starred|On this PC|Strata|Mine, running|Add your own\
            |With your plan|Claude Code|Codex, not on this PC|Tool, in use|Add a CLI\
            |With an API key";
        assert_eq!(side(&menu), expected);
        assert_eq!(menu.start(), "cli tool acp");
        menu.now = None;
        assert!(side(&menu).starts_with("Off, in use|"));
        assert_eq!(menu.start(), "other http://127.0.0.1:9", "it runs");
        menu.listed[1].answer = Answer::Off;
        assert_eq!(menu.start(), "strata");
    }

    #[test]
    fn a_long_list_is_cut_short() {
        let rows = menu().rows("cli tool acp", "", &[]);
        let expected = "Tool|Runs tool acp. Requests go to the service it uses.\
            |M20, default|M25, in use|M0|M1|M2|M3|M4|M5|Show all 30 models\
            |Remove Tool from this list";
        assert_eq!(words(&rows), expected);
        let all = menu().rows("cli tool acp", "", &["cli tool acp".into()]);
        assert_eq!(all.len(), rows.len() + 30 - FIRST - 1);
        let starred = words(&menu().rows(STARRED, "", &[]));
        assert_eq!(starred, "Starred|OPUS, Claude Code, starred");
    }

    #[test]
    fn a_search_looks_at_every_engine() {
        let search = |query: &str| words(&menu().rows("strata", query, &[]));
        assert_eq!(search("tool m2 5"), "Tool|M25, in use", "every word fits");
        assert_eq!(search("mine"), "Mine|FP8");
        assert_eq!(search("luna"), "No model has these words.");
    }

    #[test]
    fn an_engine_that_is_off_says_what_to_do() {
        let mut menu = menu();
        let strata = "Strata|Runs big models from its own list on your graphics card.|";
        let rows = words(&menu.rows("strata", "", &[]));
        let off = "Start it, then open this menu again. Its models show here.";
        let typed = "Type an address and a model";
        assert_eq!(rows, format!("{strata}{off}|{typed}"));
        // A model that was typed stays in sight.
        menu.now = Some(menu.listed[0].source.pick("mini"));
        menu.listed[0].answer = Answer::Failed("no".into());
        let rows = words(&menu.rows("strata", "", &[]));
        let said = "no|mini, in use";
        assert_eq!(rows, format!("{strata}{said}|{typed}"));
    }

    #[test]
    fn a_program_without_a_list_still_works() {
        let mut menu = menu();
        menu.listed[2].models.clear();
        let rows = |menu: &Menu| words(&menu.rows("claude code", "", &[]));
        assert!(rows(&menu).ends_with("|Its own model"));
        menu.listed[2].answer = Answer::Failed("no".into());
        assert!(rows(&menu).ends_with("|It did not answer: no"));
    }
}
