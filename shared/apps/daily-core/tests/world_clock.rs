mod common;

use chrono::{DateTime, Utc};
use common::{at, TestDir};
use daily_core::app::{parse_command, Command, Daily};
use daily_core::world_clock::WorldClocks;

fn now(value: &str) -> daily_core::ClockNow {
    let millis = DateTime::parse_from_rfc3339(value)
        .unwrap()
        .with_timezone(&Utc)
        .timestamp_millis() as u64;
    at(millis)
}

#[test]
fn world_clocks_use_iana_offsets_and_survive_reload() {
    let dir = TestDir::new("world-clocks");
    let path = dir.path().join("world-clocks.json");
    let mut clocks = WorldClocks::load(&path).unwrap();
    assert!(clocks.add_zone("Europe/London").unwrap());
    assert!(!clocks.add_zone("Europe/London").unwrap());
    clocks.save(&path).unwrap();

    let restored = WorldClocks::load(&path).unwrap();
    let times = restored.times(now("2026-07-01T12:00:00Z")).unwrap();
    let london = times
        .iter()
        .find(|clock| clock.zone.name() == "Europe/London")
        .unwrap();
    assert_eq!(london.local.format("%H:%M %:z").to_string(), "13:00 +01:00");
    let tokyo = times
        .iter()
        .find(|clock| clock.zone.name() == "Asia/Tokyo")
        .unwrap();
    assert_eq!(tokyo.local.format("%H:%M %:z").to_string(), "21:00 +09:00");

    let mut restored = restored;
    assert!(restored.remove_zone("UTC").unwrap());
    assert!(!restored.remove_zone("UTC").unwrap());
    restored.save(&path).unwrap();
    assert!(!WorldClocks::load(&path)
        .unwrap()
        .zones()
        .any(|zone| zone.name() == "UTC"));
}

#[test]
fn world_clock_commands_validate_and_persist() {
    let dir = TestDir::new("world-commands");
    let config = common::config(dir.path());
    let mut app = Daily::load(config.clone(), common::notifier()).unwrap();
    assert!(matches!(
        parse_command("world add Asia/Tokyo").unwrap(),
        Command::WorldAdd(zone) if zone == "Asia/Tokyo"
    ));
    app.execute(
        Command::WorldAdd("Europe/London".into()),
        "",
        now("2026-01-01T00:00:00Z"),
    )
    .unwrap();
    let response = app
        .execute(Command::WorldList, "", now("2026-01-01T00:00:00Z"))
        .unwrap();
    assert!(response
        .lines
        .iter()
        .any(|line| line.contains("Europe/London") && line.contains("+00:00")));
    assert!(WorldClocks::load(&config.world_clocks_path())
        .unwrap()
        .zones()
        .any(|zone| zone.name() == "Europe/London"));
    assert!(app
        .execute(
            Command::WorldAdd("Not/A_Zone".into()),
            "",
            now("2026-01-01T00:00:00Z"),
        )
        .is_err());
}
