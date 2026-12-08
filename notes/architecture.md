# Architecture: Rust / C-shim division of labor (as of Stage 2)

> Historical. The shim was moved to Rust in 2026-12 and is gone;
> `docs/architecture.md` has how it stands now.

0xin is Rust-first with a thin C shim (`shim/oxide_shim.c`) for the FFI that
is unsafe or awkward over bindgen. The dividing line, learned in practice:

**Rust (`src/main.rs`) owns the flow and clean pointer-passing:**
- builds display/backend/renderer/allocator/globals/socket, runs the event loop
- scene-graph *wiring* — `wlr_scene_create`, `wlr_output_layout_*`,
  `wlr_scene_output_create`, `wlr_scene_output_layout_add_output` (all plain pointers)
- holds `Server` state; passes `&mut Server` (or a wlroots pointer) to the shim as
  `userdata` for each callback

**C shim owns the intrusive / awkward bits:**
- `wl_signal`/`wl_listener` glue via one generic `signal_add` + `wl_container_of`,
  exposed to Rust as a plain `(userdata, data)` callback
- anything needing a wlroots **struct field** — Rust sees most wlroots types as
  *opaque* (bindgen emits only `_address`), e.g. `wlr_output.width/height`. Reading
  fields happens in C (`oxide_scene_add_output_background`, which sizes the bg rect).
- C-array / time params: `wlr_scene_rect_create`'s `const float[4]`, and
  `clock_gettime` + `timespec` for `wlr_scene_output_send_frame_done`
  (both inside `oxide_scene_output_render`).

**bindgen** (allowlist in `build.rs`) generates only the functions Rust calls
directly; types come along automatically and are opaque unless fully needed.

Rule of thumb: if it needs a wlroots struct's *insides*, a C array literal, or the
listener list, it goes in the shim; otherwise it stays in Rust.

## The renderer (Stage 33, 2026-12)

Frames are drawn by 0xin's own GLES2 renderer in Rust (`src/render/`), not by
`wlr_scene_output_commit`. wlroots still owns the scene graph and its damage ring;
the renderer walks the scene, culls what is hidden top-down (Hyprland's way), and
draws straight into the output's buffer inside a wlroots render pass — so wlroots'
swapchain, buffer-age damage, software cursors and output commit are reused.
Rounded corners are cut in the window's own draw (`render/gl.rs`).

This is the first place Rust reads wlroots struct *insides*: `build.rs` allowlists
the scene/output/damage types with their real layouts, so the "structs live in C"
rule above no longer holds for them. Two private `wlr_scene_buffer` fields are read
(`texture`, `buffer_width/height`, for 0xin's own buffers once wlroots has drawn and
released them) — a deliberate dependency on wlroots 0.19's layout.

wlroots draws instead (via `oxide_scene_output_render`) when the renderer isn't
GLES2, when a fullscreen window fills the output (keeps direct scanout), when
`OXIN_RENDERER=wlroots`, or if our shaders fail to compile. The policy for further
replacements: only the parts 0xin needs to do differently, not wlroots wholesale.
