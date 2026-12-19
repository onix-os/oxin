# Stage 41 — Windows Burn and Dissolve

**What it is.** Two more of [kine](https://github.com/sn3rt/kine)'s open and
close styles:

- **`ember`**: the window burns away like paper. The burn starts at the
  bottom and eats upward in noisy patches, a glowing rim (deep red to orange,
  yellow and white) at its edge, and what burns drifts up as it goes.
  Opening plays it backwards: the window comes back out of the ash, the top
  first.
- **`dissolve`**: the window comes apart in the rain's cells. Column by
  column they lift off, washed in a tint, shimmer into glyphs and evaporate
  into dots, leaving a wake below them. They may rise into the room above the
  window. Opening plays that backwards.

Both are drawn evenly over the animation's time: kine eases them itself.

**Gate:** *the `anim-ember` and `anim-dissolve` scenarios pass on 0xin's own
renderer and on wlroots' drawing, where a window is just there and then just
gone.*

- *`anim-ember` checks that half-way, the bottom third has more burnt away
  and less of the window left than the top third, closing and opening, and
  that the edge glows.*
- *`anim-dissolve` checks, for a window with room above it, that cells rise
  into that room and are washed in the tint (pure green there), closing and
  opening, and that nothing is left once it is open or gone.*

*`ab-renderer` at scale 1 and 1.5 still matches wlroots, and the other
animation scenarios still pass. Unit tests cover each style's look and the
fade it falls back on.*

## Settings

```lua
oxin.animations = { open = 600, close = 600, style = "ember" }
oxin.animations = { style = "dissolve" }
oxin.rain_colors = { { 0.0, 1.0, 0.4 } }   -- the dissolve's tint: the first colour
```

The dissolve is tinted the rain's first colour, so with `rain_colors` unset it
takes the focused border's, like the rain.

## How it works

- **The look** (`src/anim.rs`). For these two styles `look_at` adds an
  `Effect` to the window's look: `Burn` or `Lift`, how far (`t`, 0 whole, 1
  gone; `Timeline::t_out`, so opening plays backwards) and the run's seed. The
  rest of the look is a fade (`FadeZoom`), which is what a window gets where
  the effect can't be drawn.
- **A texture of its own** (`src/render/frame.rs`, `gl::Captures`). Neither
  effect can be drawn piece by piece: the ember pulls pixels from further
  down the window as they burn, and the dissolve moves whole cells of it.
  So a window with an effect is walked, with its border, into a texture of
  its own first (`Capture`): upright, at the output's scale, as a client's
  buffer would be, so it goes onto a turned output the same way. The rest of
  the frame is still drawn straight into the output's buffer. The texture is
  kept from frame to frame while the window animates (per window and output)
  and dropped once a frame no longer needs it.
- **Burning** (`gl::draw_ember`). kine ships the burn as GLSL
  (`kine::shaders::gles2`, its `shaders` feature): for each pixel, how much
  of the window is left there, how hot it glows, and where in the window to
  take it from. 0xin's ember program wraps that: it samples the window's
  texture where kine says, tints it with kine's ember colours by the heat,
  and draws it with its alpha. The seed, the noise's scale, the rim's width,
  the burn's direction and the drift are kine's `Ember`.
- **Dissolving** (`lift`). kine lays the dissolve out in pixels
  (`DissolveField::pixel_frame`), in the rain's cells: the parts still in
  place, the pieces lifting (where from, where to, how faded), and the
  glyphs, tints and wake over them. The parts and pieces are drawn from the
  window's texture in one batched draw (`gl::draw_batch`, the rain's glyph
  draw with another fragment shader); a tint wash over each piece, the glyphs
  and the wake go through the rain's glyph draw.
- **highp floats.** kine's noise needs them in the fragment shader
  (`AnimStyle::needs_highp_shader`). 0xin asks the GPU
  (`glGetShaderPrecisionFormat`) when it compiles its programs; without them
  there is no ember program, a log line says so, and a window set to burn
  fades instead.

## Tradeoffs

- **Our renderer only.** As with the other styles, a window just appears and
  disappears when wlroots draws.
- **An extra texture for each window that burns or dissolves**, the size of
  the window, for as long as it does. Every other window is still drawn
  straight into the output's buffer.
- **The window is cut to its box and border while it goes.** A menu sticking
  out of it is left out of the texture. A closing window's menus are gone by
  then anyway.
- **The dissolve's look is kine's defaults** (`DissolveConfig`): a strong
  tint, cells that lift a little and fade as they rise. Changing that is
  kine's to do, or a setting to add here later.
- **The dissolve's cells rise at most six cells above the window**
  (`LIFT_ROOM`), and no higher: further up they are dropped.
