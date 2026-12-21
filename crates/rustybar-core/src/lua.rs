//! The Lua configuration and plugin API.
//!
//! The config file is plain Lua. It gets a `rustybar` module (also `require("rustybar")`):
//!
//! ```lua
//! local rb = require("rustybar")
//! rb.bar { height = 32, color = 0xcc1e1e2e, blur_radius = 30 }
//! rb.default { label = { font = "SF Pro:Semibold:13" } }
//! local clock = rb.add("clock", { position = "right" })
//! rb.every(10, function() clock:set { label = { string = os.date("%H:%M") } } end)
//! clock:on_click(function(env) rb.exec("open -a Calendar") end)
//! rb.animate({ curve = "tanh", duration = 0.3 }, function() clock:set { width = 80 } end)
//! ```

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

use mlua::{Function, Lua, MultiValue, Table, UserData, UserDataFields, UserDataMethods, Variadic};

use crate::anim::Curve;
use crate::model::{ItemKind, ModelError, Target};
use crate::value::{Leaf, Value};
use crate::world::{Effect, Subscription, World, log};

pub type Shared = Rc<RefCell<World>>;

/// Builds the event environment for one subscriber, given the subscriber's item (if any).
pub type EnvFn<'a> = dyn Fn(Option<&str>) -> Vec<(String, Value)> + 'a;

