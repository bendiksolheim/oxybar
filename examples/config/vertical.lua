-- A vertical bar in the proposed API: AeroSpace workspaces, the battery and a stacked clock.
-- Shows a list that changes length, and hover that changes content.
--
-- AeroSpace tells the bar about changes, in aerospace.toml:
--   exec-on-workspace-change = ['/bin/sh', '-c', 'oxybar trigger workspace_changed']
local rb = require("oxybar")
local theme = require("theme")

local function now()
  return { hours = os.date("%H"), minutes = os.date("%M") }
end

local function workspace(name, focused)
  return rb.container {
    key = name,
    on_click = { "go_to_workspace", name },
    style = {
      width = 28,
      height = 28,
      align_x = "center",
      color = focused and theme.colors.dark_text or theme.colors.text,
      background = { color = focused and theme.colors.accent or theme.colors.surface, corner_radius = 6 },
      transition = { duration = 0.2 },
    },
    name,
  }
end

return rb.program {
  state = { time = now(), workspaces = {}, focused = "" },

  subscriptions = {
    rb.every(10, "tick"),
    rb.on("started", "refresh_workspaces"),
    rb.on("workspace_changed", "refresh_workspaces"),
    rb.on("front_app_changed", "refresh_workspaces"),
    rb.on("battery_changed", "battery_changed"),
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
    refresh_workspaces = function(state)
      return state, {
        rb.exec("aerospace list-workspaces --monitor all --empty no", "workspaces_loaded"),
        rb.exec("aerospace list-workspaces --focused", "focused_loaded"),
      }
    end,
    workspaces_loaded = function(state, result)
      state.workspaces = {}
      for name in result.output:gmatch("[^\n]+") do
        table.insert(state.workspaces, name)
      end
      return state
    end,
    focused_loaded = function(state, result)
      state.focused = result.output:match("[^\n]*")
      return state
    end,
    go_to_workspace = function(state, name)
      return state, rb.exec(("aerospace workspace '%s'"):format(name))
    end,
    -- The state is shared by all displays, so it has to say which one the mouse is on.
    battery_entered = function(state, display_id)
      state.battery_hovered_on = display_id
      return state
    end,
    battery_exited = function(state)
      state.battery_hovered_on = nil
      return state
    end,
  },

  view = function(state, display)
    if not display.is_main then
      return nil
    end

    local workspaces = {}
    for i, name in ipairs(state.workspaces) do
      workspaces[i] = workspace(name, name == state.focused)
    end

    return rb.container {
      window = { edge = "left", level = "floating" },
      style = {
        direction = "column",
        width = 40,
        height = "fill",
        padding = { y = 8 },
        align_x = "center",
        font = theme.fonts.label,
        color = theme.colors.text,
        background = { color = theme.colors.bar },
      },

      rb.container { style = { direction = "column", height = "fill", align_y = "top", gap = 4 }, workspaces },
      rb.container {
        style = { direction = "column", align_x = "center", gap = 8 },
        state.battery and rb.container {
          on_enter = { "battery_entered", display.id },
          on_exit = "battery_exited",
          state.battery_hovered_on == display.id and state.battery.percent .. "%" or "BAT",
        },
        rb.container { style = { direction = "column" }, state.time.hours, state.time.minutes },
      },
    }
  end,
}
