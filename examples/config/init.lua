-- OxyBar example configuration.
-- Copy this folder to ~/.config/oxybar/ (or run with --config path/to/init.lua).
-- For completion and type checking there, replace .luarc.json with the one Homebrew installed:
--   cp "$(brew --prefix oxybar)/share/oxybar/luarc.json" ~/.config/oxybar/.luarc.json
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
  level = "floating",

  -- `style` is the bar's own look, and `gap` the space between what is in it. As in CSS, only
  -- `font` and `color` are inherited by the groups, widgets and texts inside.
  style = {
    height = 32,
    margin = 8,
    y_offset = 10,
    padding = 9,
    gap = 6,
    font = theme.fonts.label,
    color = theme.colors.text,
    background = { color = theme.colors.bar, corner_radius = 10, blur_radius = 30 },
  },

  -- Each region lists its widgets left to right, as they appear on screen.
  left = {
    hover(apple()),
    rb.group {
      style = {
        height = 28,
        padding = 2,
        gap = 4,
        background = { color = theme.colors.surface_dim, corner_radius = 8 },
      },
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
