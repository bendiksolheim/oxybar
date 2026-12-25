-- The name of the frontmost application.
local rb = require("oxybar")
local theme = require("theme")

return function(opts)
  opts = opts or {}
  return rb.widget {
    name = opts.name or "front_app",
    style = { padding = theme.padding, font = theme.fonts.bold, margin = { left = 10 } },
    state = "",
    on = {
      -- Also sent once when the bar starts.
      front_app_changed = function(_, env)
        return env.app
      end,
    },
    view = function(app)
      return { app }
    end,
  }
end
