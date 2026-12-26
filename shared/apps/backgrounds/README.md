# Backgrounds

The library behind **Wallpaper and look** in Settings: pictures for the desktop and the lock screen, and the startup picture at the first sign-in.

Pick a picture, then **Use on desktop** or **Use on lock screen**. **Put mine back** returns what you had. It changes only your own user account, needs no admin rights, and nothing runs in the background.

## The pictures

The photos are not in Git. Settings shows the `.jpg` and `.png` files in the `pictures` folder beside its exe, by name. A file called `Lake gate, Chulho Choi.jpg` shows as "Lake gate, photo by Chulho Choi". `scripts/build-pack.ps1` copies them from `D:\LyfeOS\pictures`. Sources and licences: [docs/THIRD_PARTY.md](../../docs/THIRD_PARTY.md).

The last three, Bloom (a rose), Dream (a moon over clouds) and Cat, are drawn by the app at the size of your screen, a little low so the lock screen's clock stays clear.

### A cat of your own

With `startup-cat.txt` in the same `pictures` folder, Cat is the kitten in the grass under tall LyfeOS letters, and fills the screen. Without it, or with a broken file, Cat is the ginger one drawn for LyfeOS. The file is not in Git, because the photo it was made from has no known source or licence: personal use only, never in a pack for others.

## The startup picture

`settings --at-next-sign-in` plays Bloom, Dream or Cat, whichever `appearance.startup` names, once, on the whole main screen, after the next normal Windows sign-in. Setup asks for it after the first install. It takes 12 seconds, at 24 pictures a second. Any key, any click or another window ends it at once. If Windows does not give it the keyboard, a click, Esc, Space or Enter still do. With Windows' animations off, one still picture shows for 4 seconds. `settings --play` plays it now.

It uses a `RunOnce` value for this user. Windows deletes that value before it runs the program, so it cannot play at every sign-in. It is not part of the sign-in and asks for nothing.

## What it keeps

In `%LOCALAPPDATA%\LyfeOS\Backgrounds`:

| File | Why |
|---|---|
| `ours\` | The pictures in use, so they stay if you remove the app |
| `before.json` | Which pictures you had on each monitor |
| `desktop-*`, `lock.*` | Copies of them, for when the originals are gone |

A picture you chose in Windows afterwards is yours: **Put mine back** leaves it alone.

## Limits

- A slideshow or Windows Spotlight is switched off by a change, as in Windows' own settings. The last picture comes back; the slideshow or Spotlight has to be turned on again in Settings. The app says so.
- One picture for all monitors.
- An IT policy that fixes the lock screen wins; the app says the lock screen did not change.

## Checked

The list, the notes and putting back are tested on Linux and in Wine, the last one against a stand-in for Windows' desktop with two monitors. The page in Settings and the flower ran in Wine 9. Wine has neither the real desktop nor the lock screen interface, so **changing the real pictures has never been tried. Never run on Windows.** Steps: [docs/setup/OWNER-TEST.md](../../docs/setup/OWNER-TEST.md), Part F.
