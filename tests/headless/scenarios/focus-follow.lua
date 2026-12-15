-- The pointer goes with keyboard focus; windows close slowly enough that
-- their copy is still on screen when focus moves on.
oxin.cursor_follows_focus = true
oxin.animations = { close = 380 }
oxin.scratchpads["pad"] = { cmd = "foot --app-id pad sh -c 'sleep 300'" }
