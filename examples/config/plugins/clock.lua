-- Date and time, refreshed every ten seconds. Click to open Calendar.
local rb = require("oxybar")
local theme = require("theme")

return function(opts)
  opts = opts or {}
  local function now()
    return os.date(opts.format or "%a %d %b  %H:%M")
  end
  return rb.widget {
    name = opts.name or "clock",
    style = { padding = theme.padding },
    state = now,
    every = 10,
    on = {
      tick = now,
      system_woke = now,
      mouse_clicked = function()
        rb.exec("open -a Calendar")
      end,
    },
    view = function(state)
      return { state }
    end,
  }
end
