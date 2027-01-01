-- Volume of the current output device, dimmed when muted. Hover for a panel where it can be changed.
local rb = require("oxybar")
local button = require("views.button")
local theme = require("theme")

local M = {}

local width = 220

---@class VolumeState
---@field output oxybar.VolumeEvent? Missing without an output device.
---@field panel integer? The display whose panel is open.

-- Handles `volume_changed`.
function M.changed(state, event)
  state.volume.output = event
  return state
end

-- Handles `open_volume_panel`.
function M.open_panel(state, display)
  state.volume.panel = display
  return state
end

-- Handles `close_volume_panel`.
function M.close_panel(state)
  state.volume.panel = nil
  return state
end

-- Handles `set_volume`, from a click on the level.
function M.set(state, event)
  local percent = math.floor(event.x / width * 100 + 0.5)
  return state, rb.exec({ "osascript", "-e", "set volume output volume " .. percent })
end

local function level(volume)
  return rb.container {
    on_click = "set_volume",
    -- Higher than what it shows, so it is easy to hit.
    style = { width = width, height = 20 },
    rb.container {
      style = { width = "fill", height = 6, background = { color = theme.colors.surface, corner_radius = 3 } },
      rb.container {
        style = {
          -- In points, since percentages don't move.
          width = width * volume.percent / 100,
          height = 6,
          background = { color = volume.muted and theme.colors.muted or theme.colors.accent, corner_radius = 3 },
        },
      },
    },
  }
end

local function panel(volume, apps)
  return rb.container {
    panel = { blur_radius = 30, transition = { duration = 0.2, curve = "sin" } },
    style = {
      direction = "column",
      gap = 8,
      padding = 14,
      -- The distance to the bar and to the edges of the screen.
      margin = { x = 8, top = 0 },
      color = theme.colors.text,
      background = { color = theme.colors.bar, corner_radius = 0 },
      -- Moves the level, instead of the slow one that the button around the panel has.
      transition = { duration = 0.2, curve = "sin" },
    },
    rb.text(volume.device, { font = theme.fonts.bold }),
    volume.percent and level(volume),
    rb.text(
      #apps > 0 and table.concat(apps, ", ") or "Nothing is playing",
      { max_width = width, color = theme.colors.muted }
    ),
    button { on_click = "open_sound_settings", "Sound settings…" },
  }
end

---@param state VolumeState
---@param apps string[]
---@param display oxybar.Display
function M.view(state, apps, display)
  local volume = state.output
  return volume and button {
    on_enter = { "open_volume_panel", display.id },
    on_exit = "close_volume_panel",
    style = { gap = 8, color = volume.muted and theme.colors.muted or nil },
    volume.muted and "🔇" or "🔊",
    -- Some devices, such as many monitors, have no volume to show.
    volume.percent and volume.percent .. "%",
    state.panel == display.id and panel(volume, apps),
  }
end

return M
