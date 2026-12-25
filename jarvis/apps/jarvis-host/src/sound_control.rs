//! "Volume 30%" and "switch to my headphones", through Windows' own sound
//! service. Louder and quieter are keys, so those are Echo's.

use crate::pc_control::sorry;
use crate::quick_answers::{asked, digits};
use audio_core::OutputDevice;
use lyfe_voice::contract::Language::{self, English, French};

#[derive(Clone, Debug, PartialEq, Eq)]
enum Ask {
    /// From 0 to 100.
    Volume(u8),
    Output(String),
}

struct Kind {
    said: &'static [&'static str],
    /// Any of these in the name Windows gives a device.
    named: &'static [&'static str],
}

const HEADPHONES: Kind = Kind {
    said: &[
        "headphones",
        "headphone",
        "headset",
        "earphones",
        "earbuds",
        "airpods",
        "casque",
        "écouteurs",
    ],
    named: &[
        "headphone",
        "headset",
        "earphone",
        "earbud",
        "airpod",
        "buds",
        "casque",
        "écouteur",
    ],
};
const SPEAKERS: Kind = Kind {
    said: &[
        "speakers",
        "speaker",
        "enceintes",
        "enceinte",
        "haut-parleurs",
        "haut-parleur",
    ],
    named: &["speaker", "haut-parleur", "enceinte"],
};
const TELEVISION: Kind = Kind {
    said: &["tv", "television", "télé", "télévision"],
    named: &["tv", "hdmi", "display audio"],
};
const KINDS: [&Kind; 3] = [&HEADPHONES, &SPEAKERS, &TELEVISION];

/// These say that it is about sound, so any name may follow.
const SOUND_TO: &[(&str, Language)] = &[
    ("play the sound on ", English),
    ("play sound on ", English),
    ("play the audio on ", English),
    ("play audio on ", English),
    ("put the sound on ", English),
    ("send the sound to ", English),
    ("switch the sound to ", English),
    ("switch sound to ", English),
    ("switch the audio to ", English),
    ("switch audio to ", English),
    ("switch the audio output to ", English),
    ("switch audio output to ", English),
    ("change the audio output to ", English),
    ("change audio output to ", English),
    ("set the audio output to ", English),
    ("set audio output to ", English),
    ("mets le son sur ", French),
    ("passe le son sur ", French),
    ("envoie le son sur ", French),
    ("envoie le son vers ", French),
];
/// These may name an app too, so only a kind of device may follow.
const SWITCH_TO: &[(&str, Language)] = &[
    ("switch to ", English),
    ("switch over to ", English),
    ("change to ", English),
    ("use ", English),
    ("passe sur ", French),
    ("passe au ", French),
    ("passe aux ", French),
    ("utilise ", French),
];
const ARTICLES: &[&str] = &["the ", "my ", "le ", "la ", "les ", "mon ", "ma ", "mes "];

fn parse(text: &str) -> Option<(Ask, Language)> {
    let said = asked(text);
    volume(&said)
        .map(|(percent, language)| (Ask::Volume(percent), language))
        .or_else(|| output(&said).map(|(name, language)| (Ask::Output(name), language)))
}

fn volume(said: &str) -> Option<(u8, Language)> {
    [
        (
            &[
                "set the volume to ",
                "set volume to ",
                "set the volume at ",
                "put the volume at ",
                "put the volume to ",
                "turn the volume to ",
                "turn the volume up to ",
                "turn the volume down to ",
                "turn it up to ",
                "turn it down to ",
                "volume to ",
                "volume at ",
                "set the sound to ",
                "volume ",
            ][..],
            English,
        ),
        (
            &[
                "mets le volume à ",
                "mets le volume au ",
                "mets le son à ",
                "mets le son au ",
                "règle le volume à ",
                "règle le volume sur ",
                "monte le volume à ",
                "monte le son à ",
                "baisse le volume à ",
                "baisse le son à ",
                "volume à ",
                "volume au ",
                "son à ",
                "volume ",
            ][..],
            French,
        ),
    ]
    .into_iter()
    .find_map(|(starts, language)| {
        let level = starts.iter().find_map(|start| said.strip_prefix(start))?;
        Some((percent(level, language)?, language))
    })
}

