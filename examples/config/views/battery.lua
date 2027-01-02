-- Battery percentage with a ring that shows it, coloured when low.
local rb = require("oxybar")
local theme = require("theme")

---@param battery oxybar.BatteryEvent
local function color(battery)
  if battery.plugged_in or battery.percent > 25 then
    return theme.colors.text
  end
  return battery.percent <= 10 and theme.colors.danger or theme.colors.warning
end

---@param battery oxybar.BatteryEvent
return function(battery)
  return rb.container {
    style = { padding = { x = theme.padding }, gap = 8, color = color(battery) },
    rb.container {
      style = { width = 16, height = 16, transition = { duration = 0.4 } },
      draw = {
        rb.arc { thickness = 3, color = theme.colors.hover },
        rb.arc { thickness = 3, to = battery.percent / 100 },
      },
    },
    battery.percent .. "%",
  }
end
