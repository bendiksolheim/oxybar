-- One widget per Mission Control space, highlighting the visible one(s).
-- Returns a list of widgets; wrap it in rb.group in init.lua to draw a background behind them.
local rb = require("oxybar")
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
      style = {
        height = 22,
        padding = 8,
        font = theme.fonts.icon,
        background = { corner_radius = 6 },
        transition = { curve = "tanh", duration = 0.2 },
      },
      on = {
        mouse_clicked = function()
          local code = key_codes[i]
          if code then
            rb.exec(("osascript -e 'tell application \"System Events\" to key code %d using control down'"):format(code))
          end
        end,
      },
      -- `ctx.selected` is whether a display shows the widget's `space`.
      view = function(_, ctx)
        return {
          style = {
            color = ctx.selected and theme.colors.dark_text or theme.colors.text,
            background = { color = ctx.selected and theme.colors.accent or theme.colors.surface },
          },
          i,
        }
      end,
    }
  end
  return spaces
end
