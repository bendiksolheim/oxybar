//! Running widgets: their state, their queue of events, and the coroutines that let a handler
//! wait for a command without blocking the bar.
//!
//! A widget handles one event at a time. While a handler waits for `oxybar.exec`, later events
//! queue up, so a handler always gets the state the one before it returned.

use std::collections::VecDeque;

use mlua::{Function, IntoLuaMulti, Lua, MultiValue, Table, Thread, UserData};

use super::{EnvFn, Runtime, Shared, view};
use crate::geometry::Rect;
use crate::platform::Display;
use crate::scene::Hit;
use crate::style::WidgetStyle;
use crate::value::Value;
use crate::view::Id;
use crate::world::Effect;

/// The event a widget with `every` gets at each interval.
pub const TICK: &str = "tick";

#[derive(Debug)]
enum Job {
    /// Run the `state` function.
    Init(Function),
    Event {
        func: Function,
        env: Table,
        tick: bool,
    },
}

/// A widget on the bar.
#[derive(Debug)]
pub struct Instance {
    name: String,
    /// The style its views start from.
    base: WidgetStyle,
    view: Function,
    /// From `oxybar.map_view`, applied to the view in order.
    maps: Vec<Function>,
    on: Vec<(String, Function)>,
    /// From the containers in the view it shows.
    container_handlers: view::Handlers,
    state: mlua::Value,
    /// There is a state to show.
    ready: bool,
    /// Mission Control index of the space the widget represents, `0` for none.
    space: u32,
    /// While the mouse is over it, the keys of the containers the mouse is in.
    hovered: Option<Vec<String>>,
    /// A handler is running or waiting for a command.
    busy: bool,
    queue: VecDeque<Job>,
}

impl Instance {
    /// If `state` is a function, the widget is hidden until [`Runtime::start`] has run it.
    pub fn new(
        name: String,
        base: WidgetStyle,
        view: Function,
        maps: Vec<Function>,
        on: Vec<(String, Function)>,
        state: mlua::Value,
        space: u32,
    ) -> Instance {
        let (state, queue) = match state {
            mlua::Value::Function(f) => (mlua::Value::Nil, VecDeque::from([Job::Init(f)])),
            state => (state, VecDeque::new()),
        };
        let ready = queue.is_empty();
        Instance {
            name,
            base,
            view,
            maps,
            on,
            container_handlers: Vec::new(),
            state,
            ready,
            space,
            hovered: None,
            busy: false,
            queue,
        }
    }

    pub fn is_ready(&self) -> bool {
        self.ready
    }
}

#[derive(Debug, Clone)]
pub enum Timer {
    /// `oxybar.every` and `oxybar.after`.
    Call(Function),
    /// A widget's `every`, by its index.
    Tick(usize),
}

#[derive(Debug, Clone, Copy)]
enum Owner {
    Widget { index: usize, init: bool },
    Global,
}

/// A running coroutine.
#[derive(Debug)]
pub struct Task {
    thread: Thread,
    owner: Owner,
}

/// What `oxybar.exec` yields to the core.
pub struct ExecRequest {
    pub cmd: String,
    pub timeout: f64,
}

impl UserData for ExecRequest {}

/// Whether a display shows `space`, or `None` for widgets that represent no space.
fn selected(displays: &[Display], space: u32) -> Option<bool> {
    (space > 0).then(|| displays.iter().any(|d| d.space == space))
}

/// Calls a widget's `view` with its state and shows the result.
pub fn render(lua: &Lua, world: &Shared, index: usize) -> mlua::Result<()> {
    let (name, base, state, hovered, selected, functions) = {
        let w = world.borrow();
        let i = &w.widgets[index];
        let functions: Vec<Function> = std::iter::once(&i.view).chain(&i.maps).cloned().collect();
        (i.name.clone(), i.base.clone(), i.state.clone(), i.hovered.clone(), selected(&w.displays, i.space), functions)
    };
    let ctx = lua.create_table()?;
    ctx.set("hovered", hovered.is_some())?;
    let keys = hovered.unwrap_or_default();
    let is_hovered = move |_: &Lua, key: mlua::Value| Ok(keys.contains(&view::container_key(&key)?));
    ctx.set("is_hovered", lua.create_function(is_hovered)?)?;
    ctx.set("selected", selected)?;
    let mut value = state;
    for f in &functions {
        value = f.call((value, &ctx))?;
        // `map_view` functions only see views, not hidden widgets.
        if value.is_nil() || value.as_boolean() == Some(false) {
            break;
        }
    }
    let (view, handlers) = view::parse(&value, &base)?.unzip();
    let mut w = world.borrow_mut();
    w.widgets[index].container_handlers = handlers.unwrap_or_default();
    w.show(&name, view);
    Ok(())
}

