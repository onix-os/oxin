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
for pkg in foot grim wlrctl wtype swaybg swaylock weston gtk3.dev; do
    path=$(nix build --no-link --print-out-paths "nixpkgs#$pkg" 2>/dev/null | tail -1)
    [ -n "$path" ] || { echo "cannot get nixpkgs#$pkg" >&2; exit 1; }
    PATH="$path/bin:$PATH"
done
PATH="$repo/target/debug:$PATH"
export PATH

# tools/vptr: a virtual pointer that can hold a button.
vptr=$out_root/bin/vptr
if [ ! -x "$vptr" ] || [ "$repo/tools/vptr.c" -nt "$vptr" ]; then
    proto=$(nix build --no-link --print-out-paths nixpkgs#wlr-protocols | tail -1)
    xml=$proto/share/wlr-protocols/unstable/wlr-virtual-pointer-unstable-v1.xml
    gen=$out_root/vptr-gen
    mkdir -p "$gen"
    wayland-scanner client-header "$xml" "$gen/vp.h"
    wayland-scanner private-code "$xml" "$gen/vp.c"
    cc -I"$gen" -o "$vptr" "$repo/tools/vptr.c" "$gen/vp.c" \
        $(pkg-config --cflags --libs wayland-client) || exit 1
fi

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
        OUT="$dir" TESTS="$here" VPTR="$vptr" CONFIG="$dir/init.lua" \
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
for name in "${scenarios[@]}"; do
    script=$here/scenarios/$name.sh
    [ -f "$script" ] || { echo "no scenario $name"; failed=1; continue; }
    outputs=$(header "$script" outputs)
    variants=$(header "$script" variants)
    gpu=$(header "$script" gpu)
    if [ -n "$gpu" ] && [ "${GPU:-0}" != 1 ]; then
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
        if grep -q "^FAIL" "$dir/results"; then
            echo "FAIL $label"
            grep "^FAIL" "$dir/results" | sed 's/^/     /'
            failed=1
        else
            echo "ok   $label ($(grep -c '^PASS' "$dir/results") checks)"
        fi
    done
done
exit $failed