fn percent(level: &str, language: Language) -> Option<u8> {
    match (level, language) {
        ("max" | "full" | "maximum", English) | ("max" | "maximum" | "fond", French) => Some(100),
        ("half", English) | ("moitié" | "la moitié", French) => Some(50),
        _ => {
            let level = digits(level, language).replace('%', " ");
            let mut words = level.split_whitespace();
            let number = words.next()?.parse().ok().filter(|number| *number <= 100)?;
            let rest = words.collect::<Vec<_>>().join(" ");
            matches!(
                rest.as_str(),
                "" | "percent" | "per cent" | "pour cent" | "pourcent"
            )
            .then_some(number)
        }
    }
}

fn output(said: &str) -> Option<(String, Language)> {
    let after = |starts: &[(&str, Language)]| {
        starts.iter().find_map(|(start, language)| {
            let name = said.strip_prefix(start)?;
            let name = ARTICLES
                .iter()
                .find_map(|article| name.strip_prefix(article))
                .unwrap_or(name);
            (!name.is_empty()).then(|| (name.to_string(), *language))
        })
    };
    after(SOUND_TO).or_else(|| after(SWITCH_TO).filter(|(name, _)| kind(name).is_some()))
}

fn kind(name: &str) -> Option<&'static Kind> {
    KINDS.into_iter().find(|kind| kind.said.contains(&name))
}

/// The connected device a person means. One that already plays comes last, so
/// "switch to my headphones" with two of them goes to the other.
fn device<'a>(
    name: &str,
    devices: &'a [OutputDevice],
    playing: impl Fn(&OutputDevice) -> bool,
) -> Option<&'a OutputDevice> {
    let has = |device: &OutputDevice, parts: &[&str]| {
        let known = device.name.to_lowercase();
        parts.iter().any(|part| known.contains(part))
    };
    let mut fits: Vec<_> = devices
        .iter()
        .filter(|device| device.state == audio_core::DeviceState::Active)
        .filter(|device| match kind(name) {
            // Windows calls many a USB headset "Speakers (... Headset)".
            Some(kind) => {
                has(device, kind.named)
                    && (kind.said == HEADPHONES.said || !has(device, HEADPHONES.named))
            }
            None => has(device, &[name]),
        })
        .collect();
    fits.sort_by_key(|device| playing(device));
    fits.first().copied()
}

pub(crate) fn answer(text: &str) -> Option<(String, Language)> {
    let (ask, language) = parse(text)?;
    // Its own thread, because Windows' sound service wants one set up its way.
    let done = std::thread::spawn(move || run(ask, language))
        .join()
        .unwrap_or_else(|_| Err("the sound thread stopped".into()));
    Some((
        done.unwrap_or_else(|error| sorry(&error, language)),
        language,
    ))
}

#[cfg(windows)]
fn run(ask: Ask, language: Language) -> Result<String, String> {
    use audio_core::{MainDevice, Volume, WindowsAudioBackend};

    // The way Control Centre changes the output too: Windows has no official one.
    let audio = WindowsAudioBackend::new_with_undocumented_default_control()
        .map_err(|error| error.to_string())?;
    match ask {
        Ask::Volume(percent) => {
            let volume = Volume::new(f32::from(percent) / 100.0).map_err(|e| e.to_string())?;
            audio
                .set_main_volume(MainDevice::Output, volume)
                // Asking for a volume means it should be heard.
                .and_then(|()| match percent {
                    0 => Ok(()),
                    _ => audio.set_main_mute(MainDevice::Output, false),
                })
                .map_err(|error| error.to_string())?;
            Ok(match language {
                French => format!("Volume à {percent} %."),
                _ => format!("Volume at {percent}%."),
            })
        }
        Ask::Output(name) => switch(&audio, &name, language),
    }
}

