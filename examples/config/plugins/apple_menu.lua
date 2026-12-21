-- An Apple logo with a popup menu of shortcuts.
local rb = require("rustybar")
local colors = require("plugins.colors")
local hover = require("plugins.hover")

local M = {}

local entries = {
  { name = "settings", label = "System Settings", cmd = "open -a 'System Settings'" },
  { name = "activity", label = "Activity Monitor", cmd = "open -a 'Activity Monitor'" },
  { name = "lock", label = "Lock Screen", cmd = "pmset displaysleepnow" },
}

function M.setup()
  local logo = rb.add("apple", {
    position = "left",
    icon = { string = "\u{F8FF}", font = "SF Pro:Bold:16" },
    label = { drawing = false },
    popup = {
      height = 28,
      y_offset = 6,
      blur_radius = 30,
      background = { drawing = true, color = colors.bar, corner_radius = 8, border_width = 1, border_color = colors.surface },
    },
  })
  hover(logo)
  logo:on_click(function()
    logo:set { popup = { drawing = "toggle" } }
  end)

  for _, entry in ipairs(entries) do
    local item = rb.add("apple." .. entry.name, {
      position = "popup.apple",
      width = 160,
      label = { string = entry.label },
    })
    hover(item)
    item:on_click(function()
      rb.exec(entry.cmd)
      logo:set { popup = { drawing = false } }
    end)
  end
end

return M
