-- The config every headless scenario starts from; scenarios/<name>.lua and
-- scenarios/<name>.<variant>.lua are appended to it. Pure, distinct border
-- colours let check.py tell from a screenshot which window has focus.
local oxin = require("oxin")
oxin.gap = 20
oxin.background = { 0.0, 0.0, 0.0 }
oxin.border_width = 6
oxin.border_color_focused = { 1.0, 0.0, 0.0 }
oxin.border_color_unfocused = { 0.0, 0.0, 1.0 }
oxin.virtual_keyboard_binds = true
oxin.focus_follows_mouse = true
-- Focus keys leave the pointer where it is, as the scenarios written before
-- it moved along expect; focus-follow turns it on.
oxin.cursor_follows_focus = false
-- Screenshots right after a change see where windows end up; the
-- animation scenarios turn them back on.
oxin.animations = false
oxin.on.window(function(w)
  if w.app_id == "floaty" then return { float = true } end
end)
