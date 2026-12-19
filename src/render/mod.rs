//! 0xin's own renderer: draws each output frame with our own GLES2 shaders
//! instead of wlroots' scene renderer, which has no place to hook a shader
//! in. wlroots still keeps the scene graph and its damage; see `frame`.
//!
//! wlroots draws instead when the renderer is not GLES2 (pixman, Vulkan),
//! when a fullscreen window fills the output (so it can be scanned out
//! directly), when `OXIN_RENDERER=wlroots` asks for it, and if our shaders
//! ever fail to compile.

mod frame;
mod geom;
mod gl;

use std::collections::HashMap;
use std::os::raw::c_void;
use std::ptr;

use crate::state::Server;
use crate::wlr;

/// The renderer's state: whether it is in use, its compiled programs, and
/// textures for 0xin's own buffers (clients' come with their buffers).
pub(crate) struct OwnRenderer {
    enabled: bool,
    failed: bool,
    programs: Option<gl::Programs>,
    /// Textures windows are drawn into before an effect draws them.
    captures: gl::Captures,
    /// In an allocation of its own: a buffer's destroy, which drops its
    /// texture, comes from inside whatever code let go of the buffer, and
    /// that code holds the `Server` this renderer is part of.
    textures: *mut Textures,
}

/// Each of 0xin's own buffers' texture and the listener for its destroy,
/// by buffer address.
type Textures = HashMap<usize, (*mut wlr::wlr_texture, *mut crate::wl::Listener)>;

impl OwnRenderer {
    /// In use on a GLES2 renderer, unless `OXIN_RENDERER=wlroots`.
    pub(crate) unsafe fn new(renderer: *mut wlr::wlr_renderer) -> Self {
        let forced_off = std::env::var("OXIN_RENDERER").is_ok_and(|v| v == "wlroots");
        let gles2 = wlr::wlr_renderer_is_gles2(renderer);
        let enabled = gles2 && !forced_off;
        eprintln!(
            "0xin: frames drawn by {}",
            if enabled {
                "0xin's own renderer"
            } else if forced_off {
                "wlroots (OXIN_RENDERER=wlroots)"
            } else {
                "wlroots (the renderer is not GLES2)"
            }
        );
        let mut r = Self::off();
        r.enabled = enabled;
        r
    }

    /// Not in use (tests, which have no renderer).
    pub(crate) fn off() -> Self {
        OwnRenderer {
            enabled: false,
            failed: false,
            programs: None,
            captures: gl::Captures::default(),
            textures: Box::into_raw(Box::default()),
        }
    }

    /// Whether frames are ours: what features drawn in our shaders
    /// (rounded corners) depend on.
    pub(crate) fn active(&self) -> bool {
        self.enabled && !self.failed
    }

    /// The programs, compiled on first use (inside a render pass, where the
    /// renderer's GL context is current). A failure is final: wlroots draws
    /// from then on.
    fn programs(&mut self) -> Option<&gl::Programs> {
        if self.programs.is_none() && !self.failed {
            match unsafe { gl::Programs::new() } {
                Ok(p) => self.programs = Some(p),
                Err(e) => {
                    eprintln!("0xin: own renderer off, wlroots draws instead: {e}");
                    self.failed = true;
                }
            }
        }
        self.programs.as_ref()
    }

    /// Whether windows can burn (`gl::Programs::ember`): the programs
    /// compiled, on a GPU with highp floats.
    fn burns(&mut self) -> bool {
        self.programs().is_some_and(|p| p.ember.is_some())
    }

    /// The programs, as `programs` has them, and the textures windows are
    /// drawn into.
    fn gl(&mut self) -> Option<(&gl::Programs, &mut gl::Captures)> {
        self.programs()?;
        Some((self.programs.as_ref()?, &mut self.captures))
    }

