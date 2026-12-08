#!/bin/sh
# What 0xin offers clients besides windows: the on-screen keyboard following
# a text field (text-input-v3), server-side decorations, screen capture
# (ext-image-copy-capture), the clipboard without focus (data-control), the
# virtual pointer, a window asking for every key (keyboard-shortcuts-inhibit),
# output power, and reloading the config when it is saved.
. "$TESTS/lib.sh"
# yes/no: whether file $1 has a line matching $2.
has() { if grep -qE -- "$2" "$1"; then echo yes; else echo no; fi; }
lines() { tr '\n' ' ' < "$1"; }

home
# A GTK window opens with its first entry focused: the keyboard shows, and
# hides again when the window goes.
gtk3-widget-factory & gtk=$!
sleep 5
kill $gtk; sleep 1
expect "keyboard for a text field" "$(lines "$OUT/osk")" "shown hidden "

term_logged deco
expect "server-side decoration" \
    "$(has "$OUT/deco.wl" 'zxdg_toplevel_decoration_v1#[0-9]+\.configure\(2\)')" yes
expect_log "virtual pointer" "0xin: virtual pointer attached"

WAYLAND_DEBUG=1 grim -t ppm "$OUT/capture.ppm" 2> "$OUT/grim.wl"
expect "capture by ext-image-copy-capture" \
    "$(has "$OUT/grim.wl" 'ext_image_copy_capture_manager_v1#[0-9]+\.create_session')" yes

echo hello-clipboard | wl-copy
expect "clipboard without focus" "$(WAYLAND_DEBUG=1 wl-paste 2> "$OUT/paste.wl")" hello-clipboard
expect "clipboard by data-control" "$(has "$OUT/paste.wl" 'data_control_manager_v1#[0-9]+\.get_data_device')" yes

# A window that asks for every key gets them: Super+h stays in it, until
# Ctrl+Alt+Escape (pass_keys) withdraws that.
"$GRABKEYS" 60 > "$OUT/grabkeys.out" & grabkeys=$!
sleep 1.5
expect_log "inhibit granted" "a client asked for all keys (shortcuts inhibit); granted"
expect "grab granted" "$(lines "$OUT/grabkeys.out")" "active "
key -M logo -k h -m logo
shot grabbed
expect_focus grabbed out1-RB,out1-RT
key -M ctrl -M alt -k Escape -m alt -m ctrl
expect "grab withdrawn" "$(lines "$OUT/grabkeys.out")" "active inactive "
key -M logo -k h -m logo
shot released
expect_focus released out1-LB,out1-LT
key -M logo -k l -m logo
key -M ctrl -M alt -k Escape -m alt -m ctrl
expect "grab granted again" "$(lines "$OUT/grabkeys.out")" "active inactive active "
kill $grabkeys; sleep 1
expect "keys passed on, off" \
    "$(grep -o 'keys pass through to the focused window: o[nf]*' "$OUT/0xin.log" | awk '{print $NF}' | tr '\n' ' ')" \
    "on off on off "

wlopm --off HEADLESS-1; sleep 0.5
expect_log "output powered off" "0xin: output 0 powered off"
wlopm --on HEADLESS-1; sleep 1
expect_log "output powered on" "0xin: output 0 powered on"
shot powered
expect "repainted after power on" "$(check pixel "$OUT/powered.ppm" 22 300)" 255,0,0

# Saving the config reloads it: no `0xinctl reload`.
sed -i 's/border_color_focused = { 1.0, 0.0, 0.0 }/border_color_focused = { 0.0, 1.0, 0.0 }/' "$CONFIG"
sleep 1
shot saved
expect "reloaded on save" "$(check pixel "$OUT/saved.ppm" 22 300)" 0,255,0
finish
