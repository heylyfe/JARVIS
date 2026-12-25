//! The pictures for the desktop and the lock screen, and the startup at the
//! first sign-in. The window for them is the Wallpaper page of Settings.

pub mod before;
#[cfg(windows)]
pub mod flower;
#[cfg(windows)]
mod glyphs;
pub mod paint;
#[cfg(windows)]
pub mod photo;
pub mod rose;
#[cfg(windows)]
pub mod wallpaper;

use design_tokens::ui::startup::Startup;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    pub name: String,
    /// Who took it.
    pub by: Option<String>,
    pub source: Source,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    File(PathBuf),
    /// Drawn for the screen it goes on.
    Startup(Startup),
}

/// The photos in a folder, by name, then the startups. A file is called
/// `Name, Photographer.jpg` or `Name.jpg`.
pub fn pictures(folder: &Path) -> Vec<Picture> {
    let files = std::fs::read_dir(folder).into_iter().flatten().flatten();
    let mut all: Vec<Picture> = files
        .map(|file| file.path())
        .filter(|path| {
            let kind = path.extension().unwrap_or_default().to_ascii_lowercase();
            ["jpg", "jpeg", "png"].iter().any(|k| kind == *k)
        })
        .filter_map(|path| {
            let stem = path.file_stem()?.to_str()?.to_owned();
            let (name, by) = match stem.split_once(", ") {
                Some((name, by)) => (name.to_owned(), Some(by.to_owned())),
                None => (stem, None),
            };
            Some(Picture {
                name,
                by,
                source: Source::File(path),
            })
        })
        .collect();
    all.sort_by_key(|picture| picture.name.to_lowercase());
    all.extend(Startup::ALL.map(|one| Picture {
        name: one.name().into(),
        by: None,
        source: Source::Startup(one),
    }));
    all
}

/// Cat is the person's own when `startup-cat.txt` lies with the photos. A file
/// that is not right changes nothing.
pub fn own_cat(folder: &Path) -> bool {
    std::fs::read_to_string(folder.join("startup-cat.txt"))
        .is_ok_and(design_tokens::ui::startup::use_kitten)
}

/// A startup as a picture, for a screen of this size.
#[cfg(windows)]
pub fn draw(one: Startup, width: usize, height: usize) -> paint::Canvas {
    let mut paper = paint::Canvas::new(width, height);
    rose::still(one, &mut paper, &glyphs::make((height / 90).max(4)));
    paper
}

/// The picture as a file in our own `folder`, which stays when the app goes.
#[cfg(windows)]
pub fn ready(picture: &Picture, folder: &Path) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(folder)?;
    match &picture.source {
        Source::File(from) => {
            let to = folder.join(from.file_name().unwrap_or_default());
            // Already the one in use: copying a file onto itself empties it.
            if *from != to {
                std::fs::copy(from, &to)?;
            }
            Ok(to)
        }
        Source::Startup(one) => {
            let (width, height) = flower::main_screen();
            // The size is in the name: Windows may keep an old one of the same name.
            let to = folder.join(format!("{} {width}x{height}.png", picture.name));
            std::fs::write(&to, draw(*one, width, height).png())?;
            Ok(to)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn photos_are_listed_by_name_with_the_startups_last() {
        let folder = std::env::temp_dir().join(format!("backgrounds-list-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        for name in ["Lake gate, Someone Else.jpg", "Bamboo.JPG", "notes.txt"] {
            std::fs::write(folder.join(name), "").unwrap();
        }
        let list = pictures(&folder);
        let words: Vec<_> = list.iter().map(|p| (&*p.name, p.by.as_deref())).collect();
        let lake = ("Lake gate", Some("Someone Else"));
        let drawn = [("Bloom", None), ("Dream", None), ("Cat", None)];
        assert_eq!(words[..2], [("Bamboo", None), lake]);
        assert_eq!(words[2..], drawn);
        std::fs::remove_dir_all(&folder).unwrap();
        assert_eq!(pictures(&folder).len(), 3, "no folder leaves the startups");
    }
}
