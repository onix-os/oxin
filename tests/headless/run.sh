#!/usr/bin/env bash
# Headless scenario tests for 0xin:   tests/headless/run.sh [scenario ...]
#
# Each scenario is a script in scenarios/ that 0xin starts as its first
# client. It drives 0xin with injected keys and pointer (wtype, wlrctl,
# tools/vptr), takes screenshots (grim) and records PASS/FAIL lines; a crash
# of 0xin is a FAIL too. With no names, every scenario runs. Results and
# screenshots land in target/headless/<scenario>/.
#
# Headers a scenario can carry:
#   # outputs: N       headless outputs, placed left to right (default 1)
#   # variants: a b    run once per variant, with scenarios/<name>.<variant>.lua
#   # gpu: ab          needs the GPU: runs with OXIN_RENDERER=wlroots and with
#                      0xin's own renderer, then compares every screenshot
#   # gpu: also        runs as usual, and with GPU=1 once more on 0xin's own
#                      renderer, as <name>.own (the script sees
#                      OXIN_RENDERER=own), for what only it draws
#
# GPU scenarios run only with GPU=1, on this machine's NVIDIA driver (the
# recipe is in notes/running-and-verifying.md); without it they're skipped.
# OXIN_BIN=<path> tests another build of 0xin instead of building this tree
# (e.g. the last commit's, to compare).
set -u

here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../.." && pwd)
if [ -z "${IN_NIX_SHELL:-}" ]; then
    exec nix develop "$repo" -c "$0" "$@"
fi
out_root=$repo/target/headless
mkdir -p "$out_root/bin"

bin=${OXIN_BIN:-$repo/target/debug/0xin}
if [ -z "${OXIN_BIN:-}" ]; then
    echo "building 0xin…"
    (cd "$repo" && cargo build --quiet 2>&1 | grep -E "^error" -A5) && exit 1
fi

# Clients and tools from nixpkgs (none of them need to be installed).
for pkg in foot grim wlrctl wtype swaybg swaylock gtk3.dev wlopm wl-clipboard slurp lswt wayland-utils; do
    path=$(nix build --no-link --print-out-paths "nixpkgs#$pkg" 2>/dev/null | tail -1)
    [ -n "$path" ] || { echo "cannot get nixpkgs#$pkg" >&2; exit 1; }
    PATH="$path/bin:$PATH"
