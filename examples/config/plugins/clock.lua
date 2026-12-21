-- Date and time, refreshed every ten seconds. Click to open Calendar.
local rb = require("rustybar")
local hover = require("plugins.hover")

local M = {}

function M.setup()
  local clock = rb.add("clock", { position = "right", icon = { drawing = false } })
  local function update()
    clock:set { label = { string = os.date("%a %d %b  %H:%M") } }
  end
  update()
  rb.every(10, update)
  rb.subscribe("system_woke", update)
  hover(clock)
  clock:on_click(function()
    rb.exec("open -a Calendar")
  end)
end

return M
