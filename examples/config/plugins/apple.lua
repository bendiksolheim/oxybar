-- An Apple logo that opens System Settings.
local rb = require("rustybar")

return function(opts)
  opts = opts or {}
  return rb.widget {
    name = opts.name or "apple",
    icon = { string = "\u{F8FF}", font = "SF Pro:Bold:16" },
    label = { drawing = false },
    on = {
      ["mouse.clicked"] = function()
        rb.exec("open -a 'System Settings'")
      end,
    },
  }
end
