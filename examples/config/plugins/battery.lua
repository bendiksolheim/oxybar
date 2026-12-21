-- Battery percentage from `pmset`, coloured when low. Hidden on machines without a battery.
local rb = require("rustybar")
local theme = require("theme")

-- Parses `pmset -g batt` output into a percentage and whether it is charging.
local function parse(output)
  local percent = tonumber(output:match("(%d+)%%"))
  local charging = output:match("AC Power") ~= nil
  return percent, charging
end

local function widget(opts)
  opts = opts or {}
  return rb.widget {
    name = opts.name or "battery",
    icon = { string = "BAT" },
    every = 120,
    update_on = { "power_source_change", "system_woke" },
    update = function(self)
      rb.exec("pmset -g batt", function(output)
        local percent, charging = parse(output)
        if not percent then
          self:set { drawing = false }
          return
        end
        local color = theme.colors.text
        if not charging and percent <= 10 then
          color = theme.colors.danger
        elseif not charging and percent <= 25 then
          color = theme.colors.warning
        end
        self:set {
          icon = { string = charging and "AC" or "BAT", color = color },
          label = { string = percent .. "%", color = color },
        }
      end)
    end,
  }
end

-- Callable as `battery()`, with `battery.parse` exposed for testing.
return setmetatable({ parse = parse }, {
  __call = function(_, opts)
    return widget(opts)
  end,
})
