use ai_cli::Model;
use settings::{SettingRule, SettingValue};
use settings_app::models::{Kind, Lists, Pick, Slot};
use settings_app::prefs::{Call, Pretend, Where};
use settings_app::{
    choice_name, describe, models, open_store, parse, schemas, search, show, Found, Store, PAGES,
};
use std::collections::HashSet;

fn open(config: &std::path::Path) -> Result<Store, String> {
    open_store(config, Box::new(Pretend::default()))
}

fn first(query: &str) -> String {
    match search(query, &schemas()).first() {
        Some(Found::Setting(schema)) => schema.key().to_owned(),
        Some(Found::Page(page)) => page.address.to_owned(),
        None => String::new(),
    }
}

#[test]
fn every_setting_has_a_name_and_every_page_is_listed_once() {
    let mut names = HashSet::new();
    for schema in schemas() {
        let name = describe(schema.key()).name;
        assert_ne!(name, schema.key(), "add a name for this setting");
        assert!(names.insert(name), "{}", schema.key());
    }
    let mut addresses = HashSet::new();
    for page in PAGES {
        assert!(addresses.insert(page.address), "{}", page.address);
    }
}

#[test]
fn one_box_finds_settings_and_windows_pages() {
    assert_eq!(first("theme of"), "appearance.theme");
    assert_eq!(first("extensions"), "windows.files.endings");
    assert_eq!(first("acceleration"), "windows.mouse.precision");
    assert_eq!(first("sunset"), "appearance.dark_when");
    assert_eq!(first("clipboard shortcut"), "clipboard.hotkey");
    assert_eq!(first("bluetooth"), "bluetooth");
    assert_eq!(first("wallpaper"), "personalization-background");
    assert_eq!(first("Uninstall"), "appsfeatures");
    assert_eq!(first("zzz"), "");
    assert_eq!(search("", &schemas()).len(), schemas().len() + PAGES.len());
}

#[test]
fn default_values_read_back_as_shown() {
    for schema in schemas() {
        let text = show(schema.key(), schema.default_value());
        assert_eq!(parse(&schema, &text).as_ref(), Ok(schema.default_value()));
        if let SettingRule::Choice { options } = schema.rule() {
            let names: HashSet<_> = options
                .iter()
                .map(|o| choice_name(schema.key(), o))
                .collect();
            assert_eq!(names.len(), options.len(), "{}", schema.key());
        }
    }
}

#[test]
fn sizes_and_times_are_typed_as_people_say_them() {
    let schemas = schemas();
    let read = |key: &str, text: &str| {
        let schema = schemas.iter().find(|schema| schema.key() == key).unwrap();
        parse(schema, text)
    };
    let size = "clipboard.retention.max_entry_bytes";
    assert_eq!(read(size, "8 mb"), Ok(SettingValue::Integer(8 << 20)));
    assert!(read(size, "8 days").is_err());
    assert!(read(size, "9999999999999 GB").is_err());
    let quiet = "notifications.quiet_hours.start_minute";
    assert_eq!(read(quiet, "21:30"), Ok(SettingValue::Integer(1290)));
    assert!(read(quiet, "25:00").is_err());
}

#[test]
fn changes_are_kept_between_openings_and_undone() {
    let folder = tempfile::tempdir().unwrap();
    let config = folder.path().join("config.json");
    open(&config)
        .unwrap()
        .set("appearance.theme", "dark".into(), Default::default())
        .unwrap();
    let mut store = open(&config).unwrap();
    assert_eq!(store.record_outside_changes().unwrap(), 0);
    let id = store.open_changes().next().unwrap().id;
    store.undo(id, Default::default()).unwrap();
    let mut store = open(&config).unwrap();
    assert_eq!(store.get("appearance.theme").unwrap(), "system".into());
    assert_eq!(store.open_changes().count(), 0);
}

