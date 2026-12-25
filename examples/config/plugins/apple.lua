-- An Apple logo that opens System Settings.
local rb = require("oxybar")
local theme = require("theme")

return function(opts)
  opts = opts or {}
  return rb.widget {
    name = opts.name or "apple",
    style = { padding = theme.padding, font = "SF Pro:Bold:16" },
    on = {
      mouse_clicked = function()
        rb.exec("open -a 'System Settings'")
      end,
    },
    view = function()
      return { "\u{F8FF}" }
    end,
  }
end
