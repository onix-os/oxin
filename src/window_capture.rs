//! Sharing a single window (Discord's "share a window", OBS's window
//! source, `grim -T`): standard protocols wlroots implements, which the
//! wlroots portal speaks. ext-foreign-toplevel-list lists the windows, with
//! their titles and app ids; ext-image-copy-capture captures one, through a
//! source made for it on request.
//!
//! wlroots captures a scene node by drawing the scene it belongs to wherever
//! that node is, so a window's node in the scene on screen would bring along
//! whatever overlaps it: other windows, bars, the wallpaper. So each window
//! has a scene of its own (`Capture::scene`) with nothing in it but a second
//! tree of its surfaces, as sway does. That one is always drawn, wherever the
//! window is or isn't: a window on a workspace out of sight goes on being
//! shared, its frames kept coming by the capture. Its menus are not in it.

use crate::state::{Server, Shell, Toplevel};
use crate::{wl, wlr};
use std::os::raw::c_void;
use std::ptr;

/// A window's side of it. Null where there's none.
pub(crate) struct Capture {
    /// The scene holding the window alone, for as long as the window exists.
    scene: *mut wlr::wlr_scene,
    /// An X11 window's surfaces in `scene`, while it is mapped (its
    /// surface only exists then). An xdg window's tree is wlroots' own,
    /// gone with the window.
    x11_tree: *mut wlr::wlr_scene_tree,
    /// What captures `scene`, made for the first client that asks; wlroots
    /// destroys it with `scene`.
    source: *mut wlr::wlr_ext_image_capture_source_v1,
    /// The window in the list, while it is mapped.
    handle: *mut wlr::wlr_ext_foreign_toplevel_handle_v1,
    /// Title and app id changes, for the list.
    listeners: Vec<*mut wl::Listener>,
}

impl Default for Capture {
    fn default() -> Self {
        Capture {
            scene: ptr::null_mut(),
            x11_tree: ptr::null_mut(),
            source: ptr::null_mut(),
            handle: ptr::null_mut(),
            listeners: Vec::new(),
        }
    }
}

/// What a capture source is drawn with.
struct Drawing {
    event_loop: *mut wlr::wl_event_loop,
    allocator: *mut wlr::wlr_allocator,
    renderer: *mut wlr::wlr_renderer,
}

/// The two globals. Returns the window list, for `Server::window_list`.
pub(crate) unsafe fn setup(server: &Server) -> *mut wlr::wlr_ext_foreign_toplevel_list_v1 {
    let list = wlr::wlr_ext_foreign_toplevel_list_v1_create(server.display, 1);
    let manager =
        wlr::wlr_ext_foreign_toplevel_image_capture_source_manager_v1_create(server.display, 1);
    if list.is_null() || manager.is_null() {
        eprintln!("0xin: window sharing disabled: wlroots couldn't make its globals");
        return ptr::null_mut();
    }
    // For as long as the compositor runs.
    let drawing = Box::into_raw(Box::new(Drawing {
        event_loop: server.event_loop,
        allocator: server.allocator,
        renderer: server.renderer,
    }));
    wl::listen(
        &mut (*manager).events.new_request,
        handle_new_request,
        drawing as *mut c_void,
    );
    list
}

/// A window was made: its scene, and an xdg window's surfaces in it, and
/// listening for its title and app id.
pub(crate) unsafe fn created(tl: *mut Toplevel) {
    let scene = wlr::wlr_scene_create();
    if scene.is_null() {
        return;
    }
    // Restacking is the main scene's business; this one has one window.
    (*scene).restack_xwayland_surfaces = false;
    let c = &mut (*tl).capture;
    c.scene = scene;
    let ud = tl as *mut c_void;
    match (*tl).shell {
        Shell::Xdg(t) => {
            wlr::wlr_scene_xdg_surface_create(&mut (*scene).tree, (*t).base);
            c.listeners = vec![
                wl::listen(&mut (*t).events.set_title, handle_renamed, ud),
                wl::listen(&mut (*t).events.set_app_id, handle_renamed, ud),
            ];
        }
        Shell::X11(x) => {
            c.listeners = vec![
                wl::listen(&mut (*x).events.set_title, handle_renamed, ud),
                wl::listen(&mut (*x).events.set_class, handle_renamed, ud),
            ];
        }
    }
}

