-- Wraps a widget so its background fades in while the mouse is over it.
-- Usage in init.lua: hover(clock())
local rb = require("oxybar")
local theme = require("theme")

return function(widget)
  return rb.map_view(widget, function(view, ctx)
    view.style = view.style or {}
    view.style.background = {
      color = ctx.hovered and theme.colors.hover or 0x00000000,
      corner_radius = 6,
    }
    view.style.height = 24
    view.style.transition = { curve = "sin", duration = ctx.hovered and 0.5 or 1.5 }
    return view
  end)
end
