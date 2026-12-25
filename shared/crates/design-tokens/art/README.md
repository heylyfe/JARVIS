# ASCII pictures

One set, shown only in empty windows through `design_tokens::ui::art`. Each
picture shows what its app does, with the same light from the left, one rose
part and one small movement that loops.

| Picture | App | Movement |
|---|---|---|
| envelope | Mail | a stamped letter slides in and out |
| picture | Preview | the sun sets and rises beside Mount Fuji |
| record | Media | the record turns |
| cat | Launcher, nothing found | a beckoning cat (maneki-neko) waves and blinks |

- **Drawings:** our own, in `drawings.js` (SVG shapes, one entry per frame).
  Nothing traced or copied. The script is not part of any build.
- **Turned into text with:** [Grainrad](https://grainrad.com/) v1.0.2 on
  2026-12-22, effect ASCII, scale 2, standard characters, export Text. It ran
  in the browser; none of its code is in LyfeOS.
- **Terms:** Grainrad shows no licence or terms page. Its
  [About page](https://grainrad.com/about) says the tool is free.

To make one again: draw the `ink` and `rose` part of every frame as 538 x 432
PNGs on black (view box 440 x 352; `size` in the script has the cat's own), run each through Grainrad, blank the ink
where rose has a letter, cut the same empty border off all of them, and join
the frames with a line `~`. The playing order is in `src/ui/art.rs`. The test
`ascii_art_fits_its_space_or_stays_out` checks the result.

## Dream and Cat, the startups

`src/ui/startup.rs` plays them. Our own drawings again, in `startup.js`: a
moon, two banks of clouds, and a cat in 18 poses.

| File | Holds |
|---|---|
| `startup.js` | the drawings, as code |
| `startup-build.js` | draws them, gets the letters from Grainrad (same settings and terms as above) and each letter's colour from the drawing |
| `startup-cat.txt`, `startup-moon.txt`, `startup-clouds.txt` | the result: a line of colours, then per frame its rows of letters and its rows of colours |

`src/ui/startup/kitten.rs` plays another cat, when the person has one: a file
of three such drawings parted by a line `=`, a kitten (9 poses, 69 x 64), a
strip of grass that repeats (208 x 32) and the word LyfeOS (a frame for each
letter, 104 x 42). It is not in Git, see `apps/backgrounds/README.md`.

The phase of the moon, the stars, the light on the cat and its whiskers are
worked out while it plays. To make them again: `node startup-build.js`, with
Playwright's Chromium and internet.
