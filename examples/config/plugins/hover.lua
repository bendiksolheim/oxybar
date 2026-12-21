-- Fades an item's background in when the mouse is over it.
local rb = require("rustybar")
local colors = require("plugins.colors")

return function(item)
  item:set { background = { drawing = true, color = 0x00000000, corner_radius = 6, height = 24 } }
  item:subscribe("mouse.entered", function()
    rb.animate({ curve = "sin", duration = 0.15 }, function()
      item:set { background = { color = colors.hover } }
    end)
  end)
  item:subscribe("mouse.exited", function()
    rb.animate({ curve = "sin", duration = 0.25 }, function()
      item:set { background = { color = 0x00000000 } }
    end)
  end)
end