impl Runtime {
    /// Runs the `state` functions. Called once the config has loaded.
    pub fn start(&self) {
        let count = self.world.borrow().widgets.len();
        for index in 0..count {
            self.advance(index);
        }
    }

    /// Delivers an event to every widget and subscriber, or only to one widget. `env` builds the
    /// environment for each widget (by name) or subscriber.
    pub fn dispatch(&self, event: &str, only: Option<&str>, env: &EnvFn) {
        let widgets: Vec<(usize, String, Function)> = {
            let w = self.world.borrow();
            let wanted = w.widgets.iter().enumerate().filter(|(_, i)| only.is_none_or(|name| i.name == name));
            let handler = |i: &Instance| i.on.iter().find(|(e, _)| e == event).map(|(_, f)| f.clone());
            wanted.filter_map(|(index, i)| Some((index, i.name.clone(), handler(i)?))).collect()
        };
        for (index, name, func) in widgets {
            let env = self.event_env(event, Some(&name), env);
            self.enqueue(index, Job::Event { func, env, tick: false });
        }
        if only.is_none() {
            let subscribers = self.world.borrow().subscribers(event);
            for func in subscribers {
                self.spawn(func, self.event_env(event, None, env));
            }
        }
    }

    /// Delivers a mouse event to the innermost container under the mouse that handles it, or else
    /// to the widget. `env` builds the environment from the area of the one that got it.
    pub fn dispatch_mouse(&self, event: &str, hit: &Hit, env: impl Fn(Rect) -> Vec<(String, Value)>) {
        let index = self.widget(&hit.widget);
        let found = {
            let w = self.world.borrow();
            let i = &w.widgets[index];
            let of_container = |(id, rect): &(Id, Rect)| {
                let handler = i.container_handlers.iter().find(|(owner, e, _)| owner == id && e == event)?;
                Some((handler.2.clone(), *rect))
            };
            let of_widget = || i.on.iter().find(|(e, _)| e == event).map(|(_, f)| (f.clone(), hit.rect));
            hit.containers.iter().find_map(of_container).or_else(of_widget)
        };
        let Some((func, rect)) = found else { return };
        let env = self.event_env(event, Some(&hit.widget), &|_| env(rect));
        self.enqueue(index, Job::Event { func, env, tick: false });
    }

    fn event_env(&self, event: &str, widget: Option<&str>, env: &EnvFn) -> Table {
        let mut pairs = vec![("event".to_owned(), Value::from(event))];
        pairs.extend(widget.map(|w| ("widget".to_owned(), Value::from(w))));
        pairs.extend(env(widget));
        self.env_table(&pairs).expect("building a Lua table from plain values")
    }

    /// Runs a timer that is due.
    pub fn fire(&self, timer: Timer) {
        let index = match timer {
            Timer::Call(func) => return self.spawn(func, ()),
            Timer::Tick(index) => index,
        };
        let (name, func) = {
            let w = self.world.borrow();
            let i = &w.widgets[index];
            if i.queue.iter().any(|j| matches!(j, Job::Event { tick: true, .. })) {
                return;
            }
            let handler = i.on.iter().find(|(e, _)| e == TICK).expect("'every' requires a tick handler");
            (i.name.clone(), handler.1.clone())
        };
        let env = self.event_env(TICK, Some(&name), &|_| Vec::new());
        self.enqueue(index, Job::Event { func, env, tick: true });
    }

    /// Updates the displays, and the widgets whose space is now shown or no longer shown.
    pub fn set_displays(&self, displays: Vec<Display>) {
        let changed: Vec<usize> = {
            let mut w = self.world.borrow_mut();
            let old = std::mem::replace(&mut w.displays, displays);
            let changed = |i: &Instance| selected(&old, i.space) != selected(&w.displays, i.space);
            w.widgets.iter().enumerate().filter(|(_, i)| changed(i)).map(|(index, _)| index).collect()
        };
        for index in changed {
            self.render(index);
        }
    }

    fn widget(&self, name: &str) -> usize {
        self.world.borrow().widgets.iter().position(|i| i.name == name).expect("only widgets get mouse events")
    }

    /// Tells a widget whether the mouse is over it, and over which of its containers with keys.
    pub fn set_hovered(&self, name: &str, hovered: Option<Vec<String>>) {
        let index = self.widget(name);
        self.world.borrow_mut().widgets[index].hovered = hovered;
        self.render(index);
    }

