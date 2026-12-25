//! Pixel pet previews for the settings page and the Windows tray icon.
//! The drawings come from `design_tokens::pets`, the same set the wake pill
//! uses, so the settings page requires no separate sprite copy.

use design_tokens::pets::{self, Pet, SIZE};
use design_tokens::Rgb;
use serde_json::{json, Value};

use crate::settings::PetConfig;

fn hex(color: Rgb) -> String {
    format!("#{:02x}{:02x}{:02x}", color.r, color.g, color.b)
}

/// A 16 by 16 picture as 256 entries: `#rrggbb` or `null` where see-through.
fn picture(pet: &Pet, moving: bool) -> Vec<Value> {
    let mut out = Vec::with_capacity(SIZE * SIZE);
    for y in 0..SIZE {
        for x in 0..SIZE {
            out.push(match pet.pixel(moving, x, y) {
                Some(color) => Value::String(hex(color)),
                None => Value::Null,
            });
        }
    }
    out
}

/// Every built-in pet for the picker, with both pictures for a preview.
pub fn list() -> Vec<Value> {
    pets::all()
        .iter()
        .map(|pet| {
            json!({
                "id": pet.id,
                "name": pet.name,
                "idle": picture(pet, false),
                "moving": picture(pet, true),
            })
        })
        .collect()
}

/// The selected pet's idle picture on a transparent RGBA icon sized by the pet
/// size setting (1 small = 16 px, 2 medium = 32 px, 3 large = 48 px), or
/// `None` when the pet is off or unknown (the caller then keeps its own logo).
pub fn tray_rgba(config: &PetConfig) -> Option<(Vec<u8>, u32, u32)> {
    tray_rgba_pose(config, false)
}

/// The sleeping tray icon (eyes closed: the pet's second picture). Falls back
/// to the normal idle picture when pet reactions are off.
pub fn tray_rgba_sleeping(config: &PetConfig) -> Option<(Vec<u8>, u32, u32)> {
    tray_rgba_pose(config, config.reactions)
}

fn tray_rgba_pose(config: &PetConfig, sleeping: bool) -> Option<(Vec<u8>, u32, u32)> {
    if !config.enabled || config.pet == pets::NONE {
        return None;
    }
    let pet = pets::find(&config.pet)?;
    let cell = usize::from(config.size.clamp(
        crate::settings::PET_SIZE_MIN,
        crate::settings::PET_SIZE_MAX,
    ));
    let side = SIZE * cell;
    let mut rgba = vec![0u8; side * side * 4];
    for y in 0..SIZE {
        for x in 0..SIZE {
            let Some(color) = pet.pixel(sleeping, x, y) else {
                continue;
            };
            for dy in 0..cell {
                for dx in 0..cell {
                    let index = (((y * cell + dy) * side) + (x * cell + dx)) * 4;
                    rgba[index] = color.r;
                    rgba[index + 1] = color.g;
                    rgba[index + 2] = color.b;
                    rgba[index + 3] = 255;
                }
            }
        }
    }
    Some((rgba, side as u32, side as u32))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pet_list_has_all_built_ins_and_pixel_previews() {
        let all = list();
        assert_eq!(all.len(), pets::all().len());
        assert!(all.len() >= 15, "expected the built-in pets plus new ones");
        let sunset = all.iter().find(|pet| pet["id"] == "sunset").unwrap();
        assert_eq!(sunset["idle"].as_array().unwrap().len(), SIZE * SIZE);
        assert_eq!(sunset["moving"].as_array().unwrap().len(), SIZE * SIZE);
        assert_ne!(sunset["idle"], sunset["moving"]);
        for name in ["cat", "fox", "frog", "penguin", "daruma", "onigiri", "ghost", "robot", "axolotl", "mushroom", "owl", "panda", "bunny", "turtle"] {
            assert!(all.iter().any(|pet| pet["id"] == name), "{name} missing");
        }
    }

    #[test]
    fn tray_icon_uses_the_pet_and_is_transparent_around_it() {
        let config = PetConfig {
            enabled: true,
            pet: "cat".to_string(),
            size: 2,
            reactions: true,
        };
        let (rgba, width, height) = tray_rgba(&config).unwrap();
        assert_eq!((width, height), (32, 32));
        assert_eq!(rgba.len(), 32 * 32 * 4);
        assert_eq!(&rgba[0..4], &[0, 0, 0, 0], "corner stays see-through");
        assert!(rgba.chunks(4).any(|px| px[3] == 255), "pet must draw pixels");
        for (size, side) in [(1u8, 16usize), (2, 32), (3, 48)] {
            let sized = PetConfig {
                size,
                ..config.clone()
            };
            let (rgba, width, height) = tray_rgba(&sized).unwrap();
            assert_eq!((width as usize, height as usize), (side, side), "size {size}");
            assert_eq!(rgba.len(), side * side * 4);
            assert_eq!(&rgba[0..4], &[0, 0, 0, 0], "corner stays see-through");
            assert!(rgba.chunks(4).any(|px| px[3] == 255), "pet must draw pixels");
        }
        assert!(tray_rgba(&PetConfig { enabled: false, ..config.clone() }).is_none());
        assert!(tray_rgba(&PetConfig { pet: pets::NONE.to_string(), ..config.clone() }).is_none());
        assert!(tray_rgba(&PetConfig { pet: "dinosaur".to_string(), ..config.clone() }).is_none());
        let awake = tray_rgba(&config).unwrap().0;
        let asleep = tray_rgba_sleeping(&config).unwrap().0;
        assert_ne!(awake, asleep, "sleeping uses the closed-eyes picture");
        let off = PetConfig { reactions: false, ..config };
        assert_eq!(tray_rgba_sleeping(&off).unwrap().0, tray_rgba(&off).unwrap().0);
    }
}
