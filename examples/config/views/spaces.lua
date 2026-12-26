-- One box per Mission Control space, highlighting the one on this display.
local rb = require("oxybar")
local theme = require("theme")

-- macOS key codes for 1..9, used with ctrl to switch desktops
-- (needs "Switch to Desktop N" shortcuts enabled in System Settings).
local key_codes = { 18, 19, 20, 21, 23, 22, 26, 28, 25 }

local M = {}

---@param opts { count: integer, selected: integer }
function M.view(opts)
  local boxes = {}
  for i = 1, opts.count do
    local selected = i == opts.selected
    boxes[i] = rb.container {
      on_click = { "go_to_space", i },
      style = {
        height = 22,
        padding = { x = 8 },
        font = theme.fonts.icon,
        color = selected and theme.colors.dark_text or theme.colors.text,
        background = { color = selected and theme.colors.accent or theme.colors.surface, corner_radius = 6 },
        transition = { curve = "tanh", duration = 0.2 },
      },
      i,
    }
  end
  return rb.container {
    style = {
      height = 28,
      padding = { x = 2 },
      gap = 4,
      background = { color = theme.colors.surface_dim, corner_radius = 8 },
    },
    boxes,
  }
end

-- Handles `go_to_space`.
function M.go_to(state, index)
  local script = 'tell application "System Events" to key code %d using control down'
  return state, rb.exec(("osascript -e '%s'"):format(script:format(key_codes[index])))
end

return M