#[cfg(not(windows))]
fn run(_: Ask, _: Language) -> Result<String, String> {
    Err("sound control needs Windows".into())
}

#[cfg_attr(not(windows), allow(dead_code))]
fn switch(
    audio: &impl audio_core::AudioBackend,
    name: &str,
    language: Language,
) -> Result<String, String> {
    let found = audio.output_devices().map_err(|error| error.to_string())?;
    let playing = |device: &OutputDevice| found.default_output_id.as_ref() == Some(&device.id);
    let Some(device) = device(name, &found.devices, playing) else {
        let there: Vec<_> = found
            .devices
            .iter()
            .filter(|device| device.state == audio_core::DeviceState::Active)
            .map(|device| device.name.as_str())
            .collect();
        let there = there.join(", ");
        return Ok(match (language, there.is_empty()) {
            (French, true) => "Aucune sortie audio n'est branchée.".into(),
            (French, false) => format!("Je ne trouve pas « {name} ». Il y a : {there}."),
            (_, true) => "No sound output is connected.".into(),
            _ => format!("I can't find {name}. I can see: {there}."),
        });
    };
    if !playing(device) {
        audio
            .set_default_output(&device.id)
            .map_err(|error| error.to_string())?;
    }
    Ok(match language {
        French => format!("Le son passe par {}.", device.name),
        _ => format!("Sound is on {}.", device.name),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use audio_core::{AudioBackend, DeviceId, DeviceState, FakeBackend};

    #[test]
    fn volumes_and_devices_are_told_from_other_requests() {
        let output = |name: &str| Ask::Output(name.into());
        for (text, ask) in [
            ("Volume 30%.", Ask::Volume(30)),
            ("Set the volume to thirty percent, please", Ask::Volume(30)),
            ("Jarvis, volume to max", Ask::Volume(100)),
            ("turn it down to 5", Ask::Volume(5)),
            ("Mets le volume à 30 %.", Ask::Volume(30)),
            ("mets le son à vingt-cinq pour cent", Ask::Volume(25)),
            ("mets le volume à fond", Ask::Volume(100)),
            ("Switch to headphones.", output("headphones")),
            ("use my headset", output("headset")),
            ("Passe sur le casque", output("casque")),
            ("Mets le son sur les enceintes", output("enceintes")),
            ("play the sound on Arctis", output("arctis")),
        ] {
            assert_eq!(parse(text).map(|(ask, _)| ask), Some(ask), "{text}");
        }
        for text in [
            "volume up",
            "volume mixer",
            "volume 130",
            "volume 3 of the manga",
            "switch to Obsidian",
            "switch to the speaker settings",
            "switch to gaming mode",
            "use a comma here",
            "passe en mode jeu",
        ] {
            assert_eq!(parse(text), None, "{text}");
        }
    }

    #[test]
    fn the_sound_goes_to_the_device_that_was_named() {
        let audio = FakeBackend::new();
        let id = |id: &str| DeviceId::new(id).unwrap();
        for (key, name) in [
            ("a", "Speakers (Realtek Audio)"),
            ("b", "Speakers (USB Gaming Headset)"),
            ("c", "Headphones (WH-1000XM5)"),
        ] {
            audio.connect_device(OutputDevice::new(id(key), name, DeviceState::Active));
        }
        let now = || audio.output_devices().unwrap().default_output_id;
        switch(&audio, "headphones", English).unwrap();
        assert_eq!(now(), Some(id("b")));
        // Said again, it goes to the other pair.
        switch(&audio, "casque", French).unwrap();
        assert_eq!(now(), Some(id("c")));
        let said = switch(&audio, "speakers", English).unwrap();
        assert_eq!(now(), Some(id("a")));
        assert_eq!(said, "Sound is on Speakers (Realtek Audio).");
        switch(&audio, "wh-1000", English).unwrap();
        assert_eq!(now(), Some(id("c")));
        let said = switch(&audio, "tv", English).unwrap();
        assert!(said.starts_with("I can't find tv. I can see: Speakers"));
        assert_eq!(now(), Some(id("c")));
    }
}
