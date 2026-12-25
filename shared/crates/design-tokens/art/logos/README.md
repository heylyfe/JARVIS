# App logos

One SVG per app, all our own drawings. Open one in a browser to see it.
`src/ui/logo.rs` draws them at any size; `IconKind` in `src/ui/components.rs` names them.

- **One object per app**, straight on, on a 128 by 128 grid. The outline is the object, no tile behind it.
- **Solid colours only.** Two to four tones of one colour, plus small rose, cobalt, butter or paper accents.
- **A darker front edge** of 6 to 8 units along the bottom gives it weight. No blur, no gradients.
- **Fine detail** goes in `<g class="d">` and is dropped at 24 px and below. `<g class="s">` is drawn only there.
- It must read at 16 px on paper (`#F5F5F2`) and on ink (`#17171B`).

The drawer knows only what these files use: one tag per line; `path` with absolute `M L H V C Q Z`,
numbers apart by spaces; `rect`; `circle`; `fill`; round strokes (`stroke`, `stroke-width`);
`g` with a class or a `clip-path`; one shape per `clipPath`, defined right before it is used.

To add one: save `<setup id>.svg` here and add it to `IconKind` (the list, `for_app` and `svg`).
