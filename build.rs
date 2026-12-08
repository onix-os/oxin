//! Build script: the FFI pipeline for 0xin.
//!
//! 1. Locate wlroots 0.19 + wayland-server via pkg-config (emits linker flags).
//! 2. Generate the xdg-shell protocol server header with wayland-scanner —
//!    wlroots' xdg headers #include it, and it isn't shipped as a system header.
//! 3. Compile our C shim against those headers.
//! 4. Run bindgen over wrapper.h for the functions Rust calls directly.

use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());

    // 1. Find the libraries. `.probe()` returns include paths AND prints the
    //    cargo directives that link `-lwlroots-0.19` / `-lwayland-server`.
    let wlroots = pkg_config::Config::new()
        .probe("wlroots-0.19")
        .expect("wlroots-0.19 not found via pkg-config");
    let wayland = pkg_config::Config::new()
        .probe("wayland-server")
        .expect("wayland-server not found via pkg-config");
    // Our shim calls xkbcommon directly (keymap compilation), so link it.
    let xkbcommon = pkg_config::Config::new()
        .probe("xkbcommon")
        .expect("xkbcommon not found via pkg-config");
    // Two header-only dependencies of the *compile*, asked for by name. wlroots
    // lists both under `Requires.private`, so whether their include paths reach
    // us for free depends on how the .pc chain is resolved — on Arch they do, in
    // a Nix build sandbox they don't. Naming them is cheap and works everywhere.
    //
    // - libdrm: shim/output.c includes <drm_fourcc.h> for the DRM format
    //   constants on the buffer it hands wlroots.
    // - pixman: wlroots' own public headers (wlr/types/wlr_output.h and the
    //   render headers) include <pixman.h>, so anything including them needs it.
    let libdrm = pkg_config::Config::new()
        .probe("libdrm")
        .expect("libdrm not found via pkg-config");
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

    // And ext-image-copy-capture-v1, from wayland-protocols' staging set:
    // wlroots' wlr_ext_image_copy_capture_v1.h #includes its generated
    // header too. Only the shim sees it (shim/remote_access.c), not bindgen.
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

    // Include dirs shared by the shim build (cc) and bindgen (clang): the
    // library headers plus OUT_DIR for our generated protocol header.
    let mut include_paths: Vec<PathBuf> = wlroots
        .include_paths
        .iter()
        .chain(wayland.include_paths.iter())
        .chain(xkbcommon.include_paths.iter())
        .chain(libdrm.include_paths.iter())
        .chain(pixman.include_paths.iter())
        .chain(glesv2.include_paths.iter())
        .chain(egl.include_paths.iter())
        .cloned()
        .collect();
    include_paths.push(out_dir.clone());

    // 3. Compile the C shim. WLR_USE_UNSTABLE is set inside each .c file. Split
    //    by protocol (core listener glue, then one file per Wayland protocol)
    //    so no single file covers more than one concern.
    let shim_files = [
        "shim/core.c",
        "shim/output.c",
        "shim/xdg_shell.c",
        "shim/layer_shell.c",
        "shim/session_lock.c",
        "shim/output_power.c",
        "shim/decoration.c",
        "shim/keyboard_seat.c",
        "shim/pointer.c",
        "shim/pointer_gestures.c",
        "shim/touch_gestures.c",
        "shim/touch_multi.c",
        "shim/touch_events.c",
        "shim/text_input.c",
        "shim/border.c",
        "shim/config_watch.c",
        "shim/shortcuts_inhibit.c",
        "shim/remote_access.c",
    ];
    let mut shim = cc::Build::new();
    shim.files(shim_files);
    for path in &include_paths {
        shim.include(path);
    }
    shim.compile("oxide_shim");
    // `cc` emits the static shim archive here. Repeat xkbcommon after it so
    // strict `--as-needed` linkers (Alpine/musl, and NixOS' cc wrapper) see the
    // library after the shim's xkb_* references instead of discarding the
    // earlier pkg-config link flag before those references appear. Same story
    // for GLESv2, which the Rust renderer (src/render) calls directly, and for
    // pixman, whose regions it reads damage from. libdrm is deliberately
    // absent: the shim includes <drm_fourcc.h> for its format macros but calls
    // no libdrm function, so it needs the header path, not the library.
    println!("cargo:rustc-link-lib=xkbcommon");
    println!("cargo:rustc-link-lib=GLESv2");
    println!("cargo:rustc-link-lib=pixman-1");

    // 4. Generate Rust bindings for wlroots, libwayland and xkbcommon, and
    //    the few libc pieces Rust needs. The shim's own functions are
    //    declared by hand in src/ffi.rs.
    let clang_args: Vec<String> = include_paths
        .iter()
        .map(|p| format!("-I{}", p.display()))
        .collect();

    let bindings = bindgen::Builder::default()
        .header("wrapper.h")
        .clang_args(&clang_args)
        // Everything of wlroots, libwayland and xkbcommon that wrapper.h
        // pulls in, with real struct layouts: Rust calls and reads them
        // directly (the C shim this replaces is being ported file by file).
        .allowlist_function("wlr_.*|wl_.*|xkb_.*|pixman_region32_.*")
        .allowlist_type("wlr_.*|wl_.*|xkb_.*")
        .allowlist_var("WLR_.*|WL_.*|XKB_.*")
        // The libc pieces spawning needs (see keybindings::reset_child_signals),
        // from the system headers so glibc and musl each get their own layout.
        .allowlist_function("signal|sigemptyset|sigprocmask")
        .allowlist_var("SIGCHLD|SIGINT|SIGTERM|SIG_SETMASK")
        .layout_tests(false)
        .generate()
        .expect("bindgen failed to generate wlroots bindings");

    bindings
        .write_to_file(out_dir.join("wlr_bindings.rs"))
        .expect("failed to write wlr_bindings.rs");

    println!("cargo:rerun-if-changed=wrapper.h");
    for file in &shim_files {
        println!("cargo:rerun-if-changed={file}");
    }
    println!("cargo:rerun-if-changed=shim/oxide_shim.h");
    println!("cargo:rerun-if-changed=shim/oxide_shim_internal.h");
    println!("cargo:rerun-if-changed=shim/input_internal.h");
    println!("cargo:rerun-if-changed=protocols/wlr-layer-shell-unstable-v1.xml");
    println!("cargo:rerun-if-changed=protocols/wlr-output-power-management-unstable-v1.xml");
}
