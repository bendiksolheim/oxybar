-- Battery percentage, coloured when low.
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
    rb.text(battery.plugged_in and "AC" or "BAT", { font = theme.fonts.icon }),
    battery.percent .. "%",
  }
end
