---@meta oxybar

-- Types for the OxyBar API, read by editors through lua-language-server (https://luals.github.io).
-- The bar never loads this file. A test in crates/oxybar-core/src/lua.rs checks that its functions
-- and style properties are the ones that exist.

---A CSS colour (`"#rrggbb"` or `"#rrggbbaa"`) or a `0xAARRGGBB` number.
---@alias oxybar.Color string|integer

---Points, a percentage of what is around it such as `"50%"`, or `"fill"` for an equal share of the
---room that is left. As large as the content by default.
---@alias oxybar.Length number|"fill"|string

---Points, or a percentage of what is around it such as `"50%"`.
---@alias oxybar.Limit number|string

---@alias oxybar.Curve "linear"|"quadratic"|"sin"|"tanh"|"circ"|"exp"

---Space on each side. A single side wins over `x` and `y`.
---@class oxybar.Edges
---@field x? number Left and right.
---@field y? number Top and bottom.
---@field left? number
---@field right? number
---@field top? number
---@field bottom? number

---@class oxybar.Font
---@field family? string
---@field style? string Such as `"Semibold"`.
---@field size? number

---@class oxybar.Background
---@field color? oxybar.Color
---@field border_color? oxybar.Color
---@field border_width? number
---@field corner_radius? number

---How something moves from its previous style to a new one. Colours and sizes in points move; the
---rest changes immediately.
---@class oxybar.Transition
---@field duration? number In seconds. Without one the change is immediate.
---@field curve? oxybar.Curve `"tanh"` by default.

---Only `font` and `color` are inherited by what is inside. Texts have no `direction` or `gap`.
---@class oxybar.Style
---@field width? oxybar.Length Padding included.
---@field height? oxybar.Length Padding included.
---@field min_width? oxybar.Limit
---@field max_width? oxybar.Limit Text that doesn't fit is cut off.
---@field align_x? "left"|"center"|"right" Where the content sits. `"left"` by default.
---@field align_y? "top"|"center"|"bottom" Where the content sits. `"center"` by default.
---@field direction? "row"|"column" Which way the content is laid out. `"row"` by default.
---@field gap? number Space between the content.
---@field padding? number|oxybar.Edges Inside the background.
---@field margin? number|oxybar.Edges Outside the background. For a window, the distance from the edges of the screen.
---@field font? string|oxybar.Font `"Family:Style:Size"`, where parts can be left out.
---@field color? oxybar.Color Of text.
---@field background? oxybar.Background
---@field transition? oxybar.Transition Also moves everything inside that has no transition of its own.

---A part of a circle, in the middle of the container it is drawn in and as large as fits. Padding
---makes no difference. A shape takes no room, so a container with only shapes needs a size.
---@class oxybar.Arc
---@field from? number Where it starts, as a fraction of a turn clockwise from the top. `0` by default.
---@field to? number Where it ends. `1` by default, so an arc is a whole circle. Nothing is drawn unless it is after `from`.
---@field thickness? number Inwards from the edge of the circle. `2` by default. As thick as half the container, it is a pie.
---@field color? oxybar.Color The container's `color` by default.
---@field cap? "butt"|"round" The ends. Round ones reach beyond `from` and `to`. `"butt"` by default.
---@field transition? oxybar.Transition The container's by default.

---@class oxybar.KeyedArc: oxybar.Arc
---@field key? string|number Unique in the `draw` it is in. Lets transitions follow shapes that change places.

---Made with `oxybar.arc`.
---@class oxybar.Shape

---Shapes, where later ones are on top. `nil` and `false` are skipped.
---@class oxybar.ShapeList
---@field [integer] oxybar.Shape|oxybar.ShapeList|false|nil

---@class oxybar.HoverStyle
---@field color? oxybar.Color
---@field background? oxybar.Background
---@field transition? oxybar.Transition

---@class oxybar.ContainerStyle: oxybar.Style
---@field hover? oxybar.HoverStyle On top of the rest while the mouse is over the container.

---Makes a container a window of its own.
---@class oxybar.Window
---@field edge? "top"|"bottom"|"left"|"right" The side of the screen it is at. `"top"` by default.
---@field level? "below"|"floating"|"above" Behind normal windows (the default), over them, or over the menu bar too.
---@field sticky? boolean Stays on screen when switching spaces. `true` by default.
---@field blur_radius? number Blurs what is behind the window.
---@field show_in_fullscreen? boolean `false` by default.

---Makes a container a window of its own that belongs to the container around it, for more about it
---than fits in the bar. It opens away from the screen edge that the bar is at, centred on the
---container as far as the screen allows. In a panel it opens beyond that panel. Its `margin` is the
---distance to the window it opens from and to the edges of the screen.
---
---It is open when the view returns it. The mouse is over the container around it while it is over
---the panel or on the way there, so one `on_enter` and `on_exit` on that container can open and close
---it. Clicks and scrolling in the panel never reach that container.
---@class oxybar.Panel
---@field blur_radius? number Blurs what is behind the panel.
---@field transition? oxybar.Transition How it fades and slides in and out. Without a duration it opens and closes immediately.

---The name of a handler in `update`, or `{ name, data }`. The handler gets the state, then the
---message's own data if it has any, then the event.
---@alias oxybar.Message string|[string, any]

---What is in a container. `nil` and `false` are skipped, so `condition and thing` works.
---@alias oxybar.Content string|number|oxybar.Element|oxybar.ContentList|false|nil

---@class oxybar.ContentList
---@field [integer] oxybar.Content

---@class oxybar.Container
---@field key? string|number Unique in the container around it. Lets transitions follow containers that change places.
---@field window? oxybar.Window Needed on the containers that `view` returns, and not allowed on others.
---@field panel? oxybar.Panel Not on the containers that `view` returns.
---@field draw? oxybar.ShapeList|false Shapes between the background and the content.
---@field style? oxybar.ContainerStyle
---@field on_click? oxybar.Message With an `oxybar.MouseEvent`. Only the innermost container that has one sends it.
---@field on_scroll? oxybar.Message With an `oxybar.MouseEvent`. Only the innermost container that has one sends it.
---@field on_enter? oxybar.Message
---@field on_exit? oxybar.Message
---@field [integer] oxybar.Content

---Made with `oxybar.container` or `oxybar.text`.
---@class oxybar.Element

---@class oxybar.MouseEvent
---@field button "left"|"right"|"other"
---@field modifiers string Any of `shift`, `ctrl`, `alt` and `cmd`, separated by commas.
---@field x number From the left edge of the container.
---@field y number From its top edge.
---@field delta number How far it was scrolled.

---@class oxybar.SpaceEvent
---@field space integer Mission Control index of the space on the active display.

---@class oxybar.FrontAppEvent
---@field app string

---@class oxybar.BatteryEvent
---@field percent number
---@field charging boolean
---@field plugged_in boolean

---@class oxybar.VolumeEvent
---@field percent number? Missing if the device has no volume control, as with many monitors.
---@field muted boolean
---@field device string The name of the output device.

---@class oxybar.AudioAppsEvent
---@field apps string[] The names of the apps that are outputting sound, sorted. Some apps keep outputting silence while paused. Command line tools may be missing.

---What a command's message comes with.
---@class oxybar.Result
---@field output string
---@field status integer The exit status, or -1 if the command could not run or was killed.

---@class oxybar.Display
---@field id integer
---@field arrangement integer Place in the display arrangement, from 1.
---@field width number
---@field height number
---@field notch_width number `0` without a notch.
---@field space integer Mission Control index of the space it shows.
---@field is_main boolean
---@field is_active boolean

---@class oxybar.ProgramSpec
---@field state any The first state. Plain data: strings, numbers, booleans and tables of them.
---@field subscriptions? (oxybar.Subscription|false)[]
---@field update? table<string, fun(state: any, ...: any): any, (oxybar.Command|(oxybar.Command|false)[]|false)?> A handler for each message. It returns the new state, and optionally commands to run. It gets a copy of the state, so it can change it.
---@field view fun(state: any, display: oxybar.Display): oxybar.Element|(oxybar.Element|false)[]|false|nil The windows on a display. Runs for each one.

---Made with `oxybar.program`.
---@class oxybar.Program

---Made with `oxybar.on` or `oxybar.every`.
---@class oxybar.Subscription

---Made with `oxybar.exec`.
---@class oxybar.Command

---@class oxybar.ExecOptions
---@field timeout? number Seconds before the command is killed, 10 by default.

---@class oxybar
---@field config_dir string The directory the config is in.
local rb = {}

---What the config returns.
---@param program oxybar.ProgramSpec
---@return oxybar.Program
function rb.program(program) end

---A box with content.
---@param container oxybar.Container
---@return oxybar.Element
function rb.container(container) end

---A text with its own style. Plain strings and numbers are texts too.
---@param text string|number
---@param style? oxybar.Style
---@return oxybar.Element
function rb.text(text, style) end

---A part of a circle, for the `draw` of a container: rings, gauges and pies.
---@param arc oxybar.KeyedArc
---@return oxybar.Shape
function rb.arc(arc) end

---Sends a message when an event happens. Any name works: `oxybar trigger` sends events, and
---distributed notifications arrive under their own name.
---
---`started`, `space_changed`, `front_app_changed`, `battery_changed`, `volume_changed` and
---`audio_apps_changed` are sent once when the bar starts. Without a battery, `battery_changed` never is.
---@param event "started"|"space_changed"|"front_app_changed"|"battery_changed"|"volume_changed"|"audio_apps_changed"|"displays_changed"|"system_will_sleep"|"system_woke"|string
---@param message oxybar.Message
---@return oxybar.Subscription
function rb.on(event, message) end

---Sends a message repeatedly. A command that its handler returns is skipped while the same command
---from an earlier time is still running.
---@param seconds number
---@param message oxybar.Message
---@return oxybar.Subscription
function rb.every(seconds, message) end

---A command for `update` to return after the state. It runs without blocking the bar.
---
---A list is a program and its arguments, such as `{ "open", "-a", app }`. They reach the program
---exactly as they are, so use a list when any of them is a variable. A string is run by `/bin/sh`,
---for pipes, `&&` and the like. Anything put into one must be quoted for the shell.
---
---If the same command (equal `cmd`, `message` and `opts`) is started again before it is done, both
---run, but only the newest one's result is sent, so an old result never replaces a newer one. To
---get every result, give the messages different data.
---@param cmd string|(string|number)[]
---@param message? oxybar.Message Sent with an `oxybar.Result` when the command is done. Without one, a failure is logged.
---@param opts? oxybar.ExecOptions
---@return oxybar.Command
function rb.exec(cmd, message, opts) end

---Writes to the bar's log.
---@param ... any
function rb.log(...) end

return rb
