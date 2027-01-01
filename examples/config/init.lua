-- OxyBar example configuration.
-- Copy this folder to ~/.config/oxybar/ (or run with --config path/to/init.lua).
-- For completion and type checking there, replace .luarc.json with the one Homebrew installed:
--   cp "$(brew --prefix oxybar)/share/oxybar/luarc.json" ~/.config/oxybar/.luarc.json
-- The file is plain Lua. The bar reloads when any Lua file in this folder changes.
--
-- The program has one state. Subscriptions and clicks send messages, `update` turns a message into
-- a new state, and `view` turns the state into what is on screen. Files in `views` only hold
-- functions; everything that can happen to the bar is listed here.
local rb = require("oxybar")
local theme = require("theme")

local battery = require("views.battery")
local button = require("views.button")
local caffeine = require("views.caffeine")
local spaces = require("views.spaces")
local volume = require("views.volume")
local weather = require("views.weather")

local function now()
  return os.date("%a %d %b  %H:%M") --[[@as string]]
end

---@class State
---@field time string
---@field front_app string
---@field focus boolean
---@field awake boolean Whether caffeinate is running.
---@field battery oxybar.BatteryEvent? Missing on machines without a battery.
---@field volume VolumeState
---@field audio_apps string[] The apps that are outputting sound.
---@field weather string? Missing until it has been fetched.

return rb.program {
  ---@type State
  state = { time = now(), front_app = "", focus = false, awake = false, volume = {}, audio_apps = {} },

  subscriptions = {
    rb.every(10, "tick"),
    rb.every(10, "check_caffeine"),
    rb.every(600, "refresh_weather"),
    rb.on("started", "refresh_weather"),
    rb.on("started", "check_caffeine"),
    rb.on("system_woke", "tick"),
    rb.on("battery_changed", "battery_changed"),
    rb.on("volume_changed", "volume_changed"),
    rb.on("audio_apps_changed", "audio_apps_changed"),
    rb.on("front_app_changed", "front_app_changed"),
    -- Sent by other tools: oxybar trigger focus_mode STATE=on
    rb.on("focus_mode", "focus_changed"),
  },

  update = {
    tick = function(state)
      state.time = now()
      return state
    end,
    battery_changed = function(state, event)
      state.battery = event
      return state
    end,
    volume_changed = volume.changed,
    open_volume_panel = volume.open_panel,
    close_volume_panel = volume.close_panel,
    set_volume = volume.set,
    audio_apps_changed = function(state, event)
      state.audio_apps = event.apps
      return state
    end,
    front_app_changed = function(state, event)
      state.front_app = event.app
      return state
    end,
    focus_changed = function(state, event)
      state.focus = event.STATE == "on"
      return state
    end,
    open = function(state, app)
      return state, rb.exec({ "open", "-a", app })
    end,
    open_sound_settings = function(state)
      return state, rb.exec({ "open", "x-apple.systempreferences:com.apple.Sound-Settings.extension" })
    end,
    go_to_space = spaces.go_to,
    refresh_weather = weather.refresh,
    weather_loaded = weather.loaded,
    toggle_caffeine = caffeine.toggle,
    check_caffeine = caffeine.check,
    caffeine_checked = caffeine.checked,
  },

  ---@param state State
  view = function(state, display)
    return rb.container {
      window = { edge = "top", level = "floating", blur_radius = 30 },
      style = {
        width = "fill",
        height = 32,
        margin = { x = 8, top = 10 },
        padding = { x = 9 },
        font = theme.fonts.label,
        color = theme.colors.text,
        background = { color = theme.colors.bar, corner_radius = 10 },
      },

      rb.container {
        style = { width = "fill", gap = 6 },
        button { on_click = { "open", "System Settings" }, style = { font = "SF Pro:Bold:16" }, "\u{F8FF}" },
        spaces.view { count = 5, selected = display.space },
        rb.container { style = { margin = { left = 10 }, font = theme.fonts.bold }, state.front_app },
      },
      rb.container { style = { width = display.notch_width } },
      rb.container {
        style = { width = "fill", align_x = "right", gap = 6 },
        state.focus and rb.text("Focus", { color = theme.colors.accent }),
        state.weather,
        state.battery and battery(state.battery),
        #state.audio_apps > 0 and rb.text(
          table.concat(state.audio_apps, ", "),
          { max_width = 120, color = theme.colors.muted }
        ),
        volume.view(state.volume, state.audio_apps, display),
        caffeine.view(state.awake),
        button { on_click = { "open", "Calendar" }, state.time },
      },
    }
  end,
}