fn lua_err(e: ModelError) -> mlua::Error {
    mlua::Error::runtime(e.to_string())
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

pub fn to_lua(lua: &Lua, v: &Value) -> mlua::Result<mlua::Value> {
    Ok(match v {
        Value::Nil => mlua::Value::Nil,
        Value::Bool(b) => mlua::Value::Boolean(*b),
        Value::Number(n) if n.fract() == 0.0 && n.abs() < 9e15 => mlua::Value::Integer(*n as i64),
        Value::Number(n) => mlua::Value::Number(*n),
        Value::Color(c) => mlua::Value::Integer(i64::from(c.0)),
        Value::Str(s) => mlua::Value::String(lua.create_string(s)?),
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

fn props(table: Option<Table>) -> mlua::Result<Vec<(String, Value)>> {
    let mut out = Vec::new();
    if let Some(t) = table {
        flatten(&t, "", &mut out)?;
    }
    // `position` first: it decides which display and container the rest applies to.
    out.sort_by_key(|(k, _)| k != "position");
    Ok(out)
}

fn apply(world: &Shared, target: &Target, table: Option<Table>) -> mlua::Result<()> {
    for (path, value) in props(table)? {
        world.borrow_mut().set_prop(target, &path, &value).map_err(lua_err)?;
    }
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

fn subscribe(world: &Shared, item: Option<&str>, events: Vec<String>, func: Function) -> mlua::Result<()> {
    let mut w = world.borrow_mut();
    for event in events {
        w.subscriptions.push(Subscription { event, item: item.map(str::to_owned), func: func.clone() });
    }
    Ok(())
}

fn target_of(name: &str) -> Target {
    match name {
        "bar" => Target::Bar,
        "default" => Target::Default,
        _ => Target::Item(name.to_owned()),
    }
}

/// A handle to an item, returned by `rustybar.add` and friends.
#[derive(Clone)]
pub struct ItemHandle {
    name: String,
    world: Shared,
}

impl UserData for ItemHandle {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_field_method_get("name", |_, this| Ok(this.name.clone()));
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("set", |_, this, table: Table| {
            apply(&this.world, &Target::Item(this.name.clone()), Some(table))
        });
        methods.add_method("get", |lua, this, path: String| {
            let v = this.world.borrow_mut().model.get(&Target::Item(this.name.clone()), &path).map_err(lua_err)?;
            to_lua(lua, &v)
        });
        methods.add_method("subscribe", |_, this, (events, func): (mlua::Value, Function)| {
            subscribe(&this.world, Some(&this.name), event_names(events)?, func)
        });
        methods.add_method("on_click", |_, this, func: Function| {
            subscribe(&this.world, Some(&this.name), vec!["mouse.clicked".to_owned()], func)
        });
        methods.add_method("remove", |_, this, ()| this.world.borrow_mut().remove_item(&this.name).map_err(lua_err));
    }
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
        let mut api: Vec<(&str, mlua::Result<Function>)> = Vec::new();

        let w = self.world.clone();
        api.push(("bar", lua.create_function(move |_, t: Table| apply(&w, &Target::Bar, Some(t)))));

        let w = self.world.clone();
        api.push(("default", lua.create_function(move |_, t: Table| apply(&w, &Target::Default, Some(t)))));

        let w = self.world.clone();
        api.push((
            "add",
            lua.create_function(move |_, (name, t): (String, Option<Table>)| {
                w.borrow_mut().add_item(&name, ItemKind::Item).map_err(lua_err)?;
                apply(&w, &Target::Item(name.clone()), t)?;
                Ok(ItemHandle { name, world: w.clone() })
            }),
        ));

        let w = self.world.clone();
        api.push((
            "bracket",
            lua.create_function(move |_, (name, members, t): (String, Vec<String>, Option<Table>)| {
                w.borrow_mut().add_item(&name, ItemKind::Bracket { members }).map_err(lua_err)?;
                apply(&w, &Target::Item(name.clone()), t)?;
                Ok(ItemHandle { name, world: w.clone() })
            }),
        ));

        let w = self.world.clone();
        api.push((
            "item",
            lua.create_function(move |_, name: String| match w.borrow().model.item(&name) {
                Some(_) => Ok(ItemHandle { name, world: w.clone() }),
                None => Err(lua_err(ModelError::NoSuchItem(name))),
            }),
        ));

        let w = self.world.clone();
        api.push((
            "remove",
            lua.create_function(move |_, name: String| w.borrow_mut().remove_item(&name).map_err(lua_err)),
        ));

        let w = self.world.clone();
        api.push((
            "set",
            lua.create_function(move |_, (name, t): (String, Table)| apply(&w, &target_of(&name), Some(t))),
        ));

        let w = self.world.clone();
        api.push((
            "get",
            lua.create_function(move |lua, (name, path): (String, String)| {
                let v = w.borrow_mut().model.get(&target_of(&name), &path).map_err(lua_err)?;
                to_lua(lua, &v)
            }),
        ));

        let w = self.world.clone();
        api.push((
            "subscribe",
            lua.create_function(move |_, (events, func): (mlua::Value, Function)| {
                subscribe(&w, None, event_names(events)?, func)
            }),
        ));

        for (name, repeat) in [("every", true), ("after", false)] {
            let w = self.world.clone();
            api.push((
                name,
                lua.create_function(move |_, (seconds, func): (f64, Function)| {
                    let mut w = w.borrow_mut();
                    let now = w.now;
                    Ok(w.timers.add(now, seconds, repeat, func))
                }),
            ));
        }

        let w = self.world.clone();
        api.push(("cancel", lua.create_function(move |_, id: u64| Ok(w.borrow_mut().timers.cancel(id)))));

        let w = self.world.clone();
        api.push((
            "exec",
            lua.create_function(move |_, (cmd, callback): (String, Option<Function>)| {
                w.borrow_mut().effects.push(Effect::Exec { cmd, callback });
                Ok(())
            }),
        ));

        let w = self.world.clone();
        api.push((
            "animate",
            lua.create_function(move |_, (opts, body): (Table, Function)| {
                let curve_name: Option<String> = opts.get("curve")?;
                let curve = match curve_name {
                    Some(c) => Curve::from_value(&Curve::Linear, &["curve"], &Value::Str(c))
                        .map_err(|e| mlua::Error::runtime(e.to_string()))?,
                    None => Curve::Tanh,
                };
                let duration: f64 = opts.get::<Option<f64>>("duration")?.unwrap_or(0.25);
                let previous = w.borrow_mut().animation.replace((curve, duration));
                let result = body.call::<()>(());
                w.borrow_mut().animation = previous;
                result
            }),
        ));

        let w = self.world.clone();
        api.push((
            "add_event",
            lua.create_function(move |_, (name, notification): (String, Option<String>)| {
                w.borrow_mut().custom_events.insert(name, notification);
                Ok(())
            }),
        ));

        let w = self.world.clone();
        api.push((
            "trigger",
            lua.create_function(move |_, (event, env): (String, Option<Table>)| {
                let mut pairs = Vec::new();
                if let Some(t) = env {
                    flatten(&t, "", &mut pairs)?;
                }
                w.borrow_mut().effects.push(Effect::Trigger { event, env: pairs });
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
                log(&parts.join(" "));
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
        loaded.set("rustybar", &rb)?;
        lua.globals().set("rustybar", rb)?;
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

    /// Calls a Lua callback, logging (not propagating) errors so one bad plugin can't stop the bar.
    pub fn call(&self, func: &Function, args: impl mlua::IntoLuaMulti) {
        if let Err(e) = func.call::<MultiValue>(args) {
            log(&format!("lua error: {e}"));
        }
    }

    /// Delivers an event to its subscribers. `env` builds the environment for each subscriber.
    pub fn dispatch(&self, event: &str, only_item: Option<&str>, env: &EnvFn) {
        let subs = self.world.borrow().subscribers(event, only_item);
        for sub in subs {
            let mut pairs = vec![("event".to_owned(), Value::from(event))];
            if let Some(item) = &sub.item {
                pairs.push(("item".to_owned(), Value::from(item.as_str())));
            }
            pairs.extend(env(sub.item.as_deref()));
            let table = self.env_table(&pairs).expect("building a Lua table from plain values");
            self.call(&sub.func, table);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::display;
    use crate::value::Color;

    fn rt() -> Runtime {
        Runtime::new(None).unwrap()
    }

    fn get(rt: &Runtime, target: Target, path: &str) -> Value {
        rt.world.borrow_mut().model.get(&target, path).unwrap()
    }

    fn item(name: &str) -> Target {
        Target::Item(name.into())
    }

    fn err(rt: &Runtime, src: &str) -> String {
        rt.exec(src, "test").unwrap_err().to_string()
    }

    #[test]
    fn bar_default_and_items() {
        let rt = rt();
        rt.exec(
            r#"
            local rb = require("rustybar")
            rb.bar { height = 40, color = 0xff112233, ["padding_left"] = 5 }
            rb.default { label = { color = 0xff00ff00, font = "Menlo:Bold:12" } }
            local a = rb.add("a", { position = "left", label = { string = "hi" } })
            assert(a.name == "a")
            assert(a:get("label.string") == "hi")
            assert(a:get("label.color") == 0xff00ff00)
            rb.add("b")
            rb.set("b", { width = 12.5 })
            assert(rb.get("b", "width") == 12.5)
            assert(rb.get("bar", "height") == 40)
            assert(rb.get("default", "width") == nil)
            rb.set("bar", { hidden = true })
            rb.set("default", { drawing = false })
            assert(rb.item("b"):get("drawing") == true)
            rb.bracket("group", { "a", "b" }, { background = { color = 0xff000000 } })
            rb.bracket("plain", { "a" })
            rb.item("b"):remove()
            rb.remove("plain")
            "#,
            "test",
        )
        .unwrap();
        let w = rt.world.borrow();
        assert_eq!(w.model.bar.height, 40.0);
        assert_eq!(w.model.bar.color, Color(0xff112233));
        assert_eq!(w.model.bar.padding_left, 5.0);
        assert!(w.model.bar.hidden);
        assert!(!w.model.defaults.drawing);
        assert_eq!(w.model.items.iter().map(|i| i.name.as_str()).collect::<Vec<_>>(), ["a", "group"]);
        assert_eq!(w.model.item("a").unwrap().style.label.font.family, "Menlo");
    }

    #[test]
    fn api_errors() {
        let rt = rt();
        rt.exec(r#"rustybar.add("a")"#, "t").unwrap();
        assert!(err(&rt, r#"rustybar.add("a")"#).contains("item 'a' already exists"));
        assert!(err(&rt, r#"rustybar.bracket("a", {})"#).contains("already exists"));
        assert!(err(&rt, r#"rustybar.item("zz")"#).contains("no item named 'zz'"));
        assert!(err(&rt, r#"rustybar.remove("zz")"#).contains("no item named"));
        assert!(err(&rt, r#"rustybar.set("a", { nope = 1 })"#).contains("unknown property 'nope'"));
        assert!(err(&rt, r#"rustybar.get("a", "nope")"#).contains("unknown property"));
        assert!(err(&rt, r#"rustybar.item("a"):get("nope")"#).contains("unknown property"));
        assert!(err(&rt, r#"rustybar.set("a", { [1] = 2 })"#).contains("property names must be strings, got integer"));
        assert!(
            err(&rt, r#"rustybar.set("a", { width = print })"#).contains("'width': unsupported value of type function")
        );
        assert!(err(&rt, r#"rustybar.subscribe(1, function() end)"#).contains("expected event name(s), got integer"));
        assert!(
            err(&rt, r#"rustybar.animate({ curve = "wobble" }, function() end)"#).contains("invalid value for 'curve'")
        );
        assert!(err(&rt, r#"rustybar.item("a"):remove(); rustybar.item("a")"#).contains("no item"));
    }

    #[test]
    fn values_round_trip() {
        let lua = Lua::new();
        for v in [
            Value::Nil,
            Value::from(true),
            Value::from(2.0),
            Value::from(2.5),
            Value::Color(Color(7)),
            Value::from("s"),
        ] {
            let back = from_lua(&to_lua(&lua, &v).unwrap(), "p").unwrap();
            let expected = match v {
                Value::Color(c) => Value::Number(f64::from(c.0)),
                other => other,
            };
            assert_eq!(back, expected);
        }
    }

    #[test]
    fn subscriptions_and_dispatch() {
        let rt = rt();
        rt.exec(
            r#"
            seen = {}
            local a = rustybar.add("a")
            a:subscribe("space_change", function(env) table.insert(seen, env.event .. ":" .. env.item .. ":" .. tostring(env.extra)) end)
            a:subscribe({ "x", "y" }, function(env) table.insert(seen, env.event) end)
            a:on_click(function(env) table.insert(seen, "click:" .. env.button) end)
            rustybar.subscribe("space_change", function(env) table.insert(seen, "global:" .. tostring(env.item)) end)
            rustybar.subscribe("boom", function() error("kaboom") end)
            "#,
            "t",
        )
        .unwrap();
        rt.dispatch("space_change", None, &|item| vec![("extra".into(), Value::from(item.unwrap_or("none")))]);
        rt.dispatch("y", None, &|_| vec![]);
        let click = |_: Option<&str>| vec![("button".into(), Value::from("left"))];
        rt.dispatch("mouse.clicked", Some("a"), &click);
        rt.dispatch("mouse.clicked", Some("other"), &click);
        rt.dispatch("boom", None, &|_| vec![]);
        let seen: Vec<String> = rt.lua.globals().get("seen").unwrap();
        assert_eq!(seen, ["space_change:a:a", "global:nil", "y", "click:left"]);
    }

    #[test]
    fn timers_exec_trigger_and_events() {
        let rt = rt();
        rt.world.borrow_mut().now = 100.0;
        rt.exec(
            r#"
            local id = rustybar.every(5, function() end)
            rustybar.after(1, function() end)
            assert(rustybar.cancel(id) == true)
            assert(rustybar.cancel(id) == false)
            rustybar.exec("echo hi")
            rustybar.exec("echo hi", function(out, status) end)
            rustybar.trigger("custom", { a = 1, b = "two" })
            rustybar.trigger("bare")
            rustybar.add_event("theme", "AppleInterfaceThemeChangedNotification")
            rustybar.add_event("plain")
            "#,
            "t",
        )
        .unwrap();
        let w = rt.world.borrow();
        assert_eq!(w.timers.next_deadline(), Some(101.0));
        assert!(matches!(&w.effects[0], Effect::Exec { cmd, callback: None } if cmd == "echo hi"));
        assert!(matches!(&w.effects[1], Effect::Exec { callback: Some(_), .. }));
        assert!(matches!(&w.effects[2], Effect::Trigger { event, env } if event == "custom" && env.len() == 2));
        assert!(matches!(&w.effects[3], Effect::Trigger { env, .. } if env.is_empty()));
        assert_eq!(w.event_for_notification("AppleInterfaceThemeChangedNotification"), Some("theme".into()));
        assert_eq!(w.custom_events.get("plain"), Some(&None));
    }

    #[test]
    fn animate_block() {
        let rt = rt();
        rt.exec(
            r#"
            local a = rustybar.add("a", { width = 0 })
            rustybar.animate({ curve = "linear", duration = 2 }, function()
                a:set { width = 100, label = { string = "now" } }
            end)
            rustybar.animate({}, function() a:set { y_offset = 4 } end)
            a:set { padding_left = 1 }
            local ok = pcall(rustybar.animate, {}, function() error("inside") end)
            assert(not ok)
            a:set { padding_right = 2 }
            "#,
            "t",
        )
        .unwrap();
        let mut w = rt.world.borrow_mut();
        assert!(w.animation.is_none());
        assert_eq!(w.model.get(&item("a"), "label.string").unwrap(), Value::from("now"));
        assert_eq!(w.model.get(&item("a"), "padding_left").unwrap(), Value::from(1.0));
        assert_eq!(w.model.get(&item("a"), "padding_right").unwrap(), Value::from(2.0));
        w.step_animations(1.0);
        assert_eq!(w.model.get(&item("a"), "width").unwrap(), Value::from(50.0));
        drop(w);
        assert!(get(&rt, item("a"), "y_offset") != Value::from(0.0));
    }

    #[test]
    fn displays_log_and_package_path() {
        let dir = std::env::temp_dir().join(format!("rustybar-lua-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("plugins")).unwrap();
        std::fs::write(dir.join("plugins/hello.lua"), "return { greet = function() return 'hi' end }").unwrap();
        let rt = Runtime::new(Some(&dir)).unwrap();
        rt.world.borrow_mut().displays = vec![display(4, 1, 0.0)];
        rt.exec(
            r#"
            local d = rustybar.displays()
            assert(#d == 1 and d[1].id == 4 and d[1].main == true and d[1].width == 1000)
            assert(require("plugins.hello").greet() == "hi")
            assert(rustybar.config_dir ~= nil)
            rustybar.log("hello", 1, nil, {}, true)
            "#,
            "t",
        )
        .unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn env_tables() {
        let rt = rt();
        let t = rt.env_table(&[("a".into(), Value::from(1.0)), ("b".into(), Value::from("x"))]).unwrap();
        assert_eq!(t.get::<i64>("a").unwrap(), 1);
        assert_eq!(t.get::<String>("b").unwrap(), "x");
    }
}
