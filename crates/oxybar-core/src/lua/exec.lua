-- `oxybar.exec`: pauses the calling handler until the command is done, without blocking the bar.
-- The core resumes it with the output and the exit status.
local request = ...
local yield, isyieldable = coroutine.yield, coroutine.isyieldable

return function(cmd, opts)
  if not isyieldable() then
    error("oxybar.exec only works in 'state' functions, event handlers and timers", 2)
  end
  return yield(request(cmd, opts))
end
