//! What Echo's models are picked from: engines on this PC, programs with their
//! own lists, and services with a key.

use crate::Store;
use ai_cli::{command_words, Cli, Model, KNOWN};
use settings::{
    cloud_models, default_cloud_model, find_cloud_model, model_for_engine, SettingValue,
    ECHO_BIG_ENGINE, ECHO_BIG_ENGINE_OFF, ECHO_BIG_MODEL, ECHO_BIG_URL, ECHO_CLIS, ECHO_ENGINE,
    ECHO_ENGINES, ECHO_ENGINE_FROM_FILE, ECHO_ENGINE_URL, ECHO_FAVORITES, ECHO_MODEL,
};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// One of the two models Echo thinks with, as three settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    Quick,
    Bigger,
}

impl Slot {
    /// The engine, its address and its model.
    pub fn keys(self) -> [&'static str; 3] {
        match self {
            Self::Quick => [ECHO_ENGINE, ECHO_ENGINE_URL, ECHO_MODEL],
            Self::Bigger => [ECHO_BIG_ENGINE, ECHO_BIG_URL, ECHO_BIG_MODEL],
        }
    }

    pub fn of(key: &str) -> Option<Self> {
        [Self::Quick, Self::Bigger]
            .into_iter()
            .find(|slot| slot.keys().contains(&key))
    }

    /// The choice that is no engine, and what it means.
    pub fn none(self) -> (&'static str, &'static str) {
        match self {
            Self::Quick => (ECHO_ENGINE_FROM_FILE, "Echo's default"),
            Self::Bigger => (ECHO_BIG_ENGINE_OFF, "Off"),
        }
    }
}

/// A model, and what runs it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Pick {
    pub engine: String,
    /// The command of a program, or the address of another engine.
    pub address: String,
    pub model: String,
}

/// Where models come from: one heading in the menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    pub name: String,
    pub engine: String,
    pub address: String,
    pub kind: Kind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A program that tells its own models.
    Program,
    /// The same, added by the person.
    Added,
    /// A service that needs an API key.
    Key,
    /// An engine on this PC that LyfeOS knows.
    Local,
    /// Any other engine on this PC, added by the person.
    Own,
}

/// Engines with an address. The last one is not on this PC.
const WITH_ADDRESS: &[(&str, &str)] = &[
    ("Strata", "strata"),
    ("llama.cpp", "llama.cpp"),
    ("Unsloth", "unsloth"),
    ("Magnitude", "magnitude"),
    ("Radiance", "radiance"),
    ("Your own engine", "other"),
    ("Another service", "other api"),
];

impl Source {
    fn new(name: &str, engine: &str, address: &str, kind: Kind) -> Self {
        Self {
            name: name.into(),
            engine: engine.into(),
            address: address.into(),
            kind,
        }
    }

    pub fn cli(&self) -> Option<Cli> {
        match &*self.engine {
            "claude code" => Some(Cli::ClaudeCode),
            "codex" => Some(Cli::Codex),
            "cli" => Some(Cli::Acp(self.address.clone())),
            _ => None,
        }
    }

    pub fn pick(&self, model: &str) -> Pick {
        Pick {
            engine: self.engine.clone(),
            address: self.address.clone(),
            model: model.into(),
        }
    }

    /// The name its list is kept under.
    pub fn key(&self) -> String {
        list_key(&self.engine, &self.address)
    }
}

fn list_key(engine: &str, address: &str) -> String {
    format!("{engine} {address}").trim_end().into()
}

/// The setting that holds what a person added: programs or engines.
pub fn added_key(kind: Kind) -> &'static str {
    match kind {
        Kind::Own => ECHO_ENGINES,
        _ => ECHO_CLIS,
    }
}

/// What a person added, as name and command, or name and address.
fn added(store: &mut Store, kind: Kind) -> Vec<(String, String)> {
    strings(store, added_key(kind))
        .iter()
        .filter_map(|line| line.split_once(" = "))
        .map(|(name, command)| (name.trim().into(), command.trim().into()))
        .collect()
}

fn strings(store: &mut Store, key: &str) -> Vec<String> {
    match store.get(key) {
        Ok(SettingValue::StringList(items)) => items,
        _ => Vec::new(),
    }
}