    fn enqueue(&self, index: usize, job: Job) {
        self.world.borrow_mut().widgets[index].queue.push_back(job);
        self.advance(index);
    }

    /// Handles a widget's queued events until it is empty or a handler waits for a command.
    fn advance(&self, index: usize) {
        loop {
            let (job, state) = {
                let mut w = self.world.borrow_mut();
                let i = &mut w.widgets[index];
                if i.busy {
                    return;
                }
                let Some(job) = i.queue.pop_front() else { return };
                i.busy = true;
                (job, i.state.clone())
            };
            match job {
                Job::Init(func) => self.run(func, Owner::Widget { index, init: true }, ()),
                Job::Event { func, env, .. } => self.run(func, Owner::Widget { index, init: false }, (state, env)),
            }
        }
    }

    /// Runs a function that belongs to no widget.
    fn spawn(&self, func: Function, args: impl IntoLuaMulti) {
        self.run(func, Owner::Global, args);
    }

    fn run(&self, func: Function, owner: Owner, args: impl IntoLuaMulti) {
        let thread = self.lua.create_thread(func).expect("creating a coroutine");
        self.step(Task { thread, owner }, args);
    }

    /// Continues a function that waited for a command, then handles what queued up meanwhile.
    pub fn resume(&self, task: Task, output: String, status: i32) {
        let owner = task.owner;
        self.step(task, (output, status));
        if let Owner::Widget { index, .. } = owner {
            self.advance(index);
        }
    }

    /// Runs a coroutine until it waits for a command or is done.
    fn step(&self, task: Task, args: impl IntoLuaMulti) {
        let result = task.thread.resume::<MultiValue>(args).and_then(|mut values| {
            let value = values.pop_front().unwrap_or(mlua::Value::Nil);
            if !task.thread.is_resumable() {
                return Ok((value, None));
            }
            let request = value.as_userdata().and_then(|ud| ud.take::<ExecRequest>().ok());
            let request = request.ok_or_else(|| super::runtime("only oxybar.exec can pause a handler"))?;
            Ok((mlua::Value::Nil, Some(request)))
        });
        let owner = task.owner;
        let value = match result {
            Ok((_, Some(ExecRequest { cmd, timeout }))) => {
                self.world.borrow_mut().effects.push(Effect::Exec { cmd, timeout, task });
                return;
            }
            Ok((value, None)) => Some(value),
            Err(e) => {
                self.log_error(owner, "", &e);
                None
            }
        };
        let Owner::Widget { index, init } = owner else { return };
        {
            let mut w = self.world.borrow_mut();
            let i = &mut w.widgets[index];
            i.busy = false;
            // A handler that returns nothing leaves the state as it is.
            let Some(state) = value.filter(|v| init || !v.is_nil()) else { return };
            i.state = state;
            i.ready = true;
        }
        self.render(index);
    }

    /// Shows a widget's current state. If its view fails, what is on screen stays.
    fn render(&self, index: usize) {
        if !self.world.borrow().widgets[index].ready {
            return;
        }
        if let Err(e) = render(&self.lua, &self.world, index) {
            self.log_error(Owner::Widget { index, init: false }, " view", &e);
        }
    }