done
PATH="$repo/target/debug:$PATH"
export PATH
# gtk-layer-shell's demo (a layer surface with a menu bar) is in its devdoc
# output, not on PATH.
layer_demo=$(nix build --no-link --print-out-paths nixpkgs#gtk-layer-shell.devdoc | tail -1)/bin/gtk-layer-demo
# The same cursors everywhere, whatever this machine has installed or its
# session sets: Adwaita (0xin's default) from nixpkgs, for 0xin and the apps.
cursors=$(nix build --no-link --print-out-paths nixpkgs#adwaita-icon-theme | tail -1)/share/icons

# Test clients from tools/, built when their source changes: vptr (a virtual
# pointer that can hold a button), grabkeys (a window that asks for every
# key), locker (a lock screen that can lose a surface), sandbox (runs a
# program as a sandboxed app), dnd (a window to drag from and drop on) and,
# below, x11win. Each Wayland one is NAME.c plus the client code of the
# protocols it speaks, given as "header-name:protocol.xml".
build_tool() {
    local name=$1 bin=$out_root/bin/$1 gen=$out_root/$1-gen
    shift
    [ -x "$bin" ] && [ ! "$repo/tools/$name.c" -nt "$bin" ] && return 0
    mkdir -p "$gen"
    local sources=() spec
    for spec in "$@"; do
        wayland-scanner client-header "${spec#*:}" "$gen/${spec%%:*}.h" || return 1
        wayland-scanner private-code "${spec#*:}" "$gen/${spec%%:*}.c" || return 1
        sources+=("$gen/${spec%%:*}.c")
    done
    cc -I"$gen" -o "$bin" "$repo/tools/$name.c" "${sources[@]}" \
        $(pkg-config --cflags --libs wayland-client)
}
wlr_proto=$(nix build --no-link --print-out-paths nixpkgs#wlr-protocols | tail -1)/share/wlr-protocols
wl_proto=$(pkg-config --variable=pkgdatadir wayland-protocols)
build_tool vptr "vp:$wlr_proto/unstable/wlr-virtual-pointer-unstable-v1.xml" || exit 1
build_tool grabkeys "xdg-shell:$wl_proto/stable/xdg-shell/xdg-shell.xml" \
    "inhibit:$wl_proto/unstable/keyboard-shortcuts-inhibit/keyboard-shortcuts-inhibit-unstable-v1.xml" \
    || exit 1
build_tool locker "lock:$wl_proto/staging/ext-session-lock/ext-session-lock-v1.xml" || exit 1
build_tool sandbox "context:$wl_proto/staging/security-context/security-context-v1.xml" || exit 1
build_tool dnd "xdg-shell:$wl_proto/stable/xdg-shell/xdg-shell.xml" || exit 1
# x11win (an X11 window, through 0xin's Xwayland) speaks plain xcb.
x11win=$out_root/bin/x11win
if [ ! -x "$x11win" ] || [ "$repo/tools/x11win.c" -nt "$x11win" ]; then
    cc -o "$x11win" "$repo/tools/x11win.c" $(pkg-config --cflags --libs xcb) || exit 1
fi
vptr=$out_root/bin/vptr

# The GPU: point 0xin (only) at the host's NVIDIA EGL/GBM libraries, which
# nixpkgs' Mesa can't drive.
gpu_env=()
if [ "${GPU:-0}" = 1 ]; then
    nv=$out_root/nv
    mkdir -p "$nv/lib" "$nv/gbm"
    for f in /usr/lib/x86_64-linux-gnu/libEGL_nvidia* \
        /usr/lib/x86_64-linux-gnu/libnvidia-{eglcore,glsi,allocator,gpucomp,egl-gbm,glvkspirv,tls}*; do
        [ -e "$f" ] && ln -sf "$f" "$nv/lib/"
    done
    ln -sf /usr/lib/x86_64-linux-gnu/libnvidia-allocator.so.1 "$nv/gbm/nvidia-drm_gbm.so"
    printf '{"file_format_version":"1.0.0","ICD":{"library_path":"%s/lib/libEGL_nvidia.so.0"}}\n' \
        "$nv" > "$nv/vendor.json"
    gpu_env=(__EGL_VENDOR_LIBRARY_FILENAMES="$nv/vendor.json"
        GBM_BACKENDS_PATH="$nv/gbm" LD_LIBRARY_PATH="$nv/lib")
fi

header() { sed -n "s/^# $2: *//p" "$1" | head -1; }

# One run of a scenario into directory $1.
run_one() {
    local dir=$1 script=$2 outputs=$3 variant=$4 renderer=$5
    rm -rf -- "${dir:?}"
    mkdir -p "$dir"
    local name
    name=$(basename "$script" .sh)
    cat "$here/base.lua" > "$dir/init.lua"
    for extra in "$here/scenarios/$name.lua" "$here/scenarios/$name.$variant.lua"; do
        [ -f "$extra" ] && cat "$extra" >> "$dir/init.lua"
    done
    local backend_renderer=pixman
    [ -n "$renderer" ] && backend_renderer=gles2
    env "${gpu_env[@]}" WAYLAND_DISPLAY= WLR_BACKENDS=headless \
        WLR_HEADLESS_OUTPUTS="$outputs" WLR_RENDERER="$backend_renderer" \
        OXIN_RENDERER="$renderer" OXIN_CONFIG="$dir/init.lua" \
        XCURSOR_PATH="$cursors" XCURSOR_THEME= XCURSOR_SIZE= \
        OUT="$dir" TESTS="$here" VPTR="$vptr" GRABKEYS="$out_root/bin/grabkeys" \
        SANDBOX="$out_root/bin/sandbox" LOCKER="$out_root/bin/locker" DND="$out_root/bin/dnd" X11WIN="$x11win" \
        LAYER_DEMO="$layer_demo" \
        CONFIG="$dir/init.lua" \
        VARIANT="$variant" \
        timeout 120 "$bin" "$script" > "$dir/0xin.log" 2>&1
    if grep -qE "panicked|Assertion .* failed|dumped core" "$dir/0xin.log"; then
        echo "FAIL crashed (see 0xin.log)" >> "$dir/results"
    elif ! grep -q "0xin: shut down" "$dir/0xin.log"; then
        echo "FAIL did not shut down cleanly (hung, or killed; see 0xin.log)" >> "$dir/results"
    elif [ ! -s "$dir/results" ]; then
        echo "FAIL no results (see 0xin.log)" >> "$dir/results"
    fi
}

scenarios=("$@")
if [ ${#scenarios[@]} -eq 0 ]; then
    for f in "$here"/scenarios/*.sh; do scenarios+=("$(basename "$f" .sh)"); done
fi

failed=0
# Say how run $2, labelled $1, went.
report() {
    if grep -q "^FAIL" "$2/results"; then
        echo "FAIL $1"
        grep "^FAIL" "$2/results" | sed 's/^/     /'
        failed=1
    else
        echo "ok   $1 ($(grep -c '^PASS' "$2/results") checks)"
    fi
}

for name in "${scenarios[@]}"; do
    script=$here/scenarios/$name.sh
    [ -f "$script" ] || { echo "no scenario $name"; failed=1; continue; }
    outputs=$(header "$script" outputs)
    variants=$(header "$script" variants)
    gpu=$(header "$script" gpu)
    if [ "$gpu" = ab ] && [ "${GPU:-0}" != 1 ]; then
        echo "SKIP $name (needs GPU=1)"
        continue
    fi
    for variant in ${variants:--}; do
        [ "$variant" = - ] && variant=
        label=$name${variant:+.$variant}
        dir=$out_root/$label
        if [ "$gpu" = ab ]; then
            run_one "$dir/wlroots" "$script" "${outputs:-1}" "$variant" wlroots
            run_one "$dir/own" "$script" "${outputs:-1}" "$variant" own
            cat "$dir/wlroots/results" "$dir/own/results" > "$dir/results"
            python3 "$here/check.py" compare-dirs "$dir/wlroots" "$dir/own" >> "$dir/results"
        else
            run_one "$dir" "$script" "${outputs:-1}" "$variant" ""
        fi
        report "$label" "$dir"
        if [ "$gpu" = also ] && [ "${GPU:-0}" = 1 ]; then
            run_one "$dir.own" "$script" "${outputs:-1}" "$variant" own
            report "$label.own" "$dir.own"
        fi
    done
done
exit $failed
