-- OxyBar example configuration.
-- Copy this folder to ~/.config/oxybar/ (or run with --config path/to/init.lua).
-- The file is plain Lua. The bar reloads when any Lua file in this folder changes.
--
-- Plugins describe how a widget looks and behaves; this file decides where each one goes.

local rb = require("oxybar")
local theme = require("theme")

local apple = require("plugins.apple")
local spaces = require("plugins.spaces")
local front_app = require("plugins.front_app")
local clock = require("plugins.clock")
local battery = require("plugins.battery")
local hover = require("plugins.hover")

rb.bar {
  position = "top",
  height = 32,
  margin = 8,
  y_offset = 10,
  corner_radius = 10,
  color = theme.colors.bar,
  blur_radius = 30,
  padding_left = 6,
  padding_right = 6,
  topmost = "window",

  -- Every item starts from this. A group's `style` applies on top, and a widget's own
  -- properties win over both.
  style = {
    padding_left = 3,
    padding_right = 3,
    icon = { font = theme.fonts.icon, color = theme.colors.text, padding_left = 6, padding_right = 4 },
    label = { font = theme.fonts.label, color = theme.colors.text, padding_left = 4, padding_right = 6 },
  },

  -- Each region lists its items left to right, as they appear on screen.
  left = {
    hover(apple()),
    rb.group {
      background = { color = theme.colors.surface_dim, corner_radius = 8, height = 28 },
      spaces { count = 5 },
    },
    front_app(),
  },
  right = {
    battery(),
    hover(clock()),
  },
}

-- Any event name works: other tools fire it with `oxybar trigger focus_mode STATE=on`.
-- Distributed notifications arrive as events under their own name too.
rb.subscribe("focus_mode", function(env)
  rb.log("focus mode is now", env.STATE)
end)
