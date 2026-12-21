-- One item per Mission Control space, highlighting the visible one(s).
-- Returns a list of widgets; wrap it in rb.group in init.lua to draw a background behind them.
local rb = require("rustybar")
local theme = require("theme")

-- macOS key codes for 1..9, used with ctrl to switch desktops
-- (needs "Switch to Desktop N" shortcuts enabled in System Settings).
local key_codes = { 18, 19, 20, 21, 23, 22, 26, 28, 25 }

return function(opts)
  opts = opts or {}
  local spaces = {}
  for i = 1, opts.count or 5 do
    spaces[i] = rb.widget {
      name = "space." .. i,
      space = i,
      padding_left = 2,
      padding_right = 2,
      icon = { string = tostring(i), padding_left = 8, padding_right = 8 },
      label = { drawing = false },
      background = { drawing = true, color = theme.colors.surface, corner_radius = 6, height = 22 },
      on = {
        space_change = function(self, env)
          rb.animate({ curve = "tanh", duration = 0.2 }, function()
            self:set {
              background = { color = env.selected and theme.colors.accent or theme.colors.surface },
              icon = { color = env.selected and theme.colors.dark_text or theme.colors.text },
            }
          end)
        end,
        ["mouse.clicked"] = function()
          local code = key_codes[i]
          if code then
            rb.exec(("osascript -e 'tell application \"System Events\" to key code %d using control down'"):format(code))
          end
        end,
      },
    }
  end
  return spaces
end