/// The window is shown: into the list, and an X11 window's surfaces into
/// its scene.
pub(crate) unsafe fn mapped(server: &Server, tl: *mut Toplevel) {
    let c = &mut (*tl).capture;
    if c.scene.is_null() {
        return;
    }
    if let Shell::X11(_) = (*tl).shell {
        if c.x11_tree.is_null() {
            let surface = crate::window::surface(tl);
            c.x11_tree = wlr::wlr_scene_subsurface_tree_create(&mut (*c.scene).tree, surface);
        }
    }
    if c.handle.is_null() && !server.window_list.is_null() {
        let state = state_of(tl);
        c.handle = wlr::wlr_ext_foreign_toplevel_handle_v1_create(server.window_list, &state);
        if !c.handle.is_null() {
            (*c.handle).data = tl as *mut c_void;
        }
    }
}

/// The window is hidden or closed: out of the list (a client sharing it
/// sees it go), and an X11 window's surfaces out of its scene, as its
/// surface may go next.
pub(crate) unsafe fn unmapped(tl: *mut Toplevel) {
    let c = &mut (*tl).capture;
    if !c.handle.is_null() {
        wlr::wlr_ext_foreign_toplevel_handle_v1_destroy(c.handle);
        c.handle = ptr::null_mut();
    }
    if !c.x11_tree.is_null() {
        wlr::wlr_scene_node_destroy(&mut (*c.x11_tree).node);
        c.x11_tree = ptr::null_mut();
    }
}

/// The window is gone: its scene, and with it its capture source (a client
/// capturing it is told it stopped).
pub(crate) unsafe fn destroyed(tl: *mut Toplevel) {
    unmapped(tl);
    let c = &mut (*tl).capture;
    for listener in c.listeners.drain(..) {
        wl::remove(listener);
    }
    if !c.scene.is_null() {
        wlr::wlr_scene_node_destroy(&mut (*c.scene).tree.node);
        c.scene = ptr::null_mut();
        c.source = ptr::null_mut();
    }
}

/// The window's title and app id, as the list has them.
unsafe fn state_of(tl: *mut Toplevel) -> wlr::wlr_ext_foreign_toplevel_handle_v1_state {
    wlr::wlr_ext_foreign_toplevel_handle_v1_state {
        title: crate::window::title(tl),
        app_id: crate::window::app_id(tl),
    }
}

/// The window's title or app id (an X11 window's class) changed.
unsafe extern "C" fn handle_renamed(userdata: *mut c_void, _data: *mut c_void) {
    let tl = userdata as *mut Toplevel;
    let handle = (*tl).capture.handle;
    if !handle.is_null() {
        let state = state_of(tl);
        wlr::wlr_ext_foreign_toplevel_handle_v1_update_state(handle, &state);
    }
}

/// A client asks to capture a window from the list: the window's source,
/// made now if this is the first to ask. Without one (wlroots couldn't make
/// it) the client gets a source that captures nothing; wlroots itself
/// answers a request for a window that has left the list.
unsafe extern "C" fn handle_new_request(userdata: *mut c_void, data: *mut c_void) {
    let drawing = &*(userdata as *const Drawing);
    let request =
        data as *mut wlr::wlr_ext_foreign_toplevel_image_capture_source_manager_v1_request;
    let tl = (*(*request).toplevel_handle).data as *mut Toplevel;
    let mut source = ptr::null_mut();
    if !tl.is_null() {
        let c = &mut (*tl).capture;
        if c.source.is_null() && !c.scene.is_null() {
            c.source = wlr::wlr_ext_image_capture_source_v1_create_with_scene_node(
                &mut (*c.scene).tree.node,
                drawing.event_loop,
                drawing.allocator,
                drawing.renderer,
            );
        }
        source = c.source;
    }
    wlr::wlr_ext_foreign_toplevel_image_capture_source_manager_v1_request_accept(request, source);
}
