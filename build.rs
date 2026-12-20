//! Build script: the FFI pipeline for 0xin.
//!
//! 1. Locate wlroots 0.20 + wayland-server via pkg-config (emits linker flags).
//! 2. Generate the protocol server headers wlroots' own headers #include
//!    (xdg-shell and others) with wayland-scanner: they aren't system headers.
//! 3. Run bindgen over wrapper.h: everything of wlroots, libwayland and
//!    xkbcommon Rust uses, with real struct layouts. There is no C of 0xin's
//!    own to compile.

use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());

    // 1. Find the libraries. `.probe()` returns include paths AND prints the
    //    cargo directives that link `-lwlroots-0.20` / `-lwayland-server`.
    let wlroots = pkg_config::Config::new()
        .probe("wlroots-0.20")
        .expect("wlroots-0.20 not found via pkg-config");
    let wayland = pkg_config::Config::new()
        .probe("wayland-server")
        .expect("wayland-server not found via pkg-config");
    // xkbcommon: keymaps for keyboards, and key names in the config.
    let xkbcommon = pkg_config::Config::new()
        .probe("xkbcommon")
        .expect("xkbcommon not found via pkg-config");
    // A header-only dependency of the *compile*, asked for by name: wlroots'
    // own public headers (wlr/types/wlr_output.h and the render headers)
    // include <pixman.h>, and wlroots lists pixman under `Requires.private`,
    // so whether its include path reaches us for free depends on how the .pc
    // chain is resolved — on Arch it does, in a Nix build sandbox it doesn't.
    let pixman = pkg_config::Config::new()
        .probe("pixman-1")
        .expect("pixman-1 not found via pkg-config");
    // 0xin's own renderer (src/render) draws with GLES2 directly; wlroots'
    // GLES2 headers, which bindgen reads for it, include EGL's.
    let glesv2 = pkg_config::Config::new()
        .probe("glesv2")
        .expect("glesv2 not found via pkg-config");
    let egl = pkg_config::Config::new()
        .probe("egl")
        .expect("egl not found via pkg-config");
    // Touchpad settings (src/libinput.rs): libinput's own config calls.
    let libinput = pkg_config::Config::new()
        .probe("libinput")
        .expect("libinput not found via pkg-config");
    // X11 apps (src/xwayland.rs): wlroots' <wlr/xwayland.h> includes xcb's
    // headers, for types in its structs. Headers only, for the same
    // `Requires.private` reason as pixman: 0xin calls no xcb function, so
    // nothing extra is linked.
    let xcb: Vec<pkg_config::Library> = ["xcb", "xcb-icccm", "xcb-ewmh"]
        .iter()
        .map(|name| {
            pkg_config::Config::new()
                .cargo_metadata(false)
                .probe(name)
                .unwrap_or_else(|e| panic!("{name} not found via pkg-config: {e}"))
        })
        .collect();

    // 2. Generate xdg-shell-protocol.h into OUT_DIR. wlroots' xdg-shell header
    //    #includes it; wayland-scanner produces it from the protocol XML.
    let protocols_dir = pkg_config::get_variable("wayland-protocols", "pkgdatadir")
        .expect("wayland-protocols pkgdatadir not found");
    let xdg_xml = format!("{protocols_dir}/stable/xdg-shell/xdg-shell.xml");
    let xdg_header = out_dir.join("xdg-shell-protocol.h");
    let status = Command::new("wayland-scanner")
        .arg("server-header")
        .arg(&xdg_xml)
        .arg(&xdg_header)
        .status()
        .expect("failed to run wayland-scanner");
    assert!(status.success(), "wayland-scanner failed on {xdg_xml}");

    // Same idea for wlr-layer-shell-unstable-v1: wlroots' wlr_layer_shell_v1.h
    // #includes the generated protocol header, but the protocol isn't shipped
    // as a system header. We vendor its XML in-repo (protocols/) instead of
    // depending on the wlr-protocols package, so the build stays self-contained.
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let layer_shell_xml = manifest_dir.join("protocols/wlr-layer-shell-unstable-v1.xml");
    let layer_shell_header = out_dir.join("wlr-layer-shell-unstable-v1-protocol.h");
    let status = Command::new("wayland-scanner")
        .arg("server-header")
        .arg(&layer_shell_xml)
        .arg(&layer_shell_header)
        .status()
        .expect("failed to run wayland-scanner");
    assert!(
        status.success(),
        "wayland-scanner failed on {}",
        layer_shell_xml.display()
    );

    // Same again for wlr-output-power-management-unstable-v1: wlroots' own
    // wlr_output_power_management_v1.h #includes the generated protocol
    // header. wlroots implements the whole wire protocol for us — we only
    // react to its `set_mode` signal (see src/output_power.rs).
    let output_power_xml =
        manifest_dir.join("protocols/wlr-output-power-management-unstable-v1.xml");
    let output_power_header = out_dir.join("wlr-output-power-management-unstable-v1-protocol.h");
    let status = Command::new("wayland-scanner")
        .arg("server-header")
        .arg(&output_power_xml)
        .arg(&output_power_header)
        .status()
        .expect("failed to run wayland-scanner");
    assert!(
        status.success(),
        "wayland-scanner failed on {}",
        output_power_xml.display()
    );

    // cursor-shape-v1, from wayland-protocols' staging set: wlroots'
    // wlr_cursor_shape_v1.h #includes its generated header (src/cursor.rs).
    let cursor_shape_xml = format!("{protocols_dir}/staging/cursor-shape/cursor-shape-v1.xml");
    let cursor_shape_header = out_dir.join("cursor-shape-v1-protocol.h");
    let status = Command::new("wayland-scanner")
        .arg("server-header")
        .arg(&cursor_shape_xml)
        .arg(&cursor_shape_header)
        .status()
        .expect("failed to run wayland-scanner");
    assert!(
        status.success(),
        "wayland-scanner failed on {cursor_shape_xml}"
    );

    // And ext-image-copy-capture-v1, from wayland-protocols' staging set:
    // wlroots' wlr_ext_image_copy_capture_v1.h #includes its generated
    // header too (src/remote_access.rs).
    let image_copy_xml =
        format!("{protocols_dir}/staging/ext-image-copy-capture/ext-image-copy-capture-v1.xml");
    let image_copy_header = out_dir.join("ext-image-copy-capture-v1-protocol.h");
    let status = Command::new("wayland-scanner")
        .arg("server-header")
        .arg(&image_copy_xml)
        .arg(&image_copy_header)
        .status()
        .expect("failed to run wayland-scanner");
    assert!(
        status.success(),
        "wayland-scanner failed on {image_copy_xml}"
    );

    // Include dirs for bindgen (clang): the library headers plus OUT_DIR for
    // the generated protocol headers.
    let mut include_paths: Vec<PathBuf> = wlroots
        .include_paths
        .iter()
        .chain(wayland.include_paths.iter())
        .chain(xkbcommon.include_paths.iter())
        .chain(pixman.include_paths.iter())
        .chain(glesv2.include_paths.iter())
        .chain(egl.include_paths.iter())
        .chain(libinput.include_paths.iter())
        .chain(xcb.iter().flat_map(|l| l.include_paths.iter()))
        .cloned()
        .collect();
    include_paths.push(out_dir.clone());

    // Named again, after everything else: strict `--as-needed` linkers
    // (Alpine/musl, NixOS' cc wrapper) have dropped pkg-config's earlier
    // flags for libraries 0xin calls directly: xkbcommon (keymaps), GLESv2
    // (the renderer, src/render), pixman (damage regions) and libinput
    // (touchpad settings).
    println!("cargo:rustc-link-lib=xkbcommon");
    println!("cargo:rustc-link-lib=GLESv2");
    println!("cargo:rustc-link-lib=pixman-1");
    println!("cargo:rustc-link-lib=input");

    // 3. Generate Rust bindings for wlroots, libwayland and xkbcommon, and
    //    the few libc pieces Rust needs.
    let clang_args: Vec<String> = include_paths
        .iter()
        .map(|p| format!("-I{}", p.display()))
        .collect();

    let bindings = bindgen::Builder::default()
        .header("wrapper.h")
        .clang_args(&clang_args)
        // Everything of wlroots, libwayland and xkbcommon that wrapper.h
        // pulls in, with real struct layouts: Rust calls and reads them
        // directly.
        .allowlist_function("wlr_.*|wl_.*|xkb_.*|pixman_region32_.*")
        .allowlist_type("wlr_.*|wl_.*|xkb_.*")
        .allowlist_var("WLR_.*|WL_.*|XKB_.*")
        // libinput's device settings (src/libinput.rs).
        .allowlist_function("libinput_device_config_.*")
        // The libc pieces 0xin needs, from the system headers so glibc and
        // musl each get their own layout: signals for spawning (see
        // keybindings::reset_child_signals), inotify for config reload, the
        // clock frame callbacks are stamped with.
        .allowlist_function("signal|sigaction|sigemptyset|sigprocmask|clock_gettime")
        .allowlist_var("SIGCHLD|SIGINT|SIGTERM|SIG_SETMASK|SA_NOCLDWAIT|CLOCK_MONOTONIC")
        .allowlist_function("inotify_init1|inotify_add_watch|read")
        .allowlist_var("IN_.*")
        .layout_tests(false)
        .generate()
        .expect("bindgen failed to generate wlroots bindings");

    bindings
        .write_to_file(out_dir.join("wlr_bindings.rs"))
        .expect("failed to write wlr_bindings.rs");

    println!("cargo:rerun-if-changed=wrapper.h");
    println!("cargo:rerun-if-changed=protocols/wlr-layer-shell-unstable-v1.xml");
    println!("cargo:rerun-if-changed=protocols/wlr-output-power-management-unstable-v1.xml");
}
