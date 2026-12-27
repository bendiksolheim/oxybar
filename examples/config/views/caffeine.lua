-- Keeps the display awake with `caffeinate` while it is on. Click to toggle.
local rb = require("oxybar")
local button = require("views.button")

local M = {}

-- The process id of the bar, which is the parent of the shell that popen starts.
local bar = assert(io.popen("echo $PPID")):read("l")

-- Finds the caffeinate that this bar started, and no others.
local pattern = "^caffeinate -d -w " .. bar .. "$"

-- Handles `toggle_caffeine`.
function M.toggle(state)
  state.awake = not state.awake
  if state.awake then
    -- A string, because only the shell can run it in the background. Without the redirect the bar
    -- would wait for its output, and kill it when the command times out. -w makes it quit when the
    -- bar does.
    return state, rb.exec("caffeinate -d -w " .. bar .. " >/dev/null &")
  end
  return state, rb.exec({ "pkill", "-f", pattern })
end

-- Handles `check_caffeine`. A reload loses the state but leaves caffeinate running, and nothing tells
-- the bar if caffeinate stops by itself.
function M.check(state)
  return state, rb.exec({ "pgrep", "-f", pattern }, "caffeine_checked")
end

-- Handles `caffeine_checked`.
function M.checked(state, result)
  state.awake = result.status == 0
  return state
end

---@param awake boolean
function M.view(awake)
  return button { on_click = "toggle_caffeine", awake and "☕" or "💤" }
end

return M
