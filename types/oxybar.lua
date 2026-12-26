---@meta oxybar

-- Types for the OxyBar API, read by editors through lua-language-server (https://luals.github.io).
-- The bar never loads this file. A test in crates/oxybar-core/src/lua.rs checks that its functions
-- and style properties are the ones that exist.

---A CSS colour (`"#rrggbb"` or `"#rrggbbaa"`) or a `0xAARRGGBB` number.
---@alias oxybar.Color string|integer

---A computed size, which is the default, is `"dynamic"`.
---@alias oxybar.Size number|"dynamic"

---Which displays something is shown on: a number is the display's place in the arrangement, from 1.
---@alias oxybar.DisplaySelector "all"|"main"|"active"|integer

---@alias oxybar.Align "left"|"center"|"right"

---@alias oxybar.Curve "linear"|"quadratic"|"sin"|"tanh"|"circ"|"exp"

---Space on the left and right.
---@class oxybar.Edges
---@field left? number
---@field right? number

---@class oxybar.Font
---@field family? string
---@field style? string Such as `"Semibold"`.
---@field size? number

---@class oxybar.Background
---@field color? oxybar.Color
---@field border_color? oxybar.Color
---@field border_width? number
---@field corner_radius? number

---@class oxybar.BarBackground
---@field color? oxybar.Color
---@field border_color? oxybar.Color
---@field border_width? number
---@field corner_radius? number
---@field blur_radius? number Blurs what is behind the bar.

---How a widget moves from its previous view to a new one.
---@class oxybar.Transition
---@field duration? number In seconds. Without one the change is immediate.
---@field curve? oxybar.Curve `"tanh"` by default.

---@class oxybar.TextStyle
---@field font? string|oxybar.Font `"Family:Style:Size"`, where parts can be left out. Inherited from the widget.
---@field color? oxybar.Color Inherited from the widget.
---@field padding? number|oxybar.Edges Inside the text's background.
---@field y_offset? number
---@field width? oxybar.Size Of the text itself, without padding.
---@field height? oxybar.Size Of the background. As high as the widget by default.
---@field align? oxybar.Align Where the text sits inside a fixed `width`.
---@field background? oxybar.Background

---@class oxybar.WidgetStyle
---@field width? oxybar.Size Padding included.
---@field height? oxybar.Size As high as the group or bar around it by default.
---@field align? oxybar.Align Where the content sits inside a fixed `width`.
---@field gap? number Space between pieces of content.
---@field padding? number|oxybar.Edges Inside the background.
---@field margin? number|oxybar.Edges Outside the background.
---@field y_offset? number
---@field font? string|oxybar.Font `"Family:Style:Size"`, where parts can be left out. Inherited by the content.
---@field color? oxybar.Color Inherited by the content.
---@field background? oxybar.Background
---@field transition? oxybar.Transition

---A container moves with its widget's `transition`, so it has none of its own.
---@class oxybar.ContainerStyle
---@field width? oxybar.Size Padding included.
---@field height? oxybar.Size As high as the container or widget around it by default.
---@field align? oxybar.Align Where the content sits inside a fixed `width`.
---@field gap? number Space between pieces of content.
---@field padding? number|oxybar.Edges Inside the background.
---@field margin? number|oxybar.Edges Outside the background, on top of the `gap` around it.
---@field y_offset? number
---@field font? string|oxybar.Font `"Family:Style:Size"`, where parts can be left out. Inherited by the content.
---@field color? oxybar.Color Inherited by the content.
---@field background? oxybar.Background

---@class oxybar.GroupStyle
---@field height? oxybar.Size As high as the group or bar around it by default.
---@field padding? number|oxybar.Edges Inside the background.
---@field margin? number|oxybar.Edges Outside the background.
---@field gap? number Space between the widgets and groups inside, on top of their margins.
---@field y_offset? number Moves everything inside too.
---@field font? string|oxybar.Font `"Family:Style:Size"`, where parts can be left out. Inherited by what is inside.
---@field color? oxybar.Color Inherited by what is inside.
---@field background? oxybar.Background

---@class oxybar.BarStyle
---@field height? number
---@field padding? number|oxybar.Edges
---@field margin? number|oxybar.Edges Between the bar and the sides of the screen.
---@field gap? number Space between the widgets and groups in a region, on top of their margins.
---@field y_offset? number
---@field font? string|oxybar.Font `"Family:Style:Size"`, where parts can be left out. Inherited by groups and widgets.
---@field color? oxybar.Color Inherited by groups and widgets.
---@field background? oxybar.BarBackground

---What every event has.
---@class oxybar.Event
---@field event string The event's name.
---@field widget? string The name of the widget handling it. Not set in `oxybar.subscribe`.

---An event that can have any data, such as the fields sent with `oxybar trigger` or `oxybar.trigger`.
---@class oxybar.CustomEvent: oxybar.Event
---@field [string] any

---@class oxybar.MouseEvent: oxybar.Event
---@field button "left"|"right"|"other"
---@field modifiers string Any of `shift`, `ctrl`, `alt` and `cmd`, separated by commas.
---@field x number From the left edge of the widget or container handling it.
---@field y number From its top edge.
---@field delta number How far it was scrolled.

---@class oxybar.SpaceEvent: oxybar.Event
---@field space integer Mission Control index of the space on the active display.

---@class oxybar.FrontAppEvent: oxybar.Event
---@field app string

---@class oxybar.BatteryEvent: oxybar.Event
---@field percent number
---@field charging boolean
---@field plugged_in boolean

---Handlers get the widget's state and the event, and return the new state. `nil` keeps the old one.
---Any other event name works too, such as those sent with `oxybar trigger`.
---@class oxybar.Handlers
---@field tick? fun(state: any, env: oxybar.Event): any Sent at the interval in the widget's `every`.
---@field mouse_clicked? fun(state: any, env: oxybar.MouseEvent): any
---@field mouse_scrolled? fun(state: any, env: oxybar.MouseEvent): any
---@field mouse_entered? fun(state: any, env: oxybar.Event): any
---@field mouse_exited? fun(state: any, env: oxybar.Event): any
---@field space_changed? fun(state: any, env: oxybar.SpaceEvent): any Also sent once when the bar starts.
---@field front_app_changed? fun(state: any, env: oxybar.FrontAppEvent): any Also sent once when the bar starts.
---@field battery_changed? fun(state: any, env: oxybar.BatteryEvent): any Also sent once when the bar starts. Never sent without a battery.
---@field displays_changed? fun(state: any, env: oxybar.Event): any
---@field system_will_sleep? fun(state: any, env: oxybar.Event): any
---@field system_woke? fun(state: any, env: oxybar.Event): any
---@field [string] fun(state: any, env: oxybar.CustomEvent): any

---@class oxybar.Context
---@field hovered boolean Whether the mouse is over the widget.
---@field is_hovered fun(key: string|number): boolean Whether the mouse is over the container with this key, or one inside it.
---@field selected? boolean Whether a display shows the widget's `space`. `nil` for widgets without one.

---What a widget shows: its content as positional values, and a style on top of the widget's own.
---`nil` and `false` are skipped, so `condition and oxybar.text(...)` works.
---@class oxybar.View
---@field style? oxybar.WidgetStyle
---@field [integer] oxybar.Content

---A string, a text, a container or a (nested) list of them.
---@alias oxybar.Content string|number|oxybar.Text|oxybar.Container|oxybar.ContentList|false|nil

---@class oxybar.ContentList
---@field [integer] oxybar.Content

---Like a widget's handlers: they get the widget's state and return its new one. `nil` keeps it.
---@class oxybar.ContainerHandlers
---@field mouse_clicked? fun(state: any, env: oxybar.MouseEvent): any
---@field mouse_scrolled? fun(state: any, env: oxybar.MouseEvent): any

---@class oxybar.ContainerSpec
---@field key? string|number Unique in the widget. For `ctx.is_hovered`, and so transitions can follow containers that change places.
---@field style? oxybar.ContainerStyle
---@field on? oxybar.ContainerHandlers The innermost container that handles an event gets it, or else the widget.
---@field [integer] oxybar.Content

---@class oxybar.WidgetSpec
---@field name string Unique on the bar.
---@field view fun(state: any, ctx: oxybar.Context): oxybar.View|false|nil What to show. `nil` or `false` hides the widget.
---@field state? any The first state, or a function returning it.
---@field on? oxybar.Handlers
---@field every? number Seconds between `tick` events. Needs a `tick` handler.
---@field style? oxybar.WidgetStyle The part of the look that never changes.
---@field space? integer Mission Control index of the space the widget represents, for `ctx.selected`.
---@field display? oxybar.DisplaySelector

---@class oxybar.GroupSpec
---@field style? oxybar.GroupStyle
---@field [integer] oxybar.Node

---@class oxybar.Bar
---@field position? "top"|"bottom"
---@field notch_width? number
---@field level? "below"|"floating"|"above" Behind normal windows (the default), over them, or over the menu bar too.
---@field sticky? boolean
---@field show_in_fullscreen? boolean
---@field display? oxybar.DisplaySelector
---@field style? oxybar.BarStyle
---@field left? oxybar.Node
---@field center? oxybar.Node
---@field right? oxybar.Node
---@field notch_left? oxybar.Node
---@field notch_right? oxybar.Node

---A widget, a group or a (nested) list of them.
---@alias oxybar.Node oxybar.Widget|oxybar.Group|oxybar.NodeList|false|nil

---@class oxybar.NodeList
---@field [integer] oxybar.Node

---Made with `oxybar.widget`.
---@class oxybar.Widget
---@field name string

---Made with `oxybar.group`.
---@class oxybar.Group

---Made with `oxybar.text`.
---@class oxybar.Text

---Made with `oxybar.container`.
---@class oxybar.Container

---@class oxybar.Display
---@field id integer
---@field arrangement integer Place in the display arrangement, from 1.
---@field x number
---@field y number
---@field width number
---@field height number
---@field space integer Mission Control index of the space it shows.
---@field main boolean
---@field active boolean

---@class oxybar.ExecOptions
---@field timeout? number Seconds before the command is killed, 10 by default.

---@class oxybar
---@field config_dir string The directory the config is in.
local rb = {}

---Places widgets and groups on the bar. Can only be called once.
---@param bar oxybar.Bar
function rb.bar(bar) end

---Describes a widget. It is not shown until it is placed with `oxybar.bar`.
---@param widget oxybar.WidgetSpec
---@return oxybar.Widget
function rb.widget(widget) end

---A box around widgets and other groups.
---@param group oxybar.GroupSpec
---@return oxybar.Group
function rb.group(group) end

---A piece of a widget's content with its own style.
---@param text string|number
---@param style? oxybar.TextStyle
---@return oxybar.Text
function rb.text(text, style) end

---A box in a widget's view, with its own layout and mouse events. It has no state of its own.
---@param container oxybar.ContainerSpec
---@return oxybar.Container
function rb.container(container) end

---The widget with `f` changing what its view returns. `f` isn't called while the widget is hidden.
---@param widget oxybar.Widget
---@param f fun(view: oxybar.View, ctx: oxybar.Context): oxybar.View|false|nil
---@return oxybar.Widget
function rb.map_view(widget, f) end

---Calls `f` on every event with one of these names. Mouse events and `tick` only go to widgets.
---@param events string|string[]
---@param f fun(env: oxybar.CustomEvent)
function rb.subscribe(events, f) end

---Sends an event to widgets and subscribers.
---@param event string
---@param env? table<string, any> Plain data, which can include tables.
function rb.trigger(event, env) end

---Runs a shell command and waits for it without blocking the bar. Only works in `state` functions,
---event handlers and timers.
---@param cmd string
---@param opts? oxybar.ExecOptions
---@return string output
---@return integer status The exit status, or -1 if the command could not run or was killed.
function rb.exec(cmd, opts) end

---Calls `f` repeatedly.
---@param seconds number
---@param f fun()
---@return integer id For `oxybar.cancel`.
function rb.every(seconds, f) end

---Calls `f` once.
---@param seconds number
---@param f fun()
---@return integer id For `oxybar.cancel`.
function rb.after(seconds, f) end

---Stops a timer.
---@param id integer
---@return boolean cancelled `false` if there was no such timer.
function rb.cancel(id) end

---@return oxybar.Display[]
function rb.displays() end

---Writes to the bar's log.
---@param ... any
function rb.log(...) end

---Loads the config again.
function rb.reload() end

---The same as `require("oxybar")`.
oxybar = rb

return rb
