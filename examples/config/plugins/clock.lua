-- Date and time, refreshed every ten seconds. Click to open Calendar.
local rb = require("rustybar")

return function(opts)
  opts = opts or {}
  return rb.widget {
    name = opts.name or "clock",
    icon = { drawing = false },
    every = 10,
    update_on = "system_woke",
    update = function(self)
      self:set { label = { string = os.date(opts.format or "%a %d %b  %H:%M") } }
    end,
    on = {
      ["mouse.clicked"] = function()
        rb.exec("open -a Calendar")
      end,
    },
  }
end
