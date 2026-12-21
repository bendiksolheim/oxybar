-- Wraps a widget so its background fades in while the mouse is over it.
-- Usage in init.lua: hover(clock())
local rb = require("rustybar")
local theme = require("theme")

return function(widget)
  return rb.extend(widget, {
    background = { drawing = true, color = 0x00000000, corner_radius = 6, height = 24 },
    on = {
      ["mouse.entered"] = function(self)
        rb.animate({ curve = "sin", duration = 0.15 }, function()
          self:set { background = { color = theme.colors.hover } }
        end)
      end,
      ["mouse.exited"] = function(self)
        rb.animate({ curve = "sin", duration = 0.25 }, function()
          self:set { background = { color = 0x00000000 } }
        end)
      end,
    },
  })
end
