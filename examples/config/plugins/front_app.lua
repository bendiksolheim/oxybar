-- The name of the frontmost application.
local rb = require("rustybar")
local theme = require("theme")

return function(opts)
  opts = opts or {}
  return rb.widget {
    name = opts.name or "front_app",
    padding_left = 10,
    icon = { drawing = false },
    label = { font = theme.fonts.bold },
    on = {
      front_app_switched = function(self, env)
        self:set { label = { string = env.app } }
      end,
    },
  }
end