    /// Errors are logged, not propagated, so one bad plugin can't stop the bar.
    fn log_error(&self, owner: Owner, what: &str, e: &mlua::Error) {
        match owner {
            Owner::Widget { index, .. } => {
                let name = self.world.borrow().widgets[index].name.clone();
                tracing::error!("lua error in \"{name}\"{what}: {e}");
            }
            Owner::Global => tracing::error!("lua error: {e}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{display, logs};

    fn none(_: Option<&str>) -> Vec<(String, Value)> {
        Vec::new()
    }

    /// A runtime with a bar whose left region is `widgets`, started.
    fn rt(widgets: &str) -> Runtime {
        let rt = Runtime::new(None).unwrap();
        rt.exec(&format!("seen = {{}}\noxybar.bar {{ left = {{ {widgets} }} }}"), "t").unwrap();
        rt.start();
        rt
    }

    /// The texts a widget shows, or `None` if it is hidden.
    fn shown(rt: &Runtime, name: &str) -> Option<Vec<String>> {
        let w = rt.world.borrow();
        let view = w.model.item(name).unwrap().view.as_ref()?;
        Some(view.content.iter().map(|t| t.text().string.clone()).collect())
    }

    /// The commands waiting to run, with the tasks to resume.
    fn commands(rt: &Runtime) -> Vec<(String, Task)> {
        let effects = std::mem::take(&mut rt.world.borrow_mut().effects);
        let exec = |e| if let Effect::Exec { cmd, task, .. } = e { Some((cmd, task)) } else { None };
        effects.into_iter().filter_map(exec).collect()
    }

    /// Finishes the only running command.
    fn finish(rt: &Runtime, output: &str) -> String {
        let (cmd, task) = commands(rt).pop().expect("a command is running");
        rt.resume(task, output.into(), 0);
        cmd
    }

    fn seen(rt: &Runtime) -> Vec<String> {
        rt.lua.globals().get("seen").unwrap()
    }

    #[test]
    fn handlers_return_the_new_state() {
        let rt = rt(r#"oxybar.widget {
            name = "a",
            state = 0,
            on = {
                add = function(state, env) return state + env.by end,
                look = function(state, env) table.insert(seen, env.event .. env.widget .. state) end,
            },
            view = function(state) return { state } end,
        }"#);
        assert_eq!(shown(&rt, "a").unwrap(), ["0"]);
        let by = |n: f64| move |_: Option<&str>| vec![("by".to_owned(), Value::from(n))];
        rt.dispatch("add", None, &by(2.0));
        rt.dispatch("add", Some("a"), &by(3.0));
        rt.dispatch("add", Some("other"), &by(100.0));
        rt.dispatch("look", None, &none);
        rt.dispatch("unknown", None, &none);
        assert_eq!(shown(&rt, "a").unwrap(), ["5"]);
        assert_eq!(seen(&rt), ["looka5"]);
    }

    #[test]
    fn state_functions_wait_for_commands() {
        let rt = rt(r#"oxybar.widget {
            name = "a",
            state = function() local out, status = oxybar.exec("one") return out .. status .. oxybar.exec("two") end,
            on = { x = function(state) return state .. "!" end },
            view = function(state) return { state } end,
        }"#);
        assert_eq!(shown(&rt, "a"), None);
        // Events and hovering wait for the first state.
        rt.dispatch("x", None, &none);
        rt.set_hovered("a", Some(vec![]));
        assert_eq!(finish(&rt, "1:"), "one");
        assert_eq!(shown(&rt, "a"), None);
        assert_eq!(finish(&rt, ":2"), "two");
        assert_eq!(shown(&rt, "a").unwrap(), ["1:0:2!"]);
    }

    #[test]
    fn one_event_at_a_time() {
        let rt = rt(r#"oxybar.widget {
            name = "a",
            state = "",
            every = 5,
            on = {
                tick = function(state) return state .. oxybar.exec("tick") end,
                click = function(state) return state .. "click " end,
            },
            view = function(state) return { state } end,
        }"#);
        for _ in 0..4 {
            rt.fire(Timer::Tick(0));
        }
        rt.dispatch("click", None, &none);
        assert_eq!(shown(&rt, "a").unwrap(), [""]);
        finish(&rt, "t1 ");
        // One tick was already waiting, so the others were skipped. Then came the click.
        assert_eq!(shown(&rt, "a").unwrap(), ["t1 "]);
        finish(&rt, "t2 ");
        assert_eq!(shown(&rt, "a").unwrap(), ["t1 t2 click "]);
        assert!(commands(&rt).is_empty());
    }

    #[test]
    fn hovering_and_map_view() {
        let rt = rt(r#"(function()
            local base = oxybar.widget {
                name = "a",
                state = "x",
                on = { hide = function() return false end },
                view = function(state, ctx) return state and { state, ctx.hovered and "hovered" } end,
            }
            local function add(s) return function(view, ctx) table.insert(view, s .. tostring(ctx.hovered)) return view end end
            return oxybar.map_view(oxybar.map_view(base, add("1")), add("2"))
        end)()"#);
        assert_eq!(shown(&rt, "a").unwrap(), ["x", "1false", "2false"]);
        rt.set_hovered("a", Some(vec![]));
        assert_eq!(shown(&rt, "a").unwrap(), ["x", "hovered", "1true", "2true"]);
        // Hidden widgets are not mapped.
        rt.dispatch("hide", None, &none);
        assert_eq!(shown(&rt, "a"), None);
    }

    #[test]
    fn views_know_which_containers_are_hovered() {
        let rt = rt(r#"oxybar.widget {
            name = "a",
            state = 1,
            on = { bad = function() return {} end },
            view = function(key, ctx) return { tostring(ctx.hovered), tostring(ctx.is_hovered(key)) } end,
        }"#);
        assert_eq!(shown(&rt, "a").unwrap(), ["false", "false"]);
        rt.set_hovered("a", Some(vec!["2".into()]));
        assert_eq!(shown(&rt, "a").unwrap(), ["true", "false"]);
        rt.set_hovered("a", Some(vec!["2".into(), "1".into()]));
        assert_eq!(shown(&rt, "a").unwrap(), ["true", "true"]);
        let out = logs(None, || rt.dispatch("bad", None, &none));
        assert!(out.contains("a container's key must be a string or a number, got table"), "{out}");
    }

    #[test]
    fn views_know_whether_their_space_is_shown() {
        let widget = |name: &str, space: &str| {
            let view = "view = function(_, ctx) renders = (renders or 0) + 1 return { tostring(ctx.selected) } end";
            format!("oxybar.widget {{ name = '{name}', {space} {view} }}")
        };
        let rt = rt(&[widget("one", "space = 1,"), widget("two", "space = 2,"), widget("none", "")].join(","));
        let all = |rt: &Runtime| ["one", "two", "none"].map(|n| shown(rt, n).unwrap().remove(0));
        assert_eq!(all(&rt), ["false", "false", "nil"]);
        rt.set_displays(vec![display(1, 1, 0.0)]);
        assert_eq!(all(&rt), ["true", "false", "nil"]);
        // Each display shows a space of its own.
        let second = Display { space: 2, ..display(2, 2, 1000.0) };
        rt.set_displays(vec![display(1, 1, 0.0), second]);
        assert_eq!(all(&rt), ["true", "true", "nil"]);
        // Only widgets with something new to show were rendered again.
        assert_eq!(rt.lua.globals().get::<u32>("renders").unwrap(), 5);
    }

    #[test]
    fn errors_keep_what_is_shown() {
        let rt = rt(r#"
            oxybar.widget {
                name = "a",
                state = "ok",
                on = {
                    fail = function() error("kaboom") end,
                    yield = function() coroutine.yield(1) end,
                    bad = function() return "bad" end,
                    good = function() return "good" end,
                },
                view = function(state) if state == "bad" then error("no view") end return { state } end,
            },
            oxybar.widget {
                name = "b",
                state = function() error("no state") end,
                on = { good = function(state) return tostring(state) end },
                view = function(state) return { state } end,
            }"#);
        assert_eq!(shown(&rt, "b"), None);
        for (event, message) in [
            ("fail", "lua error in \"a\": runtime error: "),
            ("fail", "kaboom"),
            ("yield", "lua error in \"a\": runtime error: only oxybar.exec can pause a handler"),
            ("bad", "lua error in \"a\" view: "),
        ] {
            let out = logs(None, || rt.dispatch(event, None, &none));
            assert!(out.contains(message), "{out}");
            assert_eq!(shown(&rt, "a").unwrap(), ["ok"]);
        }
        // Later events still work, and give a widget without a state its first one.
        rt.dispatch("good", None, &none);
        assert_eq!(shown(&rt, "a").unwrap(), ["good"]);
        assert_eq!(shown(&rt, "b").unwrap(), ["nil"]);
    }

    #[test]
    fn subscribers_and_timers_can_wait_too() {
        let rt = rt("");
        rt.exec(
            r#"
            oxybar.subscribe("x", function(env) table.insert(seen, env.event .. tostring(env.widget) .. oxybar.exec("sub")) end)
            oxybar.subscribe("fail", function() error("kaboom") end)
            "#,
            "t",
        )
        .unwrap();
        rt.dispatch("x", None, &none);
        // Events for one widget are not for subscribers.
        rt.dispatch("x", Some("a"), &none);
        assert_eq!(finish(&rt, "!"), "sub");
        let f = rt.lua.load("function() table.insert(seen, (oxybar.exec('timer'))) end").eval().unwrap();
        rt.fire(Timer::Call(f));
        assert_eq!(finish(&rt, "done"), "timer");
        assert_eq!(seen(&rt), ["xnil!", "done"]);
        let out = logs(None, || rt.dispatch("fail", None, &none));
        assert!(out.contains("lua error: runtime error: ") && out.contains("kaboom"), "{out}");
    }

    #[test]
    fn exec_is_refused_where_it_would_block() {
        let rt = rt(r#"oxybar.widget {
            name = "a",
            state = 1,
            on = { x = function() return 2 end },
            view = function(state) if state == 2 then oxybar.exec("no") end return {} end,
        }"#);
        let message = "oxybar.exec only works in 'state' functions, event handlers and timers";
        assert!(rt.exec("oxybar.exec('no')", "t").unwrap_err().to_string().contains(message));
        assert!(logs(None, || rt.dispatch("x", None, &none)).contains(message));
        assert!(commands(&rt).is_empty());
    }
}