/// Everything to pick from, engines on this PC first. Claude Code and Codex are
/// listed even when they are missing, so that it is clear they would work.
pub fn sources(store: &mut Store, slot: Slot, installed: impl Fn(&Cli) -> bool) -> Vec<Source> {
    let other = match slot {
        Slot::Quick => Slot::Bigger,
        Slot::Bigger => Slot::Quick,
    };
    // An address that was typed goes along with its engine, in both slots.
    let used: Vec<Pick> = [slot, other]
        .into_iter()
        .filter_map(|slot| picked(store, slot))
        .collect();
    let with_address = |engine: &str, kind| {
        let name = source_name(engine, "");
        let used = used.iter().find(|pick| pick.engine == engine);
        Source::new(&name, engine, used.map_or("", |pick| &pick.address), kind)
    };
    let mut all: Vec<Source> = ["strata", "llama.cpp", "unsloth", "magnitude", "radiance"]
        .map(|engine| with_address(engine, Kind::Local))
        .into();
    let own = added(store, Kind::Own);
    all.extend(
        own.iter()
            .map(|(name, address)| Source::new(name, "other", address, Kind::Own)),
    );
    // One in use that is not on the list, or not any more.
    let now = used.first().filter(|_| picked(store, slot).is_some());
    if let Some(now) = now.filter(|now| now.engine == "other") {
        if own.iter().all(|(_, address)| *address != now.address) {
            all.push(with_address("other", Kind::Local));
        }
    }
    all.push(Source::new("Claude Code", "claude code", "", Kind::Program));
    all.push(Source::new("Codex", "codex", "", Kind::Program));
    let mine = added(store, Kind::Added);
    all.extend(
        KNOWN
            .iter()
            .filter(|known| mine.iter().all(|(_, command)| command != known.command))
            .filter(|known| installed(&Cli::Acp(known.command.into())))
            .map(|known| Source::new(known.name, "cli", known.command, Kind::Program)),
    );
    all.extend(
        mine.iter()
            .map(|(name, command)| Source::new(name, "cli", command, Kind::Added)),
    );
    for (name, engine) in [
        ("Claude API", "claude api"),
        ("OpenAI API", "openai api"),
        ("Mistral API", "mistral api"),
    ] {
        all.push(Source::new(name, engine, "", Kind::Key));
    }
    all.push(with_address("other api", Kind::Key));
    all
}

/// What runs a model, as the person calls it.
pub fn engine_name(store: &mut Store, pick: &Pick) -> String {
    let kind = match &*pick.engine {
        "other" => Kind::Own,
        "cli" => Kind::Added,
        _ => return source_name(&pick.engine, &pick.address),
    };
    let mut mine = added(store, kind).into_iter();
    match mine.find(|(_, address)| *address == pick.address) {
        Some((name, _)) => name,
        None => source_name(&pick.engine, &pick.address),
    }
}

/// What the programs said their models are, kept beside the settings so that
/// the menu is there at once.
#[derive(Default)]
pub struct Lists {
    file: PathBuf,
    lists: BTreeMap<String, Vec<Model>>,
}

impl Lists {
    pub fn open(config: &Path) -> Self {
        let file = config.with_file_name("models.txt");
        let text = std::fs::read_to_string(&file).unwrap_or_default();
        let mut lists = BTreeMap::<String, Vec<Model>>::new();
        for line in text.lines() {
            // Anything else is an old or broken line: the program is asked again.
            if let [key, id, name, default] = *line.split('\t').collect::<Vec<_>>() {
                lists.entry(key.into()).or_default().push(Model {
                    id: id.into(),
                    name: name.into(),
                    default: default == "default",
                });
            }
        }
        Self { file, lists }
    }

    pub fn keep(&mut self, source: &Source, models: Vec<Model>) {
        self.lists.insert(source.key(), models);
        let clean = |text: &str| text.replace(['\t', '\n', '\r'], " ");
        let mut text = String::new();
        for (key, models) in &self.lists {
            for model in models {
                let default = if model.default { "default" } else { "" };
                let (key, id, name) = (clean(key), clean(&model.id), clean(&model.name));
                text += &format!("{key}\t{id}\t{name}\t{default}\n");
            }
        }
        // Only a copy: the programs are asked again next time.
        let _ = std::fs::write(&self.file, text);
    }

    /// The models of a source. The ones built in stand in until its program
    /// has answered once.
    pub fn of(&self, engine: &str, address: &str) -> Vec<Model> {
        if let Some(list) = self.lists.get(&list_key(engine, address)) {
            return list.clone();
        }
        let default = default_cloud_model(engine);
        cloud_models(engine)
            .iter()
            .map(|model| Model {
                id: model.id.into(),
                name: full_name(model.id),
                default: default == Some(*model),
            })
            .collect()
    }

    /// The model Echo uses now, as a person calls it.
    pub fn name_of(&self, pick: &Pick) -> String {
        let models = self.of(&pick.engine, &pick.address);
        let listed = models.iter().find(|model| model.id == pick.model);
        if let Some(model) = listed {
            return model.name.clone();
        }
        if !pick.model.is_empty() {
            return match has_address(&pick.engine) {
                true => file_name(&pick.model),
                false => full_name(&pick.model),
            };
        }
        // Echo's own default for this engine, or else the program's.
        let own = default_cloud_model(&pick.engine).map(|model| model.id);
        let own = models.iter().find(|model| Some(&*model.id) == own);
        match own.or(models.iter().find(|model| model.default)) {
            Some(model) => model.name.clone(),
            None => source_name(&pick.engine, &pick.address),
        }
    }
}