    /// The texture for one of 0xin's own buffers, uploaded the first time
    /// and dropped when the buffer is destroyed.
    unsafe fn texture_for(
        &mut self,
        renderer: *mut wlr::wlr_renderer,
        buffer: *mut wlr::wlr_buffer,
    ) -> *mut wlr::wlr_texture {
        if let Some((texture, _)) = (*self.textures).get(&(buffer as usize)) {
            return *texture;
        }
        let texture = wlr::wlr_texture_from_buffer(renderer, buffer);
        if texture.is_null() {
            return texture;
        }
        // wlroots emits a buffer's destroy with no data, so the listener
        // carries which buffer (and whose cache) it is about.
        let token = Box::into_raw(Box::new(DestroyToken {
            textures: self.textures,
            buffer: buffer as usize,
        }));
        let listener = crate::wl::listen(
            &mut (*buffer).events.destroy,
            handle_buffer_destroy,
            token as *mut c_void,
        );
        (*self.textures).insert(buffer as usize, (texture, listener));
        texture
    }
}

impl Drop for OwnRenderer {
    fn drop(&mut self) {
        // SAFETY: made in `off` and freed only here. Its buffers' destroy
        // listeners point into it, but a renderer goes away only with the
        // `Server`, after the event loop has stopped.
        drop(unsafe { Box::from_raw(self.textures) });
    }
}

/// What a buffer-destroy listener needs to drop that buffer's texture.
struct DestroyToken {
    textures: *mut Textures,
    buffer: usize,
}

unsafe extern "C" fn handle_buffer_destroy(userdata: *mut c_void, _data: *mut c_void) {
    let token = Box::from_raw(userdata as *mut DestroyToken);
    if let Some((texture, listener)) = (*token.textures).remove(&token.buffer) {
        wlr::wlr_texture_destroy(texture);
        // wlroots requires the destroy listeners gone before it frees the
        // buffer; removing ourselves while the signal runs is allowed.
        crate::wl::remove(listener);
    }
}

/// Whether a fullscreen window fills the output `scene_output` shows: then
/// wlroots draws it, so the window's buffer can go to the screen directly.
unsafe fn shows_fullscreen(server: &Server, scene_output: *mut wlr::wlr_scene_output) -> bool {
    // A window gliding into or out of fullscreen is drawn by us, stretched.
    if server.locked || crate::anim::running(server) {
        return false;
    }
    let output = (*scene_output).output;
    let Some(out) = server.outputs.iter().position(|o| o.wlr_output == output) else {
        return false;
    };
    // What is on top: an open special workspace, over a dimmed output.
    server.workspaces[crate::workspaces::shown_on(server, out)]
        .windows
        .iter()
        .any(|&tl| (*tl).fullscreen)
}

/// Draw and present one frame on `scene_output`, then tell its clients.
pub(crate) unsafe fn render_output(server: &mut Server, scene_output: *mut wlr::wlr_scene_output) {
    if !server.own_render.active() || shows_fullscreen(server, scene_output) {
        wlroots_render(scene_output);
        return;
    }
    if wlr::wlr_scene_output_needs_frame(scene_output) && !frame::draw(server, scene_output) {
        // Let wlroots have a go at this frame.
        wlroots_render(scene_output);
        return;
    }
    frame_done(scene_output);
}

/// Let wlroots draw and present the frame (damage-tracked), then tell the
/// clients.
unsafe fn wlroots_render(scene_output: *mut wlr::wlr_scene_output) {
    wlr::wlr_scene_output_commit(scene_output, ptr::null());
    frame_done(scene_output);
}

/// Tell the clients on `scene_output` their frame was shown, so they can
/// draw the next.
unsafe fn frame_done(scene_output: *mut wlr::wlr_scene_output) {
    let mut now = std::mem::MaybeUninit::<wlr::timespec>::zeroed();
    wlr::clock_gettime(wlr::CLOCK_MONOTONIC as _, now.as_mut_ptr());
    wlr::wlr_scene_output_send_frame_done(scene_output, now.as_mut_ptr());
}
