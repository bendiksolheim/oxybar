-- Battery percentage, coloured when low. Hidden on machines without a battery.
local rb = require("oxybar")
local theme = require("theme")

---@param battery oxybar.BatteryEvent
local function color(battery)
  if battery.plugged_in or battery.percent > 25 then
    return theme.colors.text
  end
  return battery.percent <= 10 and theme.colors.danger or theme.colors.warning
end

return function(opts)
  opts = opts or {}
  return rb.widget {
    name = opts.name or "battery",
    style = { padding = theme.padding, gap = 8 },
    on = {
      -- Also sent once when the bar starts. Has `percent`, `charging` and `plugged_in`.
      battery_changed = function(_, env)
        return env
      end,
    },
    ---@param battery oxybar.BatteryEvent?
    view = function(battery)
      return battery and {
        style = { color = color(battery) },
        rb.text(battery.plugged_in and "AC" or "BAT", { font = theme.fonts.icon }),
        battery.percent .. "%",
      }
    end,
  }
end
