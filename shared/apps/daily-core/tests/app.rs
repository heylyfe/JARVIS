mod common;

use common::{at, config, notifier, TestDir};
use daily_core::app::{format_duration, parse_command, parse_duration, Command, Daily};
use daily_core::calculator::{Category, Mode};

const START: u64 = 1_800_000_000_000;

#[test]
fn command_parser_covers_calculator_clock_and_notes() {
    assert_eq!(
        parse_command("calc 0.1 + 0.2").unwrap(),
        Command::Calculate {
            mode: Mode::Standard,
            expression: "0.1 + 0.2".into()
        }
    );
    assert_eq!(
        parse_command("sci sqrt(9)").unwrap(),
        Command::Calculate {
            mode: Mode::ScientificDegrees,
            expression: "sqrt(9)".into()
        }
    );
    assert_eq!(
        parse_command("convert speed 36 km/h m/s").unwrap(),
        Command::Convert {
            category: Category::Speed,
            value: "36".into(),
            from: "km/h".into(),
            to: "m/s".into()
        }
    );
    assert_eq!(
        parse_command("timer start 1h30m tea").unwrap(),
        Command::TimerStart {
            label: "tea".into(),
            duration_ms: 5_400_000
        }
    );
    assert_eq!(
        parse_command("alarm add 2030-01-02T03:04 stretch").unwrap(),
        Command::AlarmAdd {
            label: "stretch".into(),
            when: "2030-01-02T03:04".into()
        }
    );
    assert_eq!(
        parse_command("note save idea.md").unwrap(),
        Command::NoteSave {
            path: "idea.md".into()
        }
    );
    for invalid in [
        "",
        "timer start nope",
        "stopwatch dance",
        "convert currency 1 USD EUR",
    ] {
        assert!(parse_command(invalid).is_err(), "{invalid}");
    }
}

#[test]
fn duration_parser_supports_compound_values_and_overflow_checks() {
    assert_eq!(parse_duration("10"), Some(10_000));
    assert_eq!(parse_duration("500ms"), Some(500));
    assert_eq!(parse_duration("1h30m"), Some(5_400_000));
    assert_eq!(parse_duration("2d"), Some(172_800_000));
    assert_eq!(parse_duration("1m30s"), Some(90_000));
    assert_eq!(parse_duration(""), None);
    assert_eq!(parse_duration("1fortnight"), None);
    assert_eq!(parse_duration("18446744073709551615d"), None);
    assert_eq!(format_duration(3_723_004), "01:02:03.004");
}

#[test]
fn app_executes_calculator_and_conversion_without_touching_disk() {
    let dir = TestDir::new("app-calc");
    let mut app = Daily::load(config(dir.path()), notifier()).unwrap();
    let response = app
        .execute(parse_command("calc 0.1+0.2").unwrap(), "", at(START))
        .unwrap();
    assert_eq!(response.lines, vec!["0.3"]);
    let response = app
        .execute(
            parse_command("convert data 1 KiB B").unwrap(),
            "",
            at(START),
        )
        .unwrap();
    assert_eq!(response.lines, vec!["1024"]);
    assert!(!dir.path().join("data").exists());
}

#[test]
fn app_persists_clock_mutations_and_fires_through_notifications() {
    let dir = TestDir::new("app-clock");
    let config = config(dir.path());
    let mut app = Daily::load(config.clone(), notifier()).unwrap();
    app.execute(parse_command("timer start 1s test").unwrap(), "", at(START))
        .unwrap();
    app.execute(
        parse_command("alarm add @1800000001000 alarm").unwrap(),
        "",
        at(START),
    )
    .unwrap();
    app.execute(Command::StopwatchStart, "", at(START)).unwrap();
    drop(app);

    let mut restored = Daily::load(config.clone(), notifier()).unwrap();
    assert_eq!(restored.clock().timers().len(), 1);
    assert_eq!(restored.clock().alarms().len(), 1);
    let response = restored
        .execute(Command::Tick, "", at(START + 1_000))
        .unwrap();
    assert_eq!(response.lines.len(), 2);
    assert_eq!(restored.notifier().backend().shown.len(), 2);
    drop(restored);

    let mut restored = Daily::load(config, notifier()).unwrap();
    assert!(restored
        .execute(Command::Tick, "", at(START + 2_000))
        .unwrap()
        .lines
        .is_empty());
    assert_eq!(restored.notifier().backend().shown.len(), 0);
    assert_eq!(restored.clock().stopwatch().elapsed(START + 2_000), 2_000);
}

#[test]
fn app_note_commands_use_the_supplied_markdown_editor() {
    let dir = TestDir::new("app-notes");
    let mut app = Daily::load(config(dir.path()), notifier()).unwrap();
    let response = app
        .execute(
            parse_command("note new Idea").unwrap(),
            "# Idea\n\ntext\n",
            at(START),
        )
        .unwrap();
    let note = response.editor.unwrap();
    assert_eq!(note.markdown, "# Idea\n\ntext\n");
    let response = app
        .execute(
            parse_command("note save Idea.md").unwrap(),
            "# Idea\n\nupdated\n",
            at(START),
        )
        .unwrap();
    assert_eq!(response.editor.unwrap().markdown, "# Idea\n\nupdated\n");
    let response = app
        .execute(parse_command("note open Idea.md").unwrap(), "", at(START))
        .unwrap();
    assert_eq!(response.editor.unwrap().markdown, "# Idea\n\nupdated\n");
    app.execute(parse_command("note delete Idea.md").unwrap(), "", at(START))
        .unwrap();
    assert!(app
        .execute(parse_command("note open Idea.md").unwrap(), "", at(START))
        .is_err());
}

#[test]
fn failed_clock_save_does_not_replace_in_memory_state() {
    let dir = TestDir::new("save-failure");
    let config = config(dir.path());
    let mut app = Daily::load(config.clone(), notifier()).unwrap();
    std::fs::create_dir_all(config.clock_path()).unwrap();
    assert!(app
        .execute(parse_command("timer start 1s test").unwrap(), "", at(START))
        .is_err());
    assert!(app.clock().timers().is_empty());
}

#[test]
fn corrupt_clock_state_is_not_silently_replaced() {
    let dir = TestDir::new("corrupt-load");
    let config = config(dir.path());
    std::fs::create_dir_all(&config.data_dir).unwrap();
    std::fs::write(config.clock_path(), "not json").unwrap();
    assert!(Daily::load(config.clone(), notifier()).is_err());
    assert_eq!(std::fs::read(config.clock_path()).unwrap(), b"not json");
}

#[test]
fn launcher_and_clock_keep_each_others_timers() {
    let dir = TestDir::new("daily-two-programs");
    let config = config(dir.path());
    let mut clock = Daily::load(config.clone(), notifier()).unwrap();
    let mut launcher = Daily::load(config.clone(), notifier()).unwrap();
    let run = |app: &mut Daily<_>, text: &str| {
        app.execute(parse_command(text).unwrap(), "", at(START))
            .unwrap();
    };
    run(&mut launcher, "timer start 5m tea");
    run(&mut clock, "timer start 9m pasta");
    run(&mut launcher, "timer start 1h bread");
    clock.tick_clock(at(START + 1_000)).unwrap();

    let labels = |app: &Daily<_>| {
        app.clock()
            .timers()
            .iter()
            .map(|timer| timer.label.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(labels(&clock), ["tea", "pasta", "bread"]);
    assert_eq!(
        labels(&Daily::load(config, notifier()).unwrap()),
        ["tea", "pasta", "bread"]
    );
}