fn source_name(engine: &str, address: &str) -> String {
    let known = KNOWN.iter().find(|known| known.command == address);
    match (engine, known) {
        ("cli", Some(known)) => known.name.into(),
        ("cli", None) => command_words(address)
            .into_iter()
            .next()
            .unwrap_or_default(),
        _ => match WITH_ADDRESS.iter().find(|(_, id)| *id == engine) {
            Some((name, _)) => (*name).into(),
            None => crate::choice_name("", engine),
        },
    }
}

/// Engines on this PC often name a model by its path, or by who made it.
pub(crate) fn file_name(id: &str) -> String {
    let name = id.rsplit(['/', '\\']).next().unwrap_or(id);
    let name = name.strip_suffix(".gguf").unwrap_or(name);
    if name.is_empty() { id } else { name }.into()
}

/// `claude-opus-5-6` is Claude Opus 5.6, and `gpt-6-luna` is GPT-6-Luna.
fn full_name(id: &str) -> String {
    let capital = |word: &str| {
        let mut letters = word.chars();
        let first = letters.next().into_iter().flat_map(char::to_uppercase);
        first.chain(letters).collect::<String>()
    };
    if let Some(rest) = id.strip_prefix("claude-") {
        let (family, version) = rest.split_once('-').unwrap_or((rest, ""));
        let name = format!("Claude {} {}", capital(family), version.replace('-', "."));
        return name.trim_end().into();
    }
    if let Some(rest) = id.strip_prefix("gpt-") {
        let words: Vec<String> = rest.split('-').map(capital).collect();
        return format!("GPT-{}", words.join("-"));
    }
    match find_cloud_model(id) {
        Some(model) if model.id.starts_with("mistral") => model.name.into(),
        // Claude Code's short names.
        Some(model) => format!("Claude {}", model.name),
        None => id.into(),
    }
}

/// What a slot uses now. `None` when it uses no engine of its own.
pub fn picked(store: &mut Store, slot: Slot) -> Option<Pick> {
    let mut text = |key: &str| match store.get(key) {
        Ok(SettingValue::String(text)) => text,
        _ => String::new(),
    };
    let [engine, address, model] = slot.keys().map(&mut text);
    if engine.is_empty() || engine == slot.none().0 {
        return None;
    }
    let model = model_for_engine(&engine, &model);
    Some(Pick {
        // Left over from another engine, it means nothing to this one.
        address: if has_address(&engine) || engine == "cli" {
            address
        } else {
            String::new()
        },
        engine,
        model,
    })
}

/// Engines whose address and model can be typed.
pub fn has_address(engine: &str) -> bool {
    WITH_ADDRESS.iter().any(|(_, id)| *id == engine)
}

/// The settings to change for a pick, in order.
pub fn changes(
    store: &mut Store,
    slot: Slot,
    pick: Option<&Pick>,
) -> Vec<(&'static str, SettingValue)> {
    let [engine, address, model] = slot.keys();
    let to = match pick {
        None => return vec![(engine, slot.none().0.into())],
        Some(pick) => pick.clone(),
    };
    let all = [
        (address, to.address),
        (model, to.model),
        (engine, to.engine),
    ];
    all.into_iter()
        .map(|(key, value)| (key, SettingValue::from(value)))
        .filter(|(key, value)| store.get(key).ok().as_ref() != Some(value))
        .collect()
}

fn line(pick: &Pick) -> String {
    format!("{} | {} | {}", pick.engine, pick.address, pick.model)
}

pub fn favorites(store: &mut Store) -> Vec<Pick> {
    strings(store, ECHO_FAVORITES)
        .iter()
        .filter_map(|line| {
            let mut parts = line.splitn(3, " | ").map(str::to_owned);
            Some(Pick {
                engine: parts.next()?,
                address: parts.next()?,
                model: parts.next()?,
            })
        })
        .collect()
}

/// The list of starred models with this one put in or taken out.
pub fn star(store: &mut Store, pick: &Pick) -> SettingValue {
    let mut lines = strings(store, ECHO_FAVORITES);
    let this = line(pick);
    let before = lines.len();
    lines.retain(|line| *line != this);
    if lines.len() == before {
        lines.push(this);
    }
    SettingValue::StringList(lines)
}

/// What was added of this kind, with one more. A name is used once.
pub fn add(store: &mut Store, source: &Source) -> Result<SettingValue, String> {
    let (name, address) = (source.name.trim(), source.address.trim());
    if name.is_empty() || address.is_empty() {
        return Err("Fill in both boxes.".into());
    }
    if name.contains('=') {
        return Err("A name cannot have = in it.".into());
    }
    let mine = added(store, source.kind);
    if mine.iter().any(|(n, a)| n == name || a == address) {
        return Err("This one is in the list already.".into());
    }
    let mut lines = strings(store, added_key(source.kind));
    lines.push(format!("{name} = {address}"));
    Ok(SettingValue::StringList(lines))
}

/// What was added of this kind, without this one.
pub fn remove(store: &mut Store, source: &Source) -> SettingValue {
    let mut lines = strings(store, added_key(source.kind));
    lines.retain(|line| {
        line.split_once(" = ")
            .is_none_or(|(_, address)| address.trim() != source.address)
    });
    SettingValue::StringList(lines)
}
