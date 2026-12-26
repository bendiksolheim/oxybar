//! The Lua configuration and plugin API.
//!
//! The config file is plain Lua. It gets a `oxybar` module (also `require("oxybar")`).
//! Plugins describe widgets; the config decides where they go:
//!
//! ```lua
//! local rb = require("oxybar")
//! local function now() return os.date("%H:%M") end
//! local clock = rb.widget {
//!   name = "clock",
//!   state = now,
//!   every = 10,
//!   on = {
//!     tick = now,
//!     mouse_clicked = function() rb.exec("open -a Calendar") end,
//!   },
//!   view = function(state) return { style = { padding = 6 }, state } end,
//! }
//! rb.bar {
//!   style = { height = 32, gap = 8, font = "SF Pro:Semibold:13" },
//!   right = { rb.group { style = { background = { color = 0xff313244 } }, clock } },
//! }
//! ```
//!
//! Handlers in `on` get `(state, env)` and return the new state; `view` turns a state into
//! what is shown. See [`tree`] for how widgets are placed and [`tasks`] for how they run.

mod tasks;
mod tree;
mod view;

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

use mlua::{Function, Lua, Table, Variadic};

pub use tasks::{Instance, Task, Timer};

use crate::event::MouseKind;
use crate::value::Value;
use crate::world::{Effect, World};

/// How long `oxybar.exec` lets a command run, in seconds, unless told otherwise.
pub const EXEC_TIMEOUT: f64 = 10.0;

/// How deep tables can be nested in the data of `oxybar.trigger`, which also stops tables that
/// contain themselves.
const MAX_DEPTH: usize = 16;

pub type Shared = Rc<RefCell<World>>;

/// Builds the event environment for one subscriber, given the name of its widget (if any).
pub type EnvFn<'a> = dyn Fn(Option<&str>) -> Vec<(String, Value)> + 'a;

fn runtime(msg: impl Into<String>) -> mlua::Error {
    mlua::Error::runtime(msg.into())
}

/// Converts a scalar Lua value into a [`Value`].
pub fn from_lua(v: &mlua::Value, path: &str) -> mlua::Result<Value> {
    match v {
        mlua::Value::Nil => Ok(Value::Nil),
        mlua::Value::Boolean(b) => Ok(Value::Bool(*b)),
        mlua::Value::Integer(i) => Ok(Value::Number(*i as f64)),
        mlua::Value::Number(n) => Ok(Value::Number(*n)),
        mlua::Value::String(s) => Ok(Value::Str(s.to_str()?.to_owned())),
        other => Err(mlua::Error::runtime(format!("'{path}': unsupported value of type {}", other.type_name()))),
    }
}

/// Copies plain Lua data, including tables. `path` names it in errors.
fn data(v: &mlua::Value, path: &str, depth: usize) -> mlua::Result<Value> {
    let mlua::Value::Table(table) = v else { return from_lua(v, path) };
    if depth == 0 {
        return Err(runtime(format!("'{path}': tables are nested too deeply")));
    }
    let copy = |pair: mlua::Result<(mlua::Value, mlua::Value)>| {
        let (k, v) = pair?;
        Ok((from_lua(&k, path)?, data(&v, path, depth - 1)?))
    };
    Ok(Value::Table(table.pairs().map(copy).collect::<mlua::Result<_>>()?))
}

/// The data given to `oxybar.trigger`.
fn event_data(table: &Table) -> mlua::Result<Vec<(String, Value)>> {
    let copy = |pair: mlua::Result<(mlua::Value, mlua::Value)>| {
        let (k, v) = pair?;
        let mlua::Value::String(k) = &k else {
            return Err(runtime(format!("names in an event's data must be strings, got {}", k.type_name())));
        };
        let key = k.to_str()?.to_owned();
        let value = data(&v, &key, MAX_DEPTH)?;
        Ok((key, value))
    };
    table.pairs().map(copy).collect()
}

