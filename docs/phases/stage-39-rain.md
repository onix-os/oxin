# Stage 39 — Windows Open and Close in the Rain

**What it is.** Windows open and close in a Matrix-style rain of glyphs,
after the floats of [hexe](https://github.com/termworks/hexe), the terminal
multiplexer:

- **Opening:** columns of glyphs fall down the window and uncover it as they
  go. Above each column's head the window shows, tinted where the trail
  still falls over it; below, what was behind it.
- **Closing:** the same fall wipes the window away. Below each head the
  window is still there; behind the head only the glyphs, fading out.
- **The columns:** each starts a little sooner or later than the next, falls
  a little faster or slower, and trails 6 to 13 glyphs. The head is the
  brightest glyph, and the trail fades behind it. Now and then a glyph
  changes.

It is the default open and close style. `style = "fade"` brings back fading
and growing in, and fading and shrinking out (stage 36). A scratchpad hides
and comes back the same way, as hexe's floats do: hiding it is its closing,
showing it again its opening, with the same settings.

**Gate:** *the `anim-rain` scenario passes on 0xin's own renderer, and on
wlroots' drawing, where a window is just there and then just gone. It checks
that:*

- *a third of the way into opening, the top of the window is uncovered, its
  bottom not yet, and green glyphs fall over it;*
- *half-way into closing, the top is gone, the bottom is still there, and
  green glyphs fall;*
- *none are left once the window is open, nor once it is gone.*

*The `anim-scratchpad` scenario checks that a scratchpad hiding and coming
back rains too, and is just gone and just back on wlroots' drawing.*

*Their configs make the timing slow enough for a screenshot to land mid-way,
and the rain pure green, so its glyphs can be counted. The fade scenarios
(`anim-open`, `anim-close`) still pass with `style = "fade"`. Unit tests cover
the rain's layout and the two settings.*

## Settings

```lua
oxin.animations = { open = 360, close = 380, style = "rain" }   -- the defaults
oxin.animations = { open = 150, close = 150, style = "fade" }   -- stage 36's look
oxin.rain_colors = { { 0.35, 0.65, 1.0 }, { 0.6, 0.4, 1.0 } }   -- one per column
```

- **Timing.** The default open and close times went from 150 ms to hexe's 360
  and 380 ms: at 150 the rain is over before it can be seen. A fade looks
  right at 150.
- **Colours.** `rain_colors` takes up to eight colours, and each column falls
  in one of them. Unset, or `{}`, the rain falls in the focused border's
  colour (`border_color_focused`), so a theme that sets that colours the
  rain too.

## How it works

- **Laying the rain out** (`src/rain.rs`, since moved to kine's
  `kine::effects::rain`, which forn and krax share; 0xin pins it in
  `Cargo.toml`, and a fingerprint test in `src/anim.rs` holds it to the rain
  described here). The window, with its border, is
  cut into cells of 12 × 18 logical pixels. Each column gets its start,
  speed, trail length and colour from a hash of its number and the run's
  seed, as hexe does, so every window falls a little differently. From how
  far along the animation is, `visible` gives what of the window shows and
  `quads` the tints and glyphs over it, all as boxes in the window. That part
  needs no GPU and is unit-tested.
- **Scratchpads** (`src/scratchpad.rs`). Hiding one starts its closing
  before its scene tree is switched off, so what rains away is a copy of it
  as it was, as for a window that unmapped. Showing it again, or bringing it
  over from another workspace, starts its opening once it is in place.
- **Timing** (`src/anim.rs`). Opening and closing keep their clock (`Timer`,
  since stage 40 kine's `Timeline`) and carry the run's seed. Each frame, the window's `Look` holds the rain at
  that moment: easing out as it opens, and easing in and out as it closes, as
  hexe's do.
- **Drawing** (`src/render/frame.rs`). Everything in a raining window is cut
  to what the rain has uncovered: its surfaces, border and menus. Nothing in
  it hides what is below it meanwhile. Over the window, the rain is drawn in
  one batch: a tint over the window, then the glyphs.
- **The glyphs** (`src/render/gl.rs`). The glyphs are 33 bitmaps of 5 × 7
  pixels, drawn by hand: digits, shapes like half-width katakana, and a few
  marks. They sit in one small texture, uploaded once when the renderer
  starts. They are drawn at twice their size, with pixels kept square. A
  shader of its own colours each glyph, and the vertices carry the colours,
  so the whole rain is one draw.

## Tradeoffs

- **Our renderer only.** When wlroots draws, a window just appears and
  disappears, as with the fade.
- **A bitmap font of our own**, because 0xin takes no font crate. The
  glyphs look like the film's, not like hexe's terminal font.
- **Menus are cut too.** A menu open over the window's edge is cut to the
  window's box while the rain falls, which is rare when opening or closing.
- **Cells, not pixels.** The window is uncovered a cell at a time, as hexe's
  terminal cells are. At 360 ms a head crosses two or three cells a frame.
