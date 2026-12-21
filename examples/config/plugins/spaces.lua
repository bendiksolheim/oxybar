-- One item per Mission Control space, highlighting the visible one(s).
local rb = require("rustybar")
local colors = require("plugins.colors")

local M = {}

-- macOS key codes for 1..9, used with ctrl to switch desktops
-- (needs "Switch to Desktop N" shortcuts enabled in System Settings).
local key_codes = { 18, 19, 20, 21, 23, 22, 26, 28, 25 }

function M.setup(count)
  local names = {}
  for i = 1, count do
    local name = "space." .. i
    table.insert(names, name)
    local space = rb.add(name, {
      position = "left",
      space = i,
      padding_left = 2,
      padding_right = 2,
      icon = { string = tostring(i), padding_left = 8, padding_right = 8 },
      label = { drawing = false },
      background = { drawing = true, color = colors.surface, corner_radius = 6, height = 22 },
    })
    space:subscribe("space_change", function(env)
      rb.animate({ curve = "tanh", duration = 0.2 }, function()
        space:set {
          background = { color = env.selected and colors.accent or colors.surface },
          icon = { color = env.selected and colors.dark_text or colors.text },
        }
      end)
    end)
    space:on_click(function()
      local code = key_codes[i]
      if code then
        rb.exec(("osascript -e 'tell application \"System Events\" to key code %d using control down'"):format(code))
      end
    end)
  end
  rb.bracket("spaces", names, { background = { color = colors.surface_dim, corner_radius = 8, height = 28 } })
end

return M
