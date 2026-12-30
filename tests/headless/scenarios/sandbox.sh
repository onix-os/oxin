#!/bin/sh
# A sandboxed app (security-context-v1, as Flatpak does it) can show windows
# and be typed into, but isn't offered what would let it out: typing into
# other windows, reading the screen, the clipboard without focus, locking.
. "$TESTS/lib.sh"
yes_if() { if "$@"; then echo yes; else echo no; fi; }
offered() { "$@" wayland-info | grep -oE "interface: '[^']+'" | cut -d"'" -f2 | sort -u; }
wtype -s 40000 & sleep 0.5            # a keyboard all along, as a real seat has

offered > "$OUT/outside"
offered "$SANDBOX" > "$OUT/inside"
# Whole, so that a protocol added to 0xin has to be put on one side here too.
expect "hidden from it" "$(comm -23 "$OUT/outside" "$OUT/inside" | tr '\n' ' ')" \
"ext_data_control_manager_v1 ext_foreign_toplevel_image_capture_source_manager_v1 \
ext_foreign_toplevel_list_v1 ext_image_copy_capture_manager_v1 \
ext_output_image_capture_source_manager_v1 ext_session_lock_manager_v1 \
wp_security_context_manager_v1 xwayland_shell_v1 zwlr_data_control_manager_v1 \
zwlr_layer_shell_v1 zwlr_output_power_manager_v1 zwlr_screencopy_manager_v1 \
zwlr_virtual_pointer_manager_v1 zwp_virtual_keyboard_manager_v1 "
expect "nothing only it sees" "$(comm -13 "$OUT/outside" "$OUT/inside")" ""

# The tools themselves: refused inside, fine outside.
foot sh -c "cat > '$OUT/victim'" & sleep 1.5
expect "can't type" "$(yes_if "$SANDBOX" wtype -k a -k Return)" no
expect "can't take a screenshot" "$(yes_if "$SANDBOX" grim "$OUT/inside.png")" no
sleep 0.5
expect "nothing typed" "$(cat "$OUT/victim")" ""
key ok; key -k Return
expect "can type outside" "$(cat "$OUT/victim")" ok
expect "can take a screenshot outside" "$(yes_if grim "$OUT/outside.png")" yes

# Its own window works as any.
"$SANDBOX" foot --app-id boxed sh -c "cat > '$OUT/boxed'" & sleep 2
expect "its window shows" "$(0xinctl windows | awk '$5 == "boxed" {print $3, $4}')" "tiled focused"
key hello; key -k Return
expect "and is typed into" "$(cat "$OUT/boxed")" hello
finish