#[test]
fn a_pasted_pet_code_joins_the_choices() {
    let folder = tempfile::tempdir().unwrap();
    let mut store = open(&folder.path().join("config.json")).unwrap();
    let code = format!("PET1|Dot|{0}|{0}", "4".repeat(256));
    let chosen = |store: &mut settings_app::Store| match store.get("jarvis.pill.companion") {
        Ok(SettingValue::String(id)) => settings_app::pet_name(&id),
        other => panic!("{other:?}"),
    };

    settings_app::adopt(&mut store, &format!(" {code}\n")).unwrap();
    assert_eq!(chosen(&mut store), "Dot");
    settings_app::adopt(&mut store, "mochi").unwrap();
    assert_eq!(chosen(&mut store), "Mochi the cat");
    settings_app::adopt(&mut store, "dot").unwrap();
    assert_eq!(chosen(&mut store), "Dot");
    assert!(settings_app::adopt(&mut store, &code[..300]).is_err());
    assert!(settings_app::adopt(&mut store, "dinosaur").is_err());
    let mine = store.get("jarvis.pill.my_pets").unwrap();
    assert_eq!(mine, SettingValue::StringList(vec![code]), "kept once");
}

#[test]
fn choices_in_windows_are_changed_and_undone() {
    let folder = tempfile::tempdir().unwrap();
    let config = folder.path().join("config.json");
    let mut windows = Pretend::default();
    // Dark mode is a 0 in Windows, and a number nobody knows is left alone.
    windows.0.insert(Where::Call(Call::LightOrDark), 0);
    windows.0.insert(Where::Call(Call::WheelLines), u32::MAX);
    let mut store = open_store(&config, Box::new(windows)).unwrap();
    assert_eq!(store.get("windows.look.mode").unwrap(), "Dark".into());
    assert_eq!(store.get("windows.mouse.lines").unwrap(), 3.into());
    assert_eq!(store.get("windows.files.endings").unwrap(), false.into());

    // What was chosen in Windows before is not a change made here.
    assert_eq!(store.record_outside_changes().unwrap(), 0);
    let done = store.set("windows.files.endings", true.into(), Default::default());
    assert!(done.unwrap().is_success());
    assert_eq!(store.get("windows.files.endings").unwrap(), true.into());
    let id = store.open_changes().next().unwrap().id;
    store.undo(id, Default::default()).unwrap();
    assert_eq!(store.get("windows.files.endings").unwrap(), false.into());

    let wrong = store.set("windows.mouse.speed", 21.into(), Default::default());
    assert!(wrong.is_err(), "Windows has no speed 21");
    // None of it is in the file that LyfeOS apps share.
    let shared = std::fs::read_to_string(&config).unwrap_or_default();
    assert!(!shared.contains("windows."));
}

