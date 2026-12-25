//! "What's the weather?", from the same source and city as the Weather app.

use crate::quick_answers::asked;
use lyfe_voice::contract::Language::{self, English, French};
use weather_core::{
    forecast_path, read_places, search_path, sky, Forecast, Place, Sky, FORECAST_HOST,
    GEOCODING_HOST,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum About {
    Now,
    Tomorrow,
    Rain,
}

const NOW: &[&str] = &[
    "weather",
    "the weather",
    "what is the weather",
    "what is the weather like",
    "how is the weather",
    "what is the weather today",
    "what is the weather like today",
    "weather today",
    "what is the temperature",
    "what is the temperature outside",
    "how cold is it",
    "how cold is it outside",
    "how hot is it",
    "how warm is it outside",
];
const NOW_FR: &[&str] = &[
    "météo",
    "la météo",
    "quel temps fait-il",
    "quel temps fait il",
    "il fait quel temps",
    "quelle est la météo",
    "donne-moi la météo",
    "c'est quoi la météo",
    "il fait combien dehors",
    "quelle température fait-il",
    "météo du jour",
];
const TOMORROW: &[&str] = &[
    "weather tomorrow",
    "what is the weather tomorrow",
    "what is the weather like tomorrow",
    "tomorrow's weather",
    "what is tomorrow's weather",
];
const TOMORROW_FR: &[&str] = &[
    "météo de demain",
    "météo demain",
    "quel temps fera-t-il demain",
    "il fera quel temps demain",
    "quelle est la météo de demain",
];
const RAIN: &[&str] = &[
    "will it rain",
    "will it rain today",
    "is it going to rain",
    "is it going to rain today",
    "do i need an umbrella",
    "do i need an umbrella today",
    "is it raining",
    "will it snow",
    "will it snow today",
];
const RAIN_FR: &[&str] = &[
    "est-ce qu'il va pleuvoir",
    "il va pleuvoir",
    "va-t-il pleuvoir",
    "est-ce qu'il pleut",
    "est-ce que j'ai besoin d'un parapluie",
    "j'ai besoin d'un parapluie",
    "est-ce qu'il va neiger",
    "il va neiger",
];

/// What to tell, the city if one was named, and the language.
fn parse(text: &str) -> Option<(About, Option<String>, Language)> {
    let said = asked(text);
    for (about, phrases, language) in [
        (About::Now, NOW, English),
        (About::Now, NOW_FR, French),
        (About::Tomorrow, TOMORROW, English),
        (About::Tomorrow, TOMORROW_FR, French),
        (About::Rain, RAIN, English),
        (About::Rain, RAIN_FR, French),
    ] {
        if phrases.contains(&said.as_str()) {
            return Some((about, None, language));
        }
        let joins = if language == French {
            [" à ", " au "]
        } else {
            [" in ", " for "]
        };
        let city = joins.iter().find_map(|join| {
            let (what, city) = said.split_once(join)?;
            // "the weather in the next hours" is no city.
            (phrases.contains(&what) && !city.starts_with("the ")).then(|| city.to_string())
        });
        if city.is_some() {
            return Some((about, city, language));
        }
    }
    None
}

pub(crate) fn answer(text: &str) -> Option<(String, Language)> {
    let (about, city, language) = parse(text)?;
    let said = place(city.as_deref(), language).and_then(|place| {
        let json = get(FORECAST_HOST, &forecast_path(&place));
        match json.and_then(|json| Forecast::read(&json)) {
            Ok(forecast) => Ok(tell(about, &place, &forecast, language)),
            Err(error) => Err(no_answer(&error, language)),
        }
    });
    Some((said.unwrap_or_else(|sorry| sorry), language))
}

fn no_answer(error: &str, language: Language) -> String {
    eprintln!("jarvis-host: the weather did not come: {error}");
    if error.contains("needs Windows") {
        return match language {
            French => "La météo n'est disponible que sous Windows.".into(),
            _ => "The weather needs Windows.".into(),
        };
    }
    match language {
        French => "Je n'arrive pas à joindre la météo.".into(),
        _ => "I can't reach the weather service.".into(),
    }
}

/// The city that was named, else the one of the Weather app.
fn place(city: Option<&str>, language: Language) -> Result<Place, String> {
    if let Some(city) = city {
        let found = search_path(city)
            .ok_or_else(|| "the name is too short".to_string())
            .and_then(|path| get(GEOCODING_HOST, &path))
            .and_then(|json| read_places(&json, city))
            .map_err(|error| no_answer(&error, language))?;
        return found.into_iter().next().ok_or_else(|| match language {
            French => "Je ne trouve pas cette ville.".into(),
            _ => "I can't find that city.".into(),
        });
    }
    std::env::var_os("APPDATA")
        .map(|folder| std::path::Path::new(&folder).join("LyfeOS/Weather/place.json"))
        .and_then(|file| std::fs::read_to_string(file).ok())
        .and_then(|text| Place::from_file(&text))
        .ok_or_else(|| match language {
            French => {
                "Choisissez d'abord votre ville dans l'application Weather, ou nommez-en une."
                    .into()
            }
            _ => "Pick your city in the Weather app first, or name one.".into(),
        })
}

fn tell(about: About, place: &Place, forecast: &Forecast, language: Language) -> String {
    let degrees = |value: f64| format!("{:.0}", value.round() + 0.0);
    let name = &place.name;
    let day = |index: usize| {
        let day = &forecast.days[index];
        (degrees(day.low), degrees(day.high), sky(day.code))
    };
    let dry = forecast.advice().starts_with("Dry");
    match (about, language) {
        (About::Rain, French) if dry => {
            format!("Pas de pluie prévue à {name} dans les prochaines 24 heures.")
        }
        (About::Rain, French) => {
            format!("Oui, c'est possible à {name} dans les prochaines 24 heures.")
        }
        (About::Rain, _) => format!("In {name}: {}.", lower_first(&forecast.advice())),
        (About::Tomorrow, _) if forecast.days.len() < 2 => {
            no_answer("no day after today", language)
        }
        (About::Tomorrow, French) => {
            let (low, high, (kind, _)) = day(1);
            format!(
                "Demain à {name} : {}, entre {low} et {high} degrés.",
                in_french(kind)
            )
        }
        (About::Tomorrow, _) => {
            let (low, high, (_, words)) = day(1);
            format!(
                "Tomorrow in {name}: {}, {low} to {high} degrees.",
                words.to_lowercase()
            )
        }
        (About::Now, French) => {
            let (_, high, _) = day(0);
            let rain = if dry {
                "Pas de pluie prévue."
            } else {
                "Il peut pleuvoir ou neiger."
            };
            format!(
                "Il fait {} degrés à {name}, {}. Maximum {high} aujourd'hui. {rain}",
                degrees(forecast.now.temperature),
                in_french(sky(forecast.now.code).0),
            )
        }
        (About::Now, _) => {
            let (_, high, _) = day(0);
            format!(
                "It's {} degrees in {name}, {}. High of {high} today. {}.",
                degrees(forecast.now.temperature),
                sky(forecast.now.code).1.to_lowercase(),
                forecast.advice(),
            )
        }
    }
}

fn lower_first(text: &str) -> String {
    let mut chars = text.chars();
    let first = chars.next().map(|c| c.to_lowercase().to_string());
    first.unwrap_or_default() + chars.as_str()
}

fn in_french(sky: Sky) -> &'static str {
    match sky {
        Sky::Clear => "ciel dégagé",
        Sky::Partly => "quelques nuages",
        Sky::Cloudy => "ciel couvert",
        Sky::Fog => "brouillard",
        Sky::Rain => "pluie",
        Sky::Snow => "neige",
        Sky::Thunder => "orage",
    }
}

