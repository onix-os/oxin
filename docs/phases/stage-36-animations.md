# Stage 36 — Animations

**What it is.** Windows glide to their new place when the tiles change, fade
and grow in as they open, and fade and shrink out as they close. Workspaces
slide in and out when you switch. `oxin.animations` sets how long each one
takes, and turns them off.

**Gate:** *each animation has a headless scenario slowed to 3 seconds, with a
screenshot taken mid-way and one at the end. Each runs on wlroots' drawing
(pixman), where only the glide is drawn and everything else must be instant,
and with `GPU=1` once more on 0xin's own renderer, where every effect must
be mid-way. The rest of the suite runs with animations off, and is unchanged.*

## Settings

```lua
oxin.animations = { layout = 200, open = 150, close = 150, workspace = 250 }  -- the defaults
oxin.animations = { workspace = 0 }   -- one off; the others keep their value
oxin.animations = false               -- all off (true: the defaults again)
```

Each is in milliseconds, 0 to 5000. All of them follow the same curve, a cubic
ease-out: quick at first, settling gently.

## How it works

Everything lives in `src/anim.rs`. Layout code says where a window goes, and
`anim` decides whether it gets there at once or over time. `anim::tick` runs
before every output frame (`output::handle_frame`). It moves everything
along, and while something moves it marks every output fully damaged and asks
it for another frame.

- **Layout moves.** `refresh` calls `anim::place` with a window's new box.
  The box is stored at once in `Toplevel::x/y/w/h`, as before. That is what
  the rest of 0xin reads, so directional focus, tile drags and `0xinctl
  windows` see where a window is going. What follows the animation is the
  scene node's position, the border, and the size the window is drawn at.
  A glide that is retargeted mid-way starts from where the window is drawn
  now, so nothing jumps. A window that wasn't shown a moment ago (just
  mapped, its workspace switched to, a scratchpad) appears in place, and a
  pointer grab moves its window at once.
- **Open.** `handle_map` calls `anim::open` when the window is on screen. Its
  look goes from invisible at 90% size to as it is.
- **Close.** By the time anything is drawn, a closing window has unmapped and
  left the layout. So `handle_unmap` first copies its scene tree
  (`anim::close`): a new tree in its place, with a new scene buffer for each
  of the window's buffers, plus its border edges. The copies keep the
  client's last buffers, and their textures, alive until the copy is
  destroyed at the end of the fade. The pointer goes through the copied
  surfaces to what is below. A VT switch, which rebuilds every window's
  tree, drops the copies.
- **Workspace switch.** `workspaces::focus` records a `Slide` for the output
  (`anim::slide`). The new workspace comes in from the right when its number
  is higher, from the left when lower. While it slides, `refresh` keeps the
  old workspace shown. Every window of both is shifted sideways on top of
  where it is drawn, and our renderer cuts them to the output's box. A
  switch made while one is still sliding goes on from where things are. An
  output going away, or a workspace moving to another output, ends the
  slides at once.
- **Workspace swipe.** A sideways three-finger touchpad swipe bound to
  switching workspaces on the same monitor (`workspace_next`,
  `workspace_prev`, a number) holds a slide part-way instead
  (`workspaces::swipe_start`). As soon as the swipe is clearly sideways (20
  units of travel), the workspace it leads to is shown and laid out, and
  both follow the fingers: 300 units drag it all the way in. Letting go
  past half-way switches through `workspaces::focus`, whose slide goes on
  from where the fingers left it. Short of half-way, or when libinput
  cancels the swipe, it slides back out. Either way, the time left is
  scaled to the distance left. When wlroots draws, nothing is held, and the
  swipe runs its binding when it ends, as before.

### What the renderer does

Our renderer (`render::frame`) already drew some windows differently from how
the scene has them: rounded ones. That per-window pass (`WindowDraw`) now
also carries:

- the size the window is drawn at, to stretch its own surfaces;
- an alpha and a zoom about its centre, applied to everything in its tree:
  surfaces, border, menus;
- a box to cut it to.

A closing window's copy goes through the same pass. Anything stretched,
scaled or see-through claims to hide nothing below it while it animates, so
what is below still gets drawn.

When wlroots draws (pixman, Vulkan, `OXIN_RENDERER=wlroots`), only the scene
node's position animates: windows glide at their own size, and the rest is
instant. Without a cut, a sliding workspace would show on the monitor next to
it.

## Tradeoffs

- **Stretched content.** A window gliding to a new size shows its old
  buffer stretched to the box on the way, until the app has redrawn at the
  new size. That is the usual way. The alternative, waiting for the app,
  makes slow apps hold up the layout.
- **Full redraws while something moves.** Every output redraws all of
  itself each frame something moves, rather than working out what a
  stretched, scaled or cut window covers. Animations are short, and nothing
  is redrawn when nothing moves. Direct scanout of a fullscreen window is
  off while something moves.
- **The phone has them off.** The FP5 profile sets `oxin.animations =
  false` until they have been measured there, because of the full redraws.
- **No headless check for the swipe.** The headless backend has no
  touchpad, and no protocol can fake one. The swipe was checked through a
  throwaway control hook calling the same `swipe_*` functions, with
  screenshots held at 30% and 70%, then released. The decision and distance
  maths are unit-tested. Only a real touchpad checks the feel, and the
  300-unit full distance is a guess until then.
- **The tests have them off.** `tests/headless/base.lua` turns them off, so
  every other scenario sees the layout land at once. The `anim-*` scenarios
  turn on the one they test. The new `# gpu: also` header runs a scenario
  once more on our renderer under `GPU=1`.
