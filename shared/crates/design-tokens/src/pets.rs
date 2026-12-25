//! The pixel pets: 16 by 16 pictures, two for each pet. The drawings live
//! once, in the agent panel's `pets.luau`, with their colours in its
//! `sprite.luau`; this reads both, so every app shows the same pets.

use crate::Rgb;
use std::sync::{Arc, OnceLock};

const DRAWINGS: &str = include_str!("../../../apps/tern-agents/pets.luau");
const COLOURS: &str = include_str!("../../../apps/tern-agents/sprite.luau");

/// A pet is this many pixels wide and high.
pub const SIZE: usize = 16;
/// Who comes along until the person picks someone else.
pub const DEFAULT: &str = "sunset";
/// The choice that means no pet.
pub const NONE: &str = "none";

type Picture = Vec<Option<Rgb>>;

#[derive(Debug, PartialEq, Eq)]
pub struct Pet {
    /// Kept in settings files, so it never changes. A pet that a person drew
    /// has its whole code here.
    pub id: String,
    /// Such as "Mochi the cat".
    pub name: String,
    pictures: [Picture; 2],
}

impl Pet {
    /// The colour at `x`, `y`, or `None` where the pet is see-through.
    /// `moving` picks the second picture.
    pub fn pixel(&self, moving: bool, x: usize, y: usize) -> Option<Rgb> {
        self.pictures[usize::from(moving)][y * SIZE + x]
    }
}

/// Every pet, in the order to show them: the default first.
pub fn all() -> &'static [Arc<Pet>] {
    static PETS: OnceLock<Vec<Arc<Pet>>> = OnceLock::new();
    PETS.get_or_init(|| {
        let mut pets = read().expect("the built-in pets are well formed");
        pets.sort_by_key(|pet| pet.id != DEFAULT);
        pets
    })
}

/// The pet with this id, or the one a pet code describes.
pub fn find(id: &str) -> Option<Arc<Pet>> {
    let built_in = all().iter().find(|pet| pet.id == id).cloned();
    built_in.or_else(|| decode(id).map(Arc::new))
}

/// The pet in a code from the agent panel's pet maker: `PET1|name|` and both
/// pictures. It may come from anyone, so anything unusual is refused.
fn decode(code: &str) -> Option<Pet> {
    let parts: Vec<&str> = code.trim().split('|').collect();
    let ["PET1", name, first, second] = parts[..] else {
        return None;
    };
    let length = name.chars().count();
    if !(1..=24).contains(&length) || name.trim().is_empty() || name.contains(char::is_control) {
        return None;
    }
    // Settings puts `;` between the pets it keeps.
    let name = name.replace(';', ",");
    Some(Pet {
        id: format!("PET1|{name}|{first}|{second}"),
        pictures: [picture(first.chars())?, picture(second.chars())?],
        name,
    })
}

fn picture(letters: impl Iterator<Item = char>) -> Option<Picture> {
    // `{ "0", "Ink", "#2b2a33" },`
    let colour = |letter: char| {
        let line = COLOURS
            .lines()
            .find(|line| line.trim().starts_with(&format!("{{ \"{letter}\",")))?;
        Rgb::from_hex(line.split('"').nth(5)?).ok()
    };
    letters
        .map(|letter| match letter {
            '.' => Some(None),
            _ => colour(letter).map(Some),
        })
        .collect::<Option<Picture>>()
        .filter(|pixels| pixels.len() == SIZE * SIZE)
}

fn read() -> Option<Vec<Arc<Pet>>> {
    // `pet("cat", "Mochi the cat", [[`, then both pictures side by side.
    DRAWINGS
        .split("\tpet(\"")
        .skip(1)
        .map(|text| {
            let (head, rest) = text.split_once("[[")?;
            let rows: Vec<&str> = rest.split_once("]]")?.0.split_whitespace().collect();
            let side = |n: usize| picture(rows.iter().skip(n).step_by(2).flat_map(|r| r.chars()));
            let mut words = head.split('"');
            Some(Arc::new(Pet {
                id: words.next()?.to_owned(),
                name: words.nth(1)?.to_owned(),
                pictures: [side(0)?, side(1)?],
            }))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_pet_is_read() {
        assert_eq!(all().len(), DRAWINGS.matches("]]),").count());
        assert!(all()[0].id == DEFAULT && find(NONE).is_none());
        let cat = find("cat").unwrap();
        assert_eq!(cat.name, "Mochi the cat");
        assert_eq!(cat.pixel(false, 0, 0), None);
        assert_eq!(cat.pixel(false, 2, 1), Rgb::from_hex("#2b2a33").ok());
        for (n, pet) in all().iter().enumerate() {
            assert_ne!(pet.pictures[0], pet.pictures[1], "{}", pet.id);
            assert!(all()[..n].iter().all(|other| other.id != pet.id));
        }
    }

    #[test]
    fn a_pet_code_is_a_pet_and_anything_else_is_not() {
        let (red, clear) = ("4".repeat(256), ".".repeat(256));
        let dot = find(&format!(" PET1|Dot; me|{red}|{clear}\n")).unwrap();
        assert_eq!(dot.name, "Dot, me");
        assert_eq!(dot.pixel(false, 15, 15), Rgb::from_hex("#d9483b").ok());
        assert_eq!(dot.pixel(true, 0, 0), None);
        assert_eq!(find(&dot.id), Some(dot.clone()), "its id brings it back");
        for bad in [
            format!("PET1|Dot|{red}"),
            format!("PET1|Dot|{red}|{red}4"),
            format!("PET1|Dot|{}|{red}", "z".repeat(256)),
            format!("PET1||{red}|{red}"),
            format!("PET1|{}|{red}|{red}", "x".repeat(25)),
            format!("PET2|Dot|{red}|{red}"),
        ] {
            assert_eq!(find(&bad), None, "{}", &bad[..12]);
        }
    }
}
