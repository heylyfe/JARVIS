# Jarvis v0.3.9

Jarvis v0.3.9 makes the talk key, voice, memory, Echo, calendar typing and picture restore more reliable.

## What changed for you

- **Talk key with the pill open:** Ctrl+Alt+J now works while the wake pill is showing. The pill no longer takes the key press for itself, so holding the keys starts listening as before.
- **Voice through a short sound glitch:** a short audio drop or a device change keeps listening instead of ending the turn. If the microphone is really lost, Jarvis still says so, and now gives the real reason even when some audio was waiting. A lost microphone cannot leave Jarvis listening forever.
- **Jarvis keeps its own memory out of memory warnings:** Jarvis no longer counts the memory its own language model and voice workers use as another program's memory, so it does not unload its own models to free memory it already owns. The engine started by Jarvis Settings is counted too. Jarvis still unloads when the PC really is short of memory.
- **Echo on the desktop:** Echo now prefers a field over its label when both have the same name. When the desktop is empty because desktop icons are hidden, Echo says how to show them instead of guessing.
- **Calendar quick add typos:** the quick add now understands common misspellings and short forms of today and tomorrow, such as "tommorow", "tmrw", "tmr" and "demain". It still uses the local date around midnight.
- **"Put mine back":** putting your lock screen and desktop back now puts both pictures back even if Windows reports an error for a change that worked. If one part fails, the message names that part and keeps it for another try. An unplugged screen is ignored.

## Still needs a hand test on a Windows PC

- Push Ctrl+Alt+J with the wake pill open, with another app full screen, and after restarting the pill. Check that another app cannot take the keys.
- With a real microphone, check that a short glitch and a device change keep listening. Unplug the microphone and check that Jarvis gives the real reason and stops.
- On a PC with less than 16 GB of memory, with the engine started by Jarvis Settings, check that Jarvis does not unload its own models when memory is fine, and still unloads when memory is truly short.
- Check Echo with desktop icons shown and hidden, and check a label and a field with the same name.
- Type calendar quick add near midnight ("dentist tommorow 3pm") and check it lands on the next local day.
- Make one part of "Put mine back" fail (lock screen or one screen) and check that the message names it, the other part is back, and a retry fixes the failed part.
- Retest the v0.3.8 fixes: first-run setup, model download and resume, tray Quit during an Echo task, panic stop mid-click, and two settings screens open at once.

## Files

- **Windows**: `Jarvis-v0.3.9-windows-x64.zip`
- **Linux**: `Jarvis-v0.3.9-linux-x64.zip` (no `fr-de.tzf`; English listening works with `en-ru-uk.tzf`)

Sizes and SHA-256 are listed in the GitHub release notes for v0.3.9.
