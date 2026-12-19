-- A drop-down scratchpad at its default size: full width, 40% high. foot
-- would round a floating window's size down to its character cells.
oxin.scratchpads["pad"] = {
  cmd = "foot -o resize-by-cells=no --app-id pad sh -c 'sleep 300'",
  position = "top",
}
