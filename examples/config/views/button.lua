-- A container whose background fades in while the mouse is over it. Takes what rb.container takes.
local rb = require("oxybar")
local theme = require("theme")

return function(props)
  local style = props.style or {}
  style.height = 24
  style.padding = { x = theme.padding }
  style.background = { color = 0x00000000, corner_radius = 6 }
  style.transition = { curve = "sin", duration = 1.5 }
  style.hover = {
    background = { color = theme.colors.hover },
    transition = { curve = "sin", duration = 0.5 },
  }
  props.style = style
  return rb.container(props)
end
