-- RustyBar example configuration.
-- Copy this folder to ~/.config/rustybar/ (or run with --config path/to/init.lua).
-- The file is plain Lua and is reloaded automatically when it changes.

local rb = require("rustybar")
local colors = require("plugins.colors")

rb.bar {
  position = "top",
  height = 32,
  margin = 8,
  y_offset = 10,
  corner_radius = 10,
  color = colors.bar,
  blur_radius = 30,
  padding_left = 6,
  padding_right = 6,
  topmost = "window",
}

-- Every item created after this starts from these properties.
rb.default {
  padding_left = 3,
  padding_right = 3,
  icon = { font = "SF Pro:Bold:14", color = colors.text, padding_left = 6, padding_right = 4 },
  label = { font = "SF Pro:Semibold:13", color = colors.text, padding_left = 4, padding_right = 6 },
}

-- Items on the left are placed left to right, items on the right right to left,
-- in the order they are added.
require("plugins.apple_menu").setup()
require("plugins.spaces").setup(5)
require("plugins.front_app").setup()
require("plugins.clock").setup()
require("plugins.battery").setup()

-- A custom event other tools can fire: `rustybar trigger focus_mode STATE=on`
rb.add_event("focus_mode")
rb.subscribe("focus_mode", function(env)
  rb.log("focus mode is now", env.STATE)
end)
