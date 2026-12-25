//! What the desktop and the lock screen looked like before LyfeOS changed
//! them, kept in one small file so it can all be put back.

use serde::{Deserialize, Serialize};
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Before {
    pub desktop: Option<Desktop>,
    pub lock: Option<Lock>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Desktop {
    pub screens: Vec<Screen>,
    /// How Windows fits a picture to the screen.
    pub position: i32,
    /// Windows changed the picture by itself.
    pub slideshow: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Screen {
    /// Windows' own name for the monitor.
    pub monitor: String,
    /// Empty for a plain colour.
    pub picture: String,
    /// Our copy, for when the original is gone by then.
    pub copy: Option<PathBuf>,
}

impl Desktop {
    /// What to put back later, now that `self` is on screen. A screen that
    /// already shows one of ours keeps what was remembered for it.
    pub fn remember(self, old: Option<Self>, ours: impl Fn(&str) -> bool) -> Self {
        let old = old.unwrap_or_default();
        let shows_ours = self.screens.iter().any(|s| ours(&s.picture));
        let screens = self.screens.into_iter().filter_map(|screen| {
            if !ours(&screen.picture) {
                return Some(screen);
            }
            let mut old = old.screens.iter();
            old.find(|s| s.monitor == screen.monitor).cloned()
        });
        Self {
            screens: screens.collect(),
            position: if shows_ours {
                old.position
            } else {
                self.position
            },
            slideshow: self.slideshow || (shows_ours && old.slideshow),
        }
    }
}

impl Screen {
    /// What to put back: the original while it is there, else our copy.
    pub fn best(&self) -> Option<PathBuf> {
        let original = Path::new(&self.picture);
        if !self.picture.is_empty() && original.exists() {
            return Some(original.into());
        }
        self.copy.clone().filter(|copy| copy.exists())
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Lock {
    /// `None` when Windows did not hand the picture over.
    pub copy: Option<PathBuf>,
    /// Tells our own lock screen picture from one chosen later in Windows.
    /// 0 while the change is not finished.
    pub ours: u64,
}

impl Lock {
    /// Whether the lock screen still shows ours, by the print of what it
    /// shows. When in doubt it does, so the kept copy is not written over.
    pub fn shows(&self, print: Option<u64>) -> bool {
        self.ours == 0 || print.is_none_or(|print| print == self.ours)
    }
}

/// The folder with our pictures, the copies and `before.json`.
pub struct Folder(pub PathBuf);

impl Folder {
    fn file(&self) -> PathBuf {
        self.0.join("before.json")
    }

    /// Nothing changed yet is an empty answer; an unreadable file is an
    /// error, so that it is never written over.
    pub fn read(&self) -> io::Result<Before> {
        match std::fs::read(self.file()) {
            Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Before::default()),
            Err(e) => Err(e),
        }
    }

    pub fn write(&self, before: &Before) -> io::Result<()> {
        std::fs::create_dir_all(&self.0)?;
        let new = self.0.join("before.new");
        std::fs::write(&new, serde_json::to_vec_pretty(before)?)?;
        std::fs::rename(new, self.file())
    }

    /// Where a picture of ours goes when it is used, so that it stays when
    /// Backgrounds is removed. The copies of other pictures are not in here.
    pub fn ours(&self) -> PathBuf {
        self.0.join("ours")
    }

    /// Whether this picture is one of ours. Windows may change the case.
    pub fn is_ours(&self, picture: &str) -> bool {
        let ours = self.ours().to_string_lossy().to_lowercase();
        Path::new(&picture.to_lowercase()).starts_with(ours)
    }

    /// Keeps a copy of a picture, named by what it really is.
    pub fn keep(&self, name: &str, bytes: &[u8]) -> io::Result<PathBuf> {
        let kind = match bytes {
            [0x89, b'P', b'N', b'G', ..] => "png",
            [b'B', b'M', ..] => "bmp",
            _ => "jpg",
        };
        std::fs::create_dir_all(&self.0)?;
        let path = self.0.join(format!("{name}.{kind}"));
        std::fs::write(&path, bytes)?;
        Ok(path)
    }
}

/// A fingerprint, to see whether a picture is still the same one (FNV-1a).
pub fn print_of(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x100_0000_01b3)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> Folder {
        let path = std::env::temp_dir().join(format!("backgrounds-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        Folder(path)
    }

    #[test]
    fn what_was_there_survives_and_a_broken_file_is_not_written_over() {
        let folder = folder("before");
        assert_eq!(folder.read().unwrap(), Before::default());
        let original = folder.keep("mine", b"BM a picture").unwrap();
        assert!(original.ends_with("mine.bmp"));
        let copy = folder.keep("desktop-0", b"\x89PNG").unwrap();
        let mut screen = Screen {
            monitor: "1".into(),
            picture: original.display().to_string(),
            copy: Some(copy.clone()),
        };
        let before = Before {
            desktop: Some(Desktop {
                screens: vec![screen.clone()],
                ..Default::default()
            }),
            lock: None,
        };
        folder.write(&before).unwrap();
        folder.write(&before).unwrap();
        assert_eq!(folder.read().unwrap(), before);
        assert_eq!(screen.best(), Some(original.clone()));
        std::fs::remove_file(original).unwrap();
        assert_eq!(screen.best(), Some(copy.clone()));
        std::fs::remove_file(copy).unwrap();
        assert_eq!(screen.best(), None);
        // A plain colour has no picture.
        screen.picture.clear();
        assert_eq!(screen.best(), None);
        std::fs::write(folder.file(), "{").unwrap();
        assert!(folder.read().is_err());
        std::fs::remove_dir_all(&folder.0).unwrap();
    }

    #[test]
    fn in_doubt_the_kept_lock_picture_stays() {
        let lock = |ours| Lock { copy: None, ours };
        assert!(lock(5).shows(Some(5)) && lock(5).shows(None) && lock(0).shows(Some(7)));
        assert!(!lock(5).shows(Some(7)));
    }

    #[test]
    fn only_pictures_in_our_folder_are_ours() {
        let folder = folder("Ours");
        let inside = folder.ours().join("Lake.jpg").display().to_string();
        assert!(folder.is_ours(&inside.to_uppercase()));
        assert!(!folder.is_ours(&format!("{}2/a.png", folder.ours().display())));
        assert!(!folder.is_ours(""));
        // A copy of the user's own picture is theirs.
        let copy = folder.0.join("desktop-0.jpg").display().to_string();
        assert!(!folder.is_ours(&copy));
    }

    #[test]
    fn a_second_change_does_not_forget_the_first_picture() {
        let show = |pictures: [&str; 2], position| Desktop {
            screens: ["left", "right"]
                .into_iter()
                .zip(pictures)
                .map(|(monitor, picture)| Screen {
                    monitor: monitor.into(),
                    picture: picture.into(),
                    copy: None,
                })
                .collect(),
            position,
            slideshow: false,
        };
        let ours = |picture: &str| picture.starts_with("ours");
        let mine = show(["cat", ""], 2);
        assert_eq!(mine.clone().remember(None, ours), mine);
        let again = show(["ours1", "ours1"], 4).remember(Some(mine.clone()), ours);
        assert_eq!(again, mine);
        // One screen got a new picture in Windows' settings since.
        let mixed = show(["ours1", "dog"], 4).remember(Some(mine), ours);
        assert_eq!(mixed, show(["cat", "dog"], 2));
        // Everything was changed since, so the old pictures are history.
        let new = show(["dog", "dog"], 3);
        assert_eq!(new.clone().remember(Some(mixed), ours), new);
    }
}
