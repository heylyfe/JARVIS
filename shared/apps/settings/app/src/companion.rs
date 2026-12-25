//! Choosing JARVIS's pixel pet, and adding one from a pet code.

use crate::Store;
use design_tokens::pets;
use settings::{
    ApplyReport, SettingValue, SettingsError, JARVIS_PILL_COMPANION, JARVIS_PILL_MY_PETS,
};

/// "Miso the sunset cat", or the text itself when it names no pet.
pub fn pet_name(id: &str) -> String {
    pets::find(id).map_or_else(|| id.to_owned(), |pet| pet.name.clone())
}

fn my_pets(store: &mut Store) -> Result<Vec<String>, SettingsError> {
    Ok(match store.get(JARVIS_PILL_MY_PETS)? {
        SettingValue::StringList(codes) => codes,
        _ => Vec::new(),
    })
}

/// Takes a pet's id, its name or its first name, `none`, or a pet code. A new
/// code is kept with the person's own pets, so it stays among the choices.
pub fn adopt(store: &mut Store, typed: &str) -> Result<ApplyReport, String> {
    let error = |error: SettingsError| error.to_string();
    let typed = typed.trim();
    let mut mine = my_pets(store).map_err(error)?;
    let is_called = |name: &str| {
        name.eq_ignore_ascii_case(typed)
            || name
                .split(' ')
                .next()
                .is_some_and(|first| first.eq_ignore_ascii_case(typed))
    };
    let named = || {
        let own = mine.iter().filter_map(|code| pets::find(code));
        let mut pets = pets::all().iter().cloned().chain(own);
        pets.find(|pet| pet.id.eq_ignore_ascii_case(typed) || is_called(&pet.name))
    };
    let id = if typed.eq_ignore_ascii_case(pets::NONE) {
        pets::NONE.to_owned()
    } else if let Some(pet) = pets::find(typed).or_else(named) {
        pet.id.clone()
    } else if typed.starts_with("PET1") {
        return Err("That pet code is not complete. Copy it again.".into());
    } else {
        return Err("No pet has that name. Type a name, none, or paste a pet code.".into());
    };
    let built_in = id == pets::NONE || pets::all().iter().any(|pet| pet.id == id);
    if !built_in && !mine.contains(&id) {
        mine.push(id.clone());
        let kept = store
            .set(JARVIS_PILL_MY_PETS, mine.into(), Default::default())
            .map_err(error)?;
        if !kept.is_success() {
            return Ok(kept);
        }
    }
    store
        .set(JARVIS_PILL_COMPANION, id.into(), Default::default())
        .map_err(error)
}

/// The pets to choose from: the built-in ones, then the person's own.
pub fn choices(store: &mut Store) -> Vec<String> {
    let built_in = pets::all().iter().map(|pet| pet.id.clone());
    let mine = my_pets(store).unwrap_or_default();
    let all = built_in.chain(mine.into_iter().filter(|id| pets::find(id).is_some()));
    all.chain([pets::NONE.to_owned()]).collect()
}