#[cfg(windows)]
fn get(host: &str, path: &str) -> Result<String, String> {
    weather_core::http::get(host, path)
}

#[cfg(not(windows))]
fn get(_host: &str, _path: &str) -> Result<String, String> {
    Err("the weather needs Windows".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use weather_core::{Day, Hour, Now};

    #[test]
    fn questions_about_the_weather_are_understood() {
        for (text, about, city) in [
            ("What's the weather like?", About::Now, None),
            (
                "What's the weather in New York?",
                About::Now,
                Some("new york"),
            ),
            ("Quel temps fait-il à Lyon ?", About::Now, Some("lyon")),
            ("weather tomorrow", About::Tomorrow, None),
            ("Do I need an umbrella?", About::Rain, None),
            ("Est-ce qu'il va pleuvoir ?", About::Rain, None),
        ] {
            let (found, place, _) = parse(text).expect(text);
            assert_eq!((found, place.as_deref()), (about, city), "{text}");
        }
        for text in [
            "what is the weather in the next hours",
            "open weather",
            "weather the storm",
        ] {
            assert_eq!(parse(text), None, "{text}");
        }
    }

    #[test]
    fn the_answer_is_short_and_in_the_right_language() {
        let hour = |time: &str| Hour {
            time: format!("2026-12-23T{time}"),
            temperature: 8.0,
            rain_chance: Some(5.0),
            rain: 0.0,
            code: 2,
        };
        let day = |code, low, high| Day {
            date: "2026-12-23".into(),
            code,
            low,
            high,
            rain_chance: Some(5.0),
            sunrise: String::new(),
            sunset: String::new(),
        };
        let mut forecast = Forecast {
            now: Now {
                time: "2026-12-23T14:05".into(),
                temperature: -0.3,
                feels_like: 5.0,
                humidity: 70.0,
                wind: 10.0,
                code: 2,
                is_day: true,
            },
            hours: vec![hour("14:00"), hour("15:00"), hour("16:00")],
            days: vec![day(2, 3.0, 9.4), day(61, 4.0, 11.0)],
        };
        let place = Place {
            name: "Lyon".into(),
            region: String::new(),
            country: "France".into(),
            latitude: 45.7,
            longitude: 4.8,
        };
        let say = |forecast: &Forecast, about, language| tell(about, &place, forecast, language);
        assert_eq!(
            say(&forecast, About::Now, English),
            "It's 0 degrees in Lyon, partly cloudy. High of 9 today. Dry for the next 24 hours."
        );
        assert_eq!(
            say(&forecast, About::Tomorrow, French),
            "Demain à Lyon : pluie, entre 4 et 11 degrés."
        );
        forecast.hours[2].rain = 2.0;
        forecast.hours[2].code = 63;
        assert_eq!(
            say(&forecast, About::Rain, English),
            "In Lyon: rain from about 15:00. Take an umbrella."
        );
    }
}