#[test]
fn a_model_is_picked_with_what_runs_it() {
    let folder = tempfile::tempdir().unwrap();
    let config = folder.path().join("config.json");
    let store = &mut open(&config).unwrap();
    let mut lists = Lists::open(&config);
    let pick = |engine: &str, address: &str, model: &str| Pick {
        engine: engine.into(),
        address: address.into(),
        model: model.into(),
    };
    let choose = |store: &mut Store, slot, pick: Option<&Pick>| {
        for (key, value) in models::changes(store, slot, pick) {
            store.set(key, value, Default::default()).unwrap();
        }
    };
    let (quick, bigger) = (Slot::Quick, Slot::Bigger);
    assert_eq!(models::picked(store, quick), None);
    let api = pick("claude api", "", "claude-sonnet-5-6");
    choose(store, quick, Some(&api));
    assert_eq!(models::picked(store, quick), Some(api.clone()));
    assert_eq!(lists.name_of(&api), "Claude Sonnet 5.6");
    assert_eq!(models::changes(store, quick, Some(&api)), []);
    assert_eq!(models::picked(store, bigger), None);

    // An added program: its command goes along, and away with the next pick.
    let source = |name: &str, engine: &str, address: &str, kind| models::Source {
        name: name.into(),
        engine: engine.into(),
        address: address.into(),
        kind,
    };
    let tool = |name: &str, command: &str| source(name, "cli", command, Kind::Added);
    let mine = models::add(store, &tool(" My tool ", "tool acp")).unwrap();
    store.set("echo.clis", mine, Default::default()).unwrap();
    assert!(models::add(store, &tool("My tool", "x")).is_err());
    assert!(models::add(store, &tool("Other", "tool acp")).is_err());
    let all = models::sources(store, bigger, |_| false);
    let added = all.iter().find(|source| source.kind == Kind::Added);
    let added = added.unwrap();
    choose(store, bigger, Some(&added.pick("sonnet")));
    assert_eq!(
        models::picked(store, bigger),
        Some(pick("cli", "tool acp", "sonnet"))
    );
    lists.keep(
        added,
        vec![Model {
            id: "sonnet".into(),
            name: "Its\tSonnet".into(),
            default: true,
        }],
    );
    let lists = Lists::open(&config);
    assert_eq!(lists.name_of(&added.pick("sonnet")), "Its Sonnet");
    assert_eq!(lists.name_of(&added.pick("")), "Its Sonnet");
    let codex = pick("codex", "", "gpt-6.3-astra");
    choose(store, bigger, Some(&codex));
    assert_eq!(models::picked(store, bigger), Some(codex));
    assert_eq!(store.get("echo.big_url").unwrap(), "".into());

    // An address that was typed stays with its engine, in both slots.
    let local = pick("llama.cpp", "http://127.0.0.1:9", "m/lfm3.gguf");
    choose(store, quick, Some(&local));
    assert_eq!(lists.name_of(&local), "lfm3");
    for slot in [quick, bigger] {
        let all = models::sources(store, slot, |_| false);
        let llama = all.iter().find(|source| source.engine == "llama.cpp");
        assert_eq!(llama.unwrap().pick("m/lfm3.gguf"), local);
    }

    // An engine of the person's own has its own name.
    let cuda = source("CUDA box", "other", "http://127.0.0.1:7", Kind::Own);
    choose(store, bigger, Some(&cuda.pick("big")));
    let names = |store: &mut Store| {
        let all = models::sources(store, bigger, |_| false).into_iter();
        let own = all.filter(|source| source.engine == "other");
        own.map(|source| source.name).collect::<Vec<_>>()
    };
    assert_eq!(names(store), ["Your own engine"]);
    let mine = models::add(store, &cuda).unwrap();
    store.set("echo.engines", mine, Default::default()).unwrap();
    assert_eq!(names(store), ["CUDA box"]);
    assert_eq!(models::engine_name(store, &cuda.pick("big")), "CUDA box");
    let none = SettingValue::StringList(Vec::new());
    assert_eq!(models::remove(store, &cuda), none);
    choose(store, quick, None);
    assert_eq!(models::picked(store, quick), None);

    // Stars come and go, and removing a program takes only that one.
    let stars = models::star(store, &api);
    let star = |store: &mut Store, stars| {
        let set = store.set("echo.favorite_models", stars, Default::default());
        assert!(set.unwrap().is_success());
    };
    star(store, stars);
    assert_eq!(models::favorites(store), std::slice::from_ref(&api));
    let stars = models::star(store, &api);
    star(store, stars);
    assert_eq!(models::favorites(store), []);
    let none = SettingValue::StringList(Vec::new());
    assert_eq!(models::remove(store, &tool("", "tool acp")), none);
}

#[test]
fn programs_on_the_pc_are_offered_by_themselves() {
    let folder = tempfile::tempdir().unwrap();
    let store = &mut open(&folder.path().join("config.json")).unwrap();
    let names = |all: Vec<models::Source>| {
        let all = all.into_iter().filter(|source| source.cli().is_some());
        all.map(|source| source.name).collect::<Vec<_>>()
    };
    let none = models::sources(store, Slot::Quick, |_| false);
    assert_eq!(names(none), ["Claude Code", "Codex"]);
    let vibe = ai_cli::Cli::Acp("vibe-acp".into());
    let all = models::sources(store, Slot::Quick, |cli| *cli == vibe);
    assert_eq!(names(all), ["Claude Code", "Codex", "Mistral Vibe"]);
}
