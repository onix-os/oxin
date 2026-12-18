# Stage 40 — Open and Close Styles from kine

**What it is.** How a window opens and closes is one of the styles of
[kine](https://github.com/sn3rt/kine), the animation crate 0xin shares with
the user's other tools (forn, krax, buff). kine works out how a window looks
at each moment; 0xin's renderer draws that. Three styles are drawn so far:

- **`rain`** (stage 39, the default): glyphs rain down the window.
- **`fade`** (stage 36): it fades and grows in, and fades and shrinks out.
- **`crt`**: it switches off like an old tube. The picture squashes into a
  bright band, its scanlines showing, then into a line that narrows to a dot
  and fades. Opening plays that backwards: a dot grows into a line, and the
  line into the window.

A style kine has that 0xin doesn't draw yet is refused when the config loads,
with the list of the ones it does. `shockwave` is refused for another reason:
it is a pulse, which starts and ends with the window as it is, not a way to
open or close.

**Gate:** *the `anim-crt` scenario passes on 0xin's own renderer and on
wlroots' drawing, where a window is just there and then just gone. It checks
that:*

- *a second into closing (of three), the window is squashed to a band through
  the middle, a little wider than it was, washed nearly white, and every
  other row is darker;*
- *a second into opening, it is a thin line through the middle, nothing above
  it;*
- *it is gone at the end.*

*`anim-open`, `anim-close`, `anim-rain` and `anim-scratchpad` still pass,
now that fade and rain also go through kine. Unit tests cover each style's
look at its start, middle and end, and the setting's errors.*

## Settings

```lua
oxin.animations = { open = 360, close = 380, style = "crt" }
```

The defaults' 360 and 380 ms suit the CRT too. Each half of it has its own
easing in kine, so no curve needs setting.

## How it works

- **The clock** (`src/anim.rs`). Opening and closing run on kine's
  `Timeline`, which carries the run's seed for the rain. The `Timer` around
  it keeps the style the window started with, so a reload partway through
  doesn't switch looks halfway.
- **The look.** Each frame, `look_at` asks kine how the window looks now:
  - `fade`: `FadeZoom` (alpha and one scale);
  - `rain`: `Rain::from_timeline` (where the rain is);
  - `crt`: `CrtCollapse::frame` (alpha; a scale across and one down; the
    brightness; how strong the scanlines are).

  kine's rule for transitions is that `t = 0` is the window intact and
  `t = 1` gone, so opening is closing played backwards (`Timeline::t_out`).
- **Squashing** (`src/render/frame.rs`). The window's box is scaled about its
  centre, across and down separately, with its surfaces, border and menus
  inside it. The corner radius shrinks with the shorter side.
- **Brightness and scanlines** (`src/render/gl.rs`). The texture shader takes
  a `tone`:
  - brightness above 1 washes the colours towards white, all white at 2, like
    an overdriven tube; below 1 it darkens them;
  - every other line of pixels is darkened by up to half, counted from the
    window's centre, one line per pixel of the output's scale;
  - on an output turned on its side, the lines still run across the screen.

  Solid parts (the border's edges) get the same brightness, worked out on the
  CPU, without scanlines. A window not switching off or on draws as before.

## Tradeoffs

- **Our renderer only.** As with the fade and the rain, a window just appears
  and disappears when wlroots draws.
- **The squash moves the geometry; it isn't done per pixel.** kine also ships
  the CRT as a GLSL function that remaps each pixel. 0xin draws a window as
  many pieces (surfaces, menus, border edges and corners), so it scales those
  pieces instead, which gives the same picture. kine's `CrtFrame` is meant for
  this use. One difference: kine's GLSL lights the dot with a radial spot, but
  `CrtFrame` only gives one brightness for the whole window, so 0xin's dot is
  lit evenly.

## The other kine styles

kine says what each style needs from a renderer (`AnimStyle::render_kind`):

| Kind | Styles | What 0xin needs to draw it |
|---|---|---|
| Transform | `fade` | Done |
| Cells | `rain`, `dissolve` | The rain is done. `dissolve` lifts pieces of the window, which needs one batched draw of many textured quads per surface, and room above the window's top edge |
| Shader | `crt`, `ember`, `shockwave` | `crt` is done, through its frame state. `ember` needs a per-pixel burn mask in the texture shader, and highp floats (`needs_highp_shader`): 0xin must check the GPU has them and refuse `ember` where it doesn't, such as the PinePhone's Mali-400. `shockwave` is a pulse, so it needs a trigger (an urgent window, say) |
| Mesh | `suction`, `vortex`, `origami` | Windows drawn as a grid of vertices, each placed by kine's `DeformField`. The same grid would give wobbly windows (`jelly`), driven by the springs' speed |
