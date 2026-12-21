-- Battery percentage from `pmset`, coloured when low. Hidden on machines without a battery.
local rb = require("rustybar")
local colors = require("plugins.colors")

local M = {}

-- Parses `pmset -g batt` output into a percentage and whether it is charging.
function M.parse(output)
  local percent = tonumber(output:match("(%d+)%%"))
  local charging = output:match("AC Power") ~= nil
  return percent, charging
end

function M.setup()
  local battery = rb.add("battery", { position = "right", icon = { string = "BAT" } })
  local function update()
    rb.exec("pmset -g batt", function(output)
      local percent, charging = M.parse(output)
      if not percent then
        battery:set { drawing = false }
        return
      end
      local color = colors.text
      if not charging and percent <= 10 then
        color = colors.danger
      elseif not charging and percent <= 25 then
        color = colors.warning
      end
      battery:set {
        icon = { string = charging and "AC" or "BAT", color = color },
        label = { string = percent .. "%", color = color },
      }
    end)
  end
  update()
  rb.every(120, update)
  rb.subscribe({ "power_source_change", "system_woke" }, update)
end

return M
