//! The LyfeOS stick (os/make-stick.ps1) takes out the same extras and stops the
//! same tracking as Settings does, so the two lists may not drift apart.

use settings_app::extras::EXTRAS;
use settings_app::tracking::{Root, SENDERS};

fn list(name: &str) -> Vec<String> {
    let script = include_str!("../../../../os/make-stick.ps1").replace("\r\n", "\n");
    let start = script.find(&format!("\n${name} = @(")).expect(name);
    let body = script[start..].split_once("@(").unwrap().1;
    let body = body.split_once("\n)").map_or(body, |(list, _)| list);
    let one_line = body.lines().next().unwrap();
    let body = if one_line.is_empty() { body } else { one_line };
    body.lines()
        .map(|line| line.trim().trim_end_matches([',', ')']).to_owned())
        .filter(|line| !line.is_empty())
        .collect()
}

#[test]
fn the_stick_removes_the_extras_settings_removes() {
    let wanted: Vec<_> = EXTRAS
        .iter()
        .filter(|extra| !extra.optional)
        .map(|extra| format!("\"{}\"", extra.family.rsplit_once('_').unwrap().0))
        .collect();
    assert_eq!(list("extras"), wanted);
}

#[test]
fn the_stick_stops_what_settings_stops() {
    let mut policies = Vec::new();
    for sender in SENDERS {
        for (root, folder, name, off) in sender.values {
            let root = match root {
                Root::Pc => "Pc",
                Root::Person => "Person",
            };
            let folder = folder.strip_prefix(r"SOFTWARE\").unwrap();
            policies.push(format!(r#"@("{root}", "{folder}", "{name}", {off}"#));
        }
    }
    assert_eq!(list("policies"), policies);
    let services: Vec<_> = SENDERS.iter().filter_map(|sender| sender.service).collect();
    assert_eq!(
        list("services"),
        [format!("\"{}\"", services.join("\", \""))]
    );
}
