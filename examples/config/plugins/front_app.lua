-- The name of the frontmost application.
local rb = require("rustybar")

local M = {}

function M.setup()
  local app = rb.add("front_app", {
    position = "left",
    padding_left = 10,
    icon = { drawing = false },
    label = { font = "SF Pro:Bold:13" },
  })
  app:subscribe("front_app_switched", function(env)
    app:set { label = { string = env.app } }
  end)
end

return M
