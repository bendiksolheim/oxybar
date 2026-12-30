-- Volume of the current output device, dimmed when muted. Click to open the sound settings.
local button = require("views.button")
local theme = require("theme")

---@param volume oxybar.VolumeEvent
return function(volume)
  return button {
    on_click = "open_sound_settings",
    style = { gap = 8, color = volume.muted and theme.colors.muted or nil },
    volume.muted and "🔇" or "🔊",
    -- Some devices, such as many monitors, have no volume to show.
    volume.percent and volume.percent .. "%",
  }
end
