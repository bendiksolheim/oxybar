-- The temperature, fetched without blocking the bar. Keeps the last one if a request fails.
local rb = require("oxybar")

local M = {}

-- Handles `refresh_weather`.
function M.refresh(state)
  return state, rb.exec({ "curl", "-sf", "https://wttr.in/?format=%t" }, "weather_loaded")
end

-- Handles `weather_loaded`.
function M.loaded(state, result)
  if result.status == 0 then
    state.weather = result.output:match("^%s*(.-)%s*$")
  end
  return state
end

return M