pub fn to_lua(lua: &Lua, v: &Value) -> mlua::Result<mlua::Value> {
    Ok(match v {
        Value::Nil => mlua::Value::Nil,
        Value::Bool(b) => mlua::Value::Boolean(*b),
        Value::Number(n) if n.fract() == 0.0 && n.abs() < 9e15 => mlua::Value::Integer(*n as i64),
        Value::Number(n) => mlua::Value::Number(*n),
        Value::Str(s) => mlua::Value::String(lua.create_string(s)?),
        Value::Table(pairs) => {
            let t = lua.create_table()?;
            for (k, v) in pairs {
                t.set(to_lua(lua, k)?, to_lua(lua, v)?)?;
            }
            mlua::Value::Table(t)
        }
    })
}

/// Flattens `{ label = { color = 1 } }` into `[("label.color", 1)]`. Dotted keys are kept.
pub fn flatten(table: &Table, prefix: &str, out: &mut Vec<(String, Value)>) -> mlua::Result<()> {
    for pair in table.pairs::<mlua::Value, mlua::Value>() {
        let (k, v) = pair?;
        let key = match &k {
            mlua::Value::String(s) => s.to_str()?.to_owned(),
            other => {
                return Err(mlua::Error::runtime(format!("property names must be strings, got {}", other.type_name())));
            }
        };
        let path = if prefix.is_empty() { key } else { format!("{prefix}.{key}") };
        match &v {
            mlua::Value::Table(t) => flatten(t, &path, out)?,
            _ => out.push((path.clone(), from_lua(&v, &path)?)),
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(())
}

/// Event names from a string or a list of strings.
fn event_names(v: mlua::Value) -> mlua::Result<Vec<String>> {
    match v {
        mlua::Value::String(s) => Ok(vec![s.to_str()?.to_owned()]),
        mlua::Value::Table(t) => t.sequence_values::<String>().collect(),
        other => Err(mlua::Error::runtime(format!("expected event name(s), got {}", other.type_name()))),
    }
}

fn subscribe(world: &Shared, events: Vec<String>, func: Function) -> mlua::Result<()> {
    for event in &events {
        let instead = match event.as_str() {
            tasks::TICK => "use oxybar.every",
            e if MouseKind::ALL.iter().any(|k| k.event() == e) => "handle it in a widget's 'on'",
            _ => continue,
        };
        return Err(runtime(format!("only widgets get '{event}': {instead}")));
    }
    let mut w = world.borrow_mut();
    for event in events {
        w.subscriptions.push((event, func.clone()));
    }
    Ok(())
}

/// Checks the arguments of `oxybar.exec`.
fn exec_request(_: &Lua, (cmd, opts): (String, mlua::Value)) -> mlua::Result<tasks::ExecRequest> {
    let timeout = match &opts {
        mlua::Value::Nil => EXEC_TIMEOUT,
        mlua::Value::Table(t) => t.get::<Option<f64>>("timeout")?.unwrap_or(EXEC_TIMEOUT),
        mlua::Value::Function(_) => {
            return Err(runtime("oxybar.exec takes no callback: it returns the output and the exit status"));
        }
        other => return Err(runtime(format!("exec options must be a table, got {}", other.type_name()))),
    };
    if !(timeout > 0.0 && timeout <= f64::from(u32::MAX)) {
        return Err(runtime("'timeout' must be a positive number of seconds"));
    }
    Ok(tasks::ExecRequest { cmd, timeout })
}

pub struct Runtime {
    pub lua: Lua,
    pub world: Shared,
}

impl Runtime {
    pub fn new(config_dir: Option<&Path>) -> mlua::Result<Runtime> {
        let lua = Lua::new();
        let world: Shared = Rc::new(RefCell::new(World::default()));
        let rt = Runtime { lua, world };
        rt.install(config_dir)?;
        Ok(rt)
    }

    fn install(&self, config_dir: Option<&Path>) -> mlua::Result<()> {
        let lua = &self.lua;
        let rb = lua.create_table()?;
        let text = |_: &Lua, (s, style): (mlua::Value, mlua::Value)| view::TextSpec::new(&s, &style);
        let map_view = |_: &Lua, (widget, f): (mlua::Value, Function)| tree::Widget::map_view(&widget, f);
        let mut api = vec![
            ("widget", lua.create_function(|_, t: Table| tree::Widget::parse(&t))),
            ("text", lua.create_function(text)),
            ("container", lua.create_function(|_, t: Table| view::ContainerSpec::parse(&t))),
            ("map_view", lua.create_function(map_view)),
            ("group", lua.create_function(|_, t: Table| tree::Group::parse(&t))),
        ];

        let w = self.world.clone();
        api.push((
            "bar",
            lua.create_function(move |lua, t: Table| {
                if std::mem::replace(&mut w.borrow_mut().bar_built, true) {
                    return Err(mlua::Error::runtime("oxybar.bar can only be called once"));
                }
                tree::build(lua, &w, tree::BarSpec::parse(&t)?)
            }),
        ));

        let w = self.world.clone();
        api.push((
            "reload",
            lua.create_function(move |_, ()| {
                w.borrow_mut().effects.push(Effect::Reload);
                Ok(())
            }),
        ));

        let w = self.world.clone();
        api.push((
            "subscribe",
            lua.create_function(move |_, (events, func): (mlua::Value, Function)| {
                subscribe(&w, event_names(events)?, func)
            }),
        ));

        for (name, repeat) in [("every", true), ("after", false)] {
            let w = self.world.clone();
            api.push((
                name,
                lua.create_function(move |_, (seconds, func): (f64, Function)| {
                    let mut w = w.borrow_mut();
                    let now = w.now;
                    Ok(w.timers.add(now, seconds, repeat, Timer::Call(func)))
                }),
            ));
        }

        let w = self.world.clone();
        api.push(("cancel", lua.create_function(move |_, id: u64| Ok(w.borrow_mut().timers.cancel(id)))));

        let request = lua.create_function(exec_request)?;
        api.push(("exec", lua.load(include_str!("lua/exec.lua")).set_name("=oxybar.exec").call(request)));

        let w = self.world.clone();
        api.push((
            "trigger",
            lua.create_function(move |_, (event, env): (String, Option<Table>)| {
                let env = env.as_ref().map_or(Ok(Vec::new()), event_data)?;
                w.borrow_mut().effects.push(Effect::Trigger { event, env });
                Ok(())
            }),
        ));

        let w = self.world.clone();
        api.push((
            "displays",
            lua.create_function(move |lua, ()| {
                let displays = w.borrow().displays.clone();
                displays
                    .iter()
                    .map(|d| {
                        let t = lua.create_table()?;
                        t.set("id", d.id)?;
                        t.set("arrangement", d.arrangement)?;
                        t.set("x", d.frame.x)?;
                        t.set("y", d.frame.y)?;
                        t.set("width", d.frame.width)?;
                        t.set("height", d.frame.height)?;
                        t.set("space", d.space)?;
                        t.set("main", d.is_main)?;
                        t.set("active", d.is_active)?;
                        Ok(t)
                    })
                    .collect::<mlua::Result<Vec<_>>>()
            }),
        ));

        api.push((
            "log",
            lua.create_function(|_, args: Variadic<mlua::Value>| {
                let parts: Vec<String> = args.iter().map(|v| v.to_string().unwrap_or_default()).collect();
                tracing::info!(target: "lua", "{}", parts.join(" "));
                Ok(())
            }),
        ));

        for (name, f) in api {
            rb.set(name, f?)?;
        }

        if let Some(dir) = config_dir {
            let dir = dir.to_string_lossy();
            rb.set("config_dir", dir.as_ref())?;
            let package: Table = lua.globals().get("package")?;
            let path: String = package.get("path")?;
            package.set("path", format!("{dir}/?.lua;{dir}/?/init.lua;{path}"))?;
        }

        let loaded: Table = lua.globals().get::<Table>("package")?.get("loaded")?;
        loaded.set("oxybar", &rb)?;
        lua.globals().set("oxybar", rb)?;
        Ok(())
    }

    /// Runs a chunk of Lua (the config file, or a test snippet).
    pub fn exec(&self, source: &str, name: &str) -> mlua::Result<()> {
        self.lua.load(source).set_name(name).exec()
    }

    pub fn env_table(&self, pairs: &[(String, Value)]) -> mlua::Result<Table> {
        let t = self.lua.create_table()?;
        for (k, v) in pairs {
            t.set(k.as_str(), to_lua(&self.lua, v)?)?;
        }
        Ok(t)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::display;

    fn rt() -> Runtime {
        Runtime::new(None).unwrap()
    }

    fn err(rt: &Runtime, src: &str) -> String {
        rt.exec(src, "test").unwrap_err().to_string()
    }

    #[test]
    fn api_errors() {
        let rt = rt();
        rt.exec("oxybar.bar {}", "t").unwrap();
        assert!(err(&rt, "oxybar.bar {}").contains("oxybar.bar can only be called once"));
        assert!(err(&rt, "oxybar.subscribe(1, function() end)").contains("expected event name(s), got integer"));
        for (event, instead) in [("'mouse_clicked'", "a widget's 'on'"), ("{ 'x', 'tick' }", "oxybar.every")] {
            let e = err(&rt, &format!("oxybar.subscribe({event}, function() end)"));
            assert!(e.contains("only widgets get '") && e.contains(instead), "{e}");
        }
        assert!(rt.world.borrow().subscriptions.is_empty());
        for (data, expected) in [
            ("{ 1 }", "names in an event's data must be strings, got integer"),
            ("{ a = { b = print } }", "'a': unsupported value of type function"),
            ("{ a = { [print] = 1 } }", "'a': unsupported value of type function"),
            ("(function() local t = {} t.t = t return t end)()", "'t': tables are nested too deeply"),
        ] {
            let e = err(&rt, &format!("oxybar.trigger('x', {data})"));
            assert!(e.contains(expected), "{data}: {e}");
        }
        for removed in ["add", "default", "bracket", "item", "remove", "add_event", "set", "get", "extend", "animate"] {
            assert!(err(&rt, &format!("oxybar.{removed}('x')")).contains("attempt to call a nil value"));
        }
    }

    #[test]
    fn values_round_trip() {
        let lua = Lua::new();
        for v in [Value::Nil, Value::from(true), Value::from(2.0), Value::from(2.5), Value::from("s")] {
            assert_eq!(from_lua(&to_lua(&lua, &v).unwrap(), "p").unwrap(), v);
        }
        let list = Value::Table(vec![(Value::from(1.0), Value::from("x"))]);
        let nested = Value::Table(vec![(Value::from("list"), list)]);
        assert_eq!(data(&to_lua(&lua, &nested).unwrap(), "p", 2).unwrap(), nested);
    }

    #[test]
    fn timers_trigger_and_events() {
        let rt = rt();
        rt.world.borrow_mut().now = 100.0;
        rt.exec(
            r#"
            local id = oxybar.every(5, function() end)
            oxybar.after(1, function() end)
            assert(oxybar.cancel(id) == true)
            assert(oxybar.cancel(id) == false)
            oxybar.subscribe({ "a", "b" }, function() end)
            oxybar.subscribe("a", function() end)
            oxybar.trigger("custom", { a = 1, b = "two" })
            oxybar.trigger("bare")
            oxybar.reload()
            "#,
            "t",
        )
        .unwrap();
        let w = rt.world.borrow();
        assert_eq!(w.timers.next_deadline(), Some(101.0));
        assert_eq!([w.subscribers("a").len(), w.subscribers("b").len()], [2, 1]);
        assert!(matches!(&w.effects[0], Effect::Trigger { event, env } if event == "custom" && env.len() == 2));
        assert!(matches!(&w.effects[1], Effect::Trigger { env, .. } if env.is_empty()));
        assert!(matches!(&w.effects[2], Effect::Reload));
    }

    #[test]
    fn exec_options() {
        let rt = rt();
        let exec =
            |args: &str| rt.fire(Timer::Call(rt.lua.load(format!("oxybar.exec({args})")).into_function().unwrap()));
        exec("'one'");
        exec("'two', { timeout = 0.5 }");
        exec("'three', {}");
        let requests: Vec<_> = std::mem::take(&mut rt.world.borrow_mut().effects)
            .into_iter()
            .filter_map(|e| if let Effect::Exec { cmd, timeout, .. } = e { Some((cmd, timeout)) } else { None })
            .collect();
        assert_eq!(requests, [("one".into(), EXEC_TIMEOUT), ("two".into(), 0.5), ("three".into(), EXEC_TIMEOUT)]);
        for (args, expected) in [
            ("'x', function() end", "oxybar.exec takes no callback"),
            ("'x', 1", "exec options must be a table, got integer"),
            ("'x', { timeout = 0 }", "'timeout' must be a positive number of seconds"),
            ("'x', { timeout = 1/0 }", "'timeout' must be a positive number of seconds"),
        ] {
            let out = crate::testutil::logs(None, || exec(args));
            assert!(out.contains(expected), "{args}: {out}");
        }
    }

    #[test]
    fn displays_log_and_package_path() {
        let dir = std::env::temp_dir().join(format!("oxybar-lua-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("plugins")).unwrap();
        std::fs::write(dir.join("plugins/hello.lua"), "return { greet = function() return 'hi' end }").unwrap();
        let rt = Runtime::new(Some(&dir)).unwrap();
        rt.world.borrow_mut().displays = vec![display(4, 1, 0.0)];
        let config = r#"
            local d = oxybar.displays()
            assert(#d == 1 and d[1].id == 4 and d[1].main == true and d[1].width == 1000)
            assert(require("plugins.hello").greet() == "hi")
            assert(oxybar.config_dir ~= nil)
            oxybar.log("hello", 1, nil, true)
            "#;
        let out = crate::testutil::logs(None, || rt.exec(config, "t").unwrap());
        assert!(out.ends_with("INFO lua: hello 1 nil true\n"), "{out}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn env_tables() {
        let rt = rt();
        let t = rt.env_table(&[("a".into(), Value::from(1.0)), ("b".into(), Value::from("x"))]).unwrap();
        assert_eq!(t.get::<i64>("a").unwrap(), 1);
        assert_eq!(t.get::<String>("b").unwrap(), "x");
    }

    /// `types/oxybar.lua` is what editors know about the API.
    #[test]
    fn editor_types_match_the_api() {
        let types = include_str!("../../../types/oxybar.lua");
        let rt = rt();
        let api: Table = rt.lua.globals().get("oxybar").unwrap();
        let mut names: Vec<String> = api.pairs::<String, Function>().map(|p| p.unwrap().0).collect();
        let functions = types.lines().filter_map(|l| l.strip_prefix("function rb.")?.split('(').next());
        let mut typed: Vec<&str> = functions.collect();
        names.sort();
        typed.sort();
        assert_eq!(typed, names);

        // Each `props!(Name { a, b })` is a class `oxybar.Name` with the same properties.
        let props: Vec<&str> = include_str!("style.rs").lines().filter_map(|l| l.strip_prefix("props!(")).collect();
        assert!(!props.is_empty());
        for line in props {
            let (name, properties) = line.trim_end_matches(" });").split_once(" { ").unwrap();
            let class = types.split_once(&format!("---@class oxybar.{name}\n")).expect(name).1;
            let fields = class.lines().map_while(|l| l.strip_prefix("---@field ")?.split('?').next());
            // The bar's regions are not properties.
            let fields = fields.filter(|f| name != "Bar" || !tree::REGIONS.iter().any(|r| r.0 == *f));
            assert_eq!(fields.collect::<Vec<_>>(), properties.split(", ").collect::<Vec<_>>(), "{name}");
        }

        // Containers have the style of widgets, without its last property.
        let fields = |class: &str| {
            let class = types.split_once(&format!("---@class oxybar.{class}\n")).unwrap().1;
            class.lines().map_while(|l| l.strip_prefix("---@field ")).collect::<Vec<_>>()
        };
        let widget = fields("WidgetStyle");
        let (transition, shared) = widget.split_last().unwrap();
        assert!(transition.starts_with("transition?"));
        let names =
            |fields: &[&str]| fields.iter().map(|f| f.split('?').next().unwrap().to_owned()).collect::<Vec<_>>();
        assert_eq!(names(&fields("ContainerStyle")), names(shared));
    }
}
