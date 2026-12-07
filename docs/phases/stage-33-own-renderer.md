# Stage 33 — Our Own Renderer

**What it is.** 0xin draws its output frames itself, with its own GLES2 shaders
in Rust (`src/render/`), instead of handing them to wlroots' scene renderer.
wlroots still keeps the scene graph and works out what changed; only the
drawing is ours. The point is rounded window corners at almost no cost:
they are now cut in the same pass that draws the window, the way Hyprland
does it, instead of by the per-commit mask of
[Stage 26](stage-26-rounded-window-corners.md), which is gone.

**Gate:** *With `corner_radius = 0`, a frame drawn by 0xin matches the one
wlroots draws pixel for pixel — tiled and floating windows, borders, a
wallpaper, translucent windows, the cursor, buffer transforms, viewporter
crops, and through a fullscreen window and back. At fractional scale or on a
rotated output the two differ by at most one level in a handful of pixels.
With a radius, corners are rounded over anything behind them, on rotated and
fractionally scaled outputs too, with no extra copy or GPU stall per commit.*

## Why

wlroots' scene renderer has no place to hook a shader, so Stage 26 rounded
corners *before* drawing: on every commit of a window touching a corner it
stalled the GPU (`glFinish`) and copied the whole window through a mask
into a buffer of its own. That is a full extra pass per frame for a video or
a scrolling browser, and an extra buffer chain per window.

Compared before building (wlroots 0.19.3 source, Hyprland v0.57.2):

| | wlroots scene | Hyprland | 0xin |
|---|---|---|---|
| Draws into | the output's buffer | its own work buffer, then copies (for blur, HDR, screen shaders) | the output's buffer |
| Damage | buffer-age damage ring | its own, buffer age | wlroots' ring, read as is |
| Hidden parts | visibility kept up as nodes change | per frame, top-down: damage minus what is opaque above | per frame, top-down |
| Corners | — | in the window's shader | in the window's shader |
| Fullscreen | direct scanout | direct scanout | handed to wlroots, which scans out |

0xin has none of the effects that need Hyprland's work buffer, so drawing
straight into the output's buffer saves that copy every frame.

## How it's wired

- `src/output.rs`'s frame handler calls `render::render_output`. That draws
  the frame with our renderer, or hands it to wlroots (`oxide_scene_output_render`)
  when the renderer isn't GLES2, a fullscreen window fills the output,
  `OXIN_RENDERER=wlroots` is set, or our shaders failed to compile.
- `render/frame.rs` runs one frame inside a wlroots render pass, so its
  swapchain, buffer-age damage (`wlr_damage_ring_rotate_buffer`), software
  cursors and output commit are reused. The scene is walked into a list of
  rects and textures in buffer pixels, culled top-down by opaque regions,
  then drawn bottom-up, each clipped to its own damage.
- `render/gl.rs` holds wlroots' own shaders (so frames match), plus the
  rounding: the texture vertex shader passes each pixel's position relative
  to the window's centre in a varying — never `gl_FragCoord`, which GLES2
  makes mediump — and the fragment shader cuts the box: straight edges stay
  pixel-sharp, only the arcs are antialiased, anything outside the box (a
  client-drawn shadow) goes. Only a window's own surfaces are cut; popups,
  bars and borders never are.
- `render/geom.rs` ports wlroots' transforms, matrices and box scaling, so
  boxes land exactly where wlroots puts them. It is unit-tested.
- 0xin's own buffers (wallpaper, border corners) get a texture cache, freed
  when the buffer goes. Once wlroots has drawn such a buffer it keeps only its
  own texture and lets the buffer go; the renderer then uses that texture,
  which means reading two private `wlr_scene_buffer` fields.

## Tradeoffs

- **GLES2 only.** On a pixman or Vulkan renderer wlroots draws, and corners
  stay square (the log says who draws).
- **A dependency on wlroots internals:** the private fields above, and the
  scene's struct layouts, read from wlroots' own headers by bindgen.
- **No measured number yet.** On the desktop RTX test GPU the compositor's
  CPU time is the same either way (the old mask's cost is GPU work and
  stalls, which CPU time doesn't show). The gain is meant for the phone's
  much weaker GPU, which Stage 26 named as where the mask's cost would show;
  it has not been measured there yet.
