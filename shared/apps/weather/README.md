# Weather

The weather for one city, in one small window: now, the next 24 hours and seven days. The first thing it says is whether you need an umbrella, and from when. The picture is a small woodblock print, drawn in code, that follows the weather and the time of day in that city.

Type a city and press Enter. When several have that name, pick one, or type more: `Paris, Texas`. The city is remembered in `%APPDATA%\LyfeOS\Weather\place.json`, the only file this app writes.

## What it asks, and whom

| When | Sent to | What |
|---|---|---|
| You press Enter or Search | `geocoding-api.open-meteo.com` | The city name you typed |
| The window opens, you press Refresh, or you come back to it after 15 minutes | `api.open-meteo.com` | The position of the city's centre, from the city list |

- No account, no key, no location service, nothing about you. As with any website, [Open-Meteo](https://open-meteo.com/en/terms) sees the internet address; it says it deletes its logs after 90 days.
- Nothing runs in the background, and there is no timer. Closing the window ends the program.
- Encryption, certificates and proxy settings are Windows' own (WinHTTP).

## Terms

Forecasts are by [Open-Meteo.com](https://open-meteo.com/) and city names by [GeoNames](https://www.geonames.org/), both under [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/). The links at the bottom of the window are required: keep them. The free service is for **non-commercial use only**.

## Not here

More than one city, °F, warnings, maps, notifications. Ask before adding: each one makes it heavier.

## Checked

Six Linux tests cover the words, the numbers, city names, gaps in an answer, time zones and the pictures.

Real forecasts were checked on 2026-12-23 against MET Norway and airport reports, for Paris, London, New York, Tokyo, Sydney, Delhi, Chamonix and Tromsø:

- Local clocks were right in all eight. Sunrise and sunset matched MET Norway to the minute (Tromsø correctly has none in December).
- Hourly temperatures were on average 0.2 to 1.2 °C from MET Norway, and 2.5 °C in New York. That gap comes from the forecast itself, not from how the app reads it. Delhi's hours could not be compared.
- The check led to four fixes: rain announced too late, a rain icon on dry days, hours shifted in half-hour time zones, and mountain heights.

A real city search and a real forecast also ran together in Wine 9. The pictures in the pull request show an invented forecast. **Never run on Windows.**

Wine behind a proxy can send the second question to the wrong site ("No connection" or "error 404"). Switching off WinHTTP keep-alive in a test copy avoids it.
