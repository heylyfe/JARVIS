//! "Play the second result": counts the results on screen, without a model.

use crate::phrases::after;
use crate::PlanContext;
use freefall_lines::commands::element_name;
use freefall_lines::elements::element_role;
use serde_json::Value;

const ASKS: &[&str] = &[
    "play ",
    "open up ",
    "open ",
    "watch ",
    "click on ",
    "click ",
    "choose ",
    "pick ",
    "select ",
    "go to ",
    "joue ",
    "ouvre ",
    "lance ",
    "mets ",
    "regarde ",
    "clique sur ",
    "choisis ",
    "va sur ",
];
const PLACES: [&[&str]; 10] = [
    &["first", "1st", "top", "premier", "première", "1er", "1ère"],
    &["second", "2nd", "seconde", "deuxième", "2e", "2ème"],
    &["third", "3rd", "troisième", "3e", "3ème"],
    &["fourth", "4th", "quatrième", "4e", "4ème"],
    &["fifth", "5th", "cinquième", "5e", "5ème"],
    &["sixth", "6th", "sixième", "6e", "6ème"],
    &["seventh", "7th", "septième", "7e", "7ème"],
    &["eighth", "8th", "huitième", "8e", "8ème"],
    &["ninth", "9th", "neuvième", "9e", "9ème"],
    &["tenth", "10th", "dixième", "10e", "10ème"],
];
const THINGS: &[&str] = &[
    "search result",
    "result",
    "video",
    "link",
    "song",
    "one",
    "résultat",
    "vidéo",
    "lien",
    "chanson",
];
/// Menus and channel names are links too, but shorter than most titles.
const TITLE: usize = 15;

/// Which result was asked for, from 1.
pub(crate) fn request(said: &str) -> Option<usize> {
    let rest = after(said, ASKS)?;
    let rest = after(rest, &["the ", "le ", "la ", "l'"])?;
    let (place, thing) = rest.split_once(' ')?;
    THINGS.iter().find(|name| {
        thing.strip_prefix(**name).is_some_and(|end| {
            ["", " on ", " in ", " sur ", " dans "].iter().any(|on| {
                if on.is_empty() {
                    end.is_empty()
                } else {
                    end.starts_with(on)
                }
            })
        })
    })?;
    PLACES
        .iter()
        .position(|names| names.contains(&place))
        .map(|at| at + 1)
}

/// The numbers and names of the results, from top to bottom: the long links
/// that stand under each other. shortcut: a result with a very short name is
/// not counted; ask the model when that turns out to matter.
pub(crate) fn on_screen(context: &PlanContext) -> Vec<(i64, String)> {
    let mut links: Vec<(i64, i64, i64, String)> = context
        .elements
        .iter()
        .flat_map(|table| &table.elements)
        .filter(|(_, element)| element_role(element) == "link")
        .filter_map(|(number, element)| {
            let name = element_name(&Value::Object(element.clone()));
            let at = |key| element.get(key).and_then(Value::as_i64);
            (name.chars().count() >= TITLE).then_some((at("x")?, at("y")?, *number, name))
        })
        .collect();
    let under = |x: i64, links: &[(i64, i64, i64, String)]| {
        links.iter().filter(|link| (link.0 - x).abs() <= 4).count()
    };
    let Some(column) = links
        .iter()
        .map(|link| link.0)
        // Of two columns as long, the left one.
        .max_by_key(|x| (under(*x, &links), -x))
    else {
        return Vec::new();
    };
    links.retain(|link| (link.0 - column).abs() <= 4);
    links.sort_by_key(|link| link.1);
    // A picture and a title of the same result.
    links.dedup_by(|b, a| b.3 == a.3);
    links
        .into_iter()
        .map(|(_, _, number, name)| (number, name))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_number_is_heard_in_both_languages() {
        for (said, number) in [
            ("play the second result", 2),
            ("open the first link", 1),
            ("play the third video on youtube", 3),
            ("click on the 4th search result", 4),
            ("joue la deuxième vidéo", 2),
            ("ouvre le premier résultat", 1),
        ] {
            assert_eq!(request(said), Some(number), "{said}");
        }
        for said in [
            "play the second symphony",
            "open the second tab",
            "play the next one",
            "open the first linkin park album",
            "play result",
        ] {
            assert_eq!(request(said), None, "{said}");
        }
    }

    #[test]
    fn results_are_the_titles_under_each_other() {
        let link = |n: i64, title: &str, x: i64, y: i64| json!({"n": n, "role": "link", "title": title, "x": x, "y": y, "w": 200, "h": 20});
        let table = json!({"table": "t", "frame_seq": 1, "frame": [1000, 800], "elements": [
            link(1, "Home of the video site", 10, 10),
            link(2, "Lo-fi beats to study to, 3 hours", 300, 500),
            link(3, "Rainy night lo-fi mix, 1 hour", 300, 200),
            link(4, "Lofi Girl", 300, 230),
            link(5, "Rainy night lo-fi mix, 1 hour", 302, 240),
            link(6, "Live now", 600, 200),
        ]});
        let table = freefall_lines::elements::parse_table(table.as_object().unwrap());
        let context = PlanContext {
            elements: Some(table.unwrap()),
            ..PlanContext::default()
        };
        let found: Vec<i64> = on_screen(&context).into_iter().map(|(n, _)| n).collect();
        assert_eq!(found, [3, 2]);
    }
}
