//! The Lua configuration API.
//!
//! The config returns a program, as in the Elm architecture. It has one state, and everything
//! that happens is a message that `update` turns into a new state:
//!
//! ```lua
//! local rb = require("oxybar")
//! return rb.program {
//!   state = { time = os.date("%H:%M") },
//!   subscriptions = { rb.every(10, "tick") },
//!   update = {
//!     tick = function(state)
//!       state.time = os.date("%H:%M")
//!       return state
//!     end,
//!   },
//!   view = function(state, display)
//!     return rb.container {
//!       window = { edge = "top" },
//!       style = { width = "fill", height = 32, align_x = "right" },
//!       state.time,
//!     }
//!   end,
//! }
//! ```
//!
//! The state is kept here as plain data, and Lua only ever gets a copy. A handler can therefore
//! change what it was given, and nothing has happened if it fails.

mod element;

use std::collections::BTreeMap;
use std::path::Path;

use mlua::{FromLua, Function, Lua, Table, UserData, Variadic};

use crate::platform::Display;
use crate::process::Cmd;
use crate::tree::{Message, Spec, Step};
use crate::value::Value;

/// How long `oxybar.exec` lets a command run, in seconds, unless told otherwise.
pub const EXEC_TIMEOUT: f64 = 10.0;

/// How deep tables can be nested, which also stops tables that contain themselves.
const MAX_DEPTH: usize = 16;

fn runtime(msg: impl Into<String>) -> mlua::Error {
    mlua::Error::runtime(msg.into())
}

/// Converts a scalar Lua value into a [`Value`].
fn from_lua(v: &mlua::Value, path: &str) -> mlua::Result<Value> {
    match v {
        mlua::Value::Nil => Ok(Value::Nil),
        mlua::Value::Boolean(b) => Ok(Value::Bool(*b)),
        mlua::Value::Integer(i) => Ok(Value::Number(*i as f64)),
        mlua::Value::Number(n) => Ok(Value::Number(*n)),
        mlua::Value::String(s) => Ok(Value::Str(s.to_str()?.to_owned())),
        other => Err(runtime(format!("'{path}': unsupported value of type {}", other.type_name()))),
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
        let key = from_lua(&k, path)?;
        let inner = format!("{path}.{}", k.to_string()?);
        Ok((key, data(&v, &inner, depth - 1)?))
    };
    Ok(Value::Table(table.pairs().map(copy).collect::<mlua::Result<_>>()?))
}

fn to_lua(lua: &Lua, v: &Value) -> mlua::Result<mlua::Value> {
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

/// A copy of one of our own values that Lua holds, if it is a `T`.
fn userdata<T: UserData + Clone + 'static>(v: &mlua::Value) -> Option<T> {
    v.as_userdata()?.borrow::<T>().ok().map(|t| t.clone())
}

/// Reads a message: a name, or `{ name, data }`. `place` names it in errors.
fn message(v: &mlua::Value, place: &str) -> mlua::Result<Message> {
    let (name, data) = match v {
        mlua::Value::Table(t) => (t.get(1)?, data(&t.get(2)?, place, MAX_DEPTH)?),
        v => (v.clone(), Value::Nil),
    };
    let mlua::Value::String(name) = &name else {
        return Err(runtime(format!("{place} must be a message: a name, or {{ name, data }}")));
    };
    Ok(Message { name: name.to_str()?.to_owned(), data: (data != Value::Nil).then_some(data) })
}

/// The message under a key or in an argument that can be left out.
fn optional_message(v: &mlua::Value, place: &str) -> mlua::Result<Option<Message>> {
    if v.is_nil() { Ok(None) } else { message(v, place).map(Some) }
}

/// Reads a command: text for the shell, or a list with a program and its arguments.
fn cmd(lua: &Lua, v: mlua::Value) -> mlua::Result<Cmd> {
    let mlua::Value::Table(t) = &v else { return String::from_lua(v, lua).map(Cmd::Shell) };
    // Everything in the table must be an argument. A `nil` in the middle or a named key is a
    // mistake, and leaving it out would run something else than what was meant.
    let count = t.pairs::<mlua::Value, mlua::Value>().count();
    let arg = |i: usize| match t.get(i)? {
        v @ (mlua::Value::String(_) | mlua::Value::Integer(_) | mlua::Value::Number(_)) => String::from_lua(v, lua),
        v => Err(runtime(format!(
            "a command in oxybar.exec must be a list of strings and numbers, but number {i} is {}",
            v.type_name()
        ))),
    };
    (1..=count.max(1)).map(arg).collect::<mlua::Result<_>>().map(Cmd::Program)
}

/// Work that `update` asks for, from `oxybar.exec`.
#[derive(Debug, Clone, PartialEq)]
pub struct Command {
    pub cmd: Cmd,
    pub timeout: f64,
    /// Sent with the result.
    pub message: Option<Message>,
}

impl UserData for Command {}

impl Command {
    fn new(cmd: Cmd, done: &mlua::Value, opts: Option<Table>) -> mlua::Result<Command> {
        let timeout = opts.map_or(Ok(None), |o| o.get::<Option<f64>>("timeout"))?.unwrap_or(EXEC_TIMEOUT);
        if !(timeout > 0.0 && timeout <= f64::from(u32::MAX)) {
            return Err(runtime("'timeout' must be a positive number of seconds"));
        }
        Ok(Command { cmd, timeout, message: optional_message(done, "the second argument of oxybar.exec")? })
    }
}

/// When to send a message.
#[derive(Debug, Clone, PartialEq)]
pub enum Subscription {
    Every(f64, Message),
    On(String, Message),
}

impl UserData for Subscription {}

impl Subscription {
    fn every(seconds: f64, m: &mlua::Value) -> mlua::Result<Subscription> {
        if !(seconds > 0.0 && seconds.is_finite()) {
            return Err(runtime("oxybar.every needs a positive number of seconds"));
        }
        Ok(Subscription::Every(seconds, message(m, "the second argument of oxybar.every")?))
    }

    fn message(&self) -> &Message {
        let (Subscription::Every(_, message) | Subscription::On(_, message)) = self;
        message
    }
}

/// What `oxybar.program` returns.
struct Definition {
    state: Value,
    subscriptions: Vec<Subscription>,
    update: BTreeMap<String, Function>,
    view: Function,
}

impl UserData for Definition {}

impl Definition {
    fn parse(t: &Table) -> mlua::Result<Definition> {
        for pair in t.pairs::<mlua::Value, mlua::Value>() {
            let key = pair?.0.to_string()?;
            if !["state", "subscriptions", "update", "view"].contains(&key.as_str()) {
                return Err(runtime(format!("unknown property '{key}' in oxybar.program")));
            }
        }
        let state: mlua::Value = t.get("state")?;
        if state.is_nil() {
            return Err(runtime("oxybar.program needs a 'state'"));
        }
        let mut subscriptions = Vec::new();
        let given: Option<Table> = t.get("subscriptions")?;
        for (i, s) in given.map_or(Ok(Vec::new()), |t| element::list(&t))? {
            let s = userdata::<Subscription>(&s);
            let error = || runtime(format!("subscription {i} must come from oxybar.on or oxybar.every"));
            subscriptions.push(s.ok_or_else(error)?);
        }
        let update: Option<BTreeMap<String, Function>> = t.get("update")?;
        let view: Option<Function> = t.get("view")?;
        let d = Definition {
            state: data(&state, "state", MAX_DEPTH)?,
            subscriptions,
            update: update.unwrap_or_default(),
            view: view.ok_or_else(|| runtime("oxybar.program needs a 'view' function"))?,
        };
        d.subscriptions.iter().try_for_each(|s| d.check(s.message()))?;
        Ok(d)
    }

    fn check(&self, m: &Message) -> mlua::Result<()> {
        if self.update.contains_key(&m.name) {
            return Ok(());
        }
        Err(runtime(format!("'update' has no handler for the message '{}'", m.name)))
    }
}

/// A running program.
pub struct Program {
    lua: Lua,
    definition: Definition,
}

impl Program {
    /// Runs a config. `dir` is where it finds its modules.
    pub fn load(source: &str, name: &str, dir: Option<&Path>) -> mlua::Result<Program> {
        let lua = Lua::new();
        install(&lua, dir)?;
        let result: mlua::Value = lua.load(source).set_name(name).eval()?;
        let definition = result.as_userdata().and_then(|p| p.take::<Definition>().ok());
        let definition = definition.ok_or_else(|| runtime("the config must return an oxybar.program"))?;
        Ok(Program { lua, definition })
    }

    pub fn state(&self) -> &Value {
        &self.definition.state
    }

    pub fn subscriptions(&self) -> &[Subscription] {
        &self.definition.subscriptions
    }

    /// Handles a message. The handler gets the state, the message's own data if it has any, and
    /// then `event`. On an error the state stays as it was.
    pub fn update(&mut self, m: &Message, event: &Value) -> mlua::Result<Vec<Command>> {
        let d = &self.definition;
        let handler = d.update.get(&m.name).expect("messages are checked before they are sent");
        let state = to_lua(&self.lua, &d.state)?;
        let args: Vec<mlua::Value> =
            m.data.iter().chain([event]).map(|v| to_lua(&self.lua, v)).collect::<mlua::Result<_>>()?;
        let (state, commands): (mlua::Value, mlua::Value) = handler.call((state, Variadic::from_iter(args)))?;
        if state.is_nil() {
            return Err(runtime("it returned no state, so nothing has changed; end it with 'return state'"));
        }
        let commands = self.commands(commands)?;
        self.definition.state = data(&state, "state", MAX_DEPTH)?;
        Ok(commands)
    }

    /// The second value from a handler: a command, or a list of them.
    fn commands(&self, v: mlua::Value) -> mlua::Result<Vec<Command>> {
        let values = match &v {
            mlua::Value::Table(t) => element::list(t)?.into_iter().map(|(_, v)| v).collect(),
            v if element::is_nothing(v) => Vec::new(),
            _ => vec![v],
        };
        let command = |v: mlua::Value| {
            let command = userdata::<Command>(&v);
            let error = || runtime(format!("commands must come from oxybar.exec, got {}", v.type_name()));
            let command = command.ok_or_else(error)?;
            command.message.iter().try_for_each(|m| self.definition.check(m))?;
            Ok(command)
        };
        values.into_iter().map(command).collect()
    }

    /// The windows on a display.
    pub fn view(&self, d: &Display) -> mlua::Result<Vec<(Step, Spec)>> {
        let state = to_lua(&self.lua, &self.definition.state)?;
        let result: mlua::Value = self.definition.view.call((state, display(&self.lua, d)?))?;
        let roots = element::roots(&result)?;
        for (_, root) in &roots {
            root.visit(&mut |spec| spec.on.messages().try_for_each(|m| self.definition.check(m)))?;
        }
        Ok(roots)
    }
}

/// What a view gets to know about a display.
fn display(lua: &Lua, d: &Display) -> mlua::Result<Table> {
    let t = lua.create_table()?;
    t.set("id", d.id)?;
    t.set("arrangement", d.arrangement)?;
    t.set("width", d.frame.width)?;
    t.set("height", d.frame.height)?;
    t.set("notch_width", d.notch_width)?;
    t.set("space", d.space)?;
    t.set("is_main", d.is_main)?;
    t.set("is_active", d.is_active)?;
    Ok(t)
}

fn install(lua: &Lua, dir: Option<&Path>) -> mlua::Result<()> {
    let exec =
        |lua: &Lua, (c, done, opts): (mlua::Value, mlua::Value, Option<Table>)| Command::new(cmd(lua, c)?, &done, opts);
    let on = |_: &Lua, (event, m): (String, mlua::Value)| {
        Ok(Subscription::On(event, message(&m, "the second argument of oxybar.on")?))
    };
    let log = |_: &Lua, args: Variadic<mlua::Value>| {
        let parts: Vec<String> = args.iter().map(|v| v.to_string().unwrap_or_default()).collect();
        tracing::info!(target: "lua", "{}", parts.join(" "));
        Ok(())
    };
    let rb = lua.create_table()?;
    rb.set("program", lua.create_function(|_, t: Table| Definition::parse(&t))?)?;
    rb.set("container", lua.create_function(|_, t: Table| element::container(&t))?)?;
    rb.set("text", lua.create_function(|_, (s, style): (mlua::Value, mlua::Value)| element::text(&s, &style))?)?;
    rb.set("arc", lua.create_function(|_, t: Table| element::arc(&t))?)?;
    rb.set("every", lua.create_function(|_, (s, m): (f64, mlua::Value)| Subscription::every(s, &m))?)?;
    rb.set("on", lua.create_function(on)?)?;
    rb.set("exec", lua.create_function(exec)?)?;
    rb.set("log", lua.create_function(log)?)?;

    let package: Table = lua.globals().get("package")?;
    if let Some(dir) = dir {
        let dir = dir.to_string_lossy();
        rb.set("config_dir", dir.as_ref())?;
        let path: String = package.get("path")?;
        package.set("path", format!("{dir}/?.lua;{dir}/?/init.lua;{path}"))?;
    }
    package.get::<Table>("loaded")?.set("oxybar", rb)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{display, logs};
    use crate::tree::SpecContent;
    use crate::value::table;

    fn load(source: &str) -> mlua::Result<Program> {
        Program::load(&format!("local rb = require('oxybar')\n{source}"), "test", None)
    }

    fn load_error(source: &str) -> String {
        load(source).err().expect("it should not load").to_string()
    }

    /// A program with the given handlers and view, whose state is `{ n = 1, deep = { list = { 1 } } }`.
    fn program(update: &str, view: &str) -> Program {
        load(&format!(
            "return rb.program {{
                state = {{ n = 1, deep = {{ list = {{ 1 }} }} }},
                update = {{ {update} }},
                view = function(state, display) {view} end,
            }}"
        ))
        .unwrap()
    }

    fn msg(name: &str, data: Option<Value>) -> Message {
        Message { name: name.into(), data }
    }

    /// What a program's only text says.
    fn shown(p: &Program) -> String {
        let (_, root) = p.view(&display(7, 1, 0.0)).unwrap().remove(0);
        let SpecContent::Children(children) = root.content else { panic!() };
        let SpecContent::Text(text) = &children[0].1.content else { panic!() };
        text.clone()
    }

    #[test]
    fn handlers_change_a_copy_of_the_state() {
        let mut p = program(
            "add = function(state, by, event)
                state.n = state.n + by + event.x
                table.insert(state.deep.list, by)
                return state
            end,
            fails = function(state) state.n = 100 error('oops') end,
            forgets = function(state) state.n = 100 end,
            odd = function(state) state.deep.f = print return state end,
            loops = function(state) state.deep.state = state return state end,
            only_command = function() return rb.exec('x') end",
            "return rb.container { window = {}, state.n .. ' ' .. #state.deep.list .. ' ' .. display.id }",
        );
        assert_eq!(shown(&p), "1 1 7");
        let event = table([("x", 10.0.into())]);
        assert_eq!(p.update(&msg("add", Some(5.0.into())), &event).unwrap(), []);
        assert_eq!(shown(&p), "16 2 7");
        for (name, expected) in [
            ("fails", "oops"),
            ("forgets", "it returned no state"),
            ("odd", "'state.deep.f': unsupported value of type function"),
            ("loops", "tables are nested too deeply"),
            ("only_command", "'state': unsupported value of type userdata"),
        ] {
            let e = p.update(&msg(name, None), &Value::Nil).unwrap_err().to_string();
            assert!(e.contains(expected), "{name}: {e}");
        }
        assert_eq!(shown(&p), "16 2 7");
    }

    #[test]
    fn handlers_return_commands() {
        let mut p = program(
            "one = function(state) return state, rb.exec('a') end,
            many = function(state)
                return state, { false, rb.exec('b', 'one'), rb.exec('c', { 'one', 2 }, { timeout = 0.5 }) }
            end,
            list = function(state) return state, rb.exec({ 'a', 'b c', 3 }) end,
            none = function(state) return state, state.n > 1 and rb.exec('a') end,
            wrong = function(state) state.n = 5 return state, 'x' end,
            unknown = function(state) return state, rb.exec('a', 'nope') end",
            "",
        );
        let mut run = |name: &str| p.update(&msg(name, None), &Value::Nil).map_err(|e| e.to_string());
        let command = |cmd: &str, timeout, message| Command { cmd: Cmd::Shell(cmd.into()), timeout, message };
        assert_eq!(run("one").unwrap(), [command("a", EXEC_TIMEOUT, None)]);
        assert_eq!(
            run("many").unwrap(),
            [command("b", EXEC_TIMEOUT, Some(msg("one", None))), command("c", 0.5, Some(msg("one", Some(2.0.into())))),]
        );
        assert_eq!(run("list").unwrap()[0].cmd, Cmd::Program(vec!["a".into(), "b c".into(), "3".into()]));
        assert_eq!(run("none").unwrap(), []);
        assert!(run("wrong").unwrap_err().contains("commands must come from oxybar.exec, got string"));
        assert!(run("unknown").unwrap_err().contains("'update' has no handler for the message 'nope'"));
        assert!(matches!(p.state(), Value::Table(t) if t.contains(&("n".into(), 1.0.into()))));
    }

    #[test]
    fn subscriptions_are_checked_when_loading() {
        let with = |subscriptions: &str| {
            format!(
                "return rb.program {{ state = 0, view = print, update = {{ a = print }}, subscriptions = {subscriptions} }}"
            )
        };
        let p = load(&with("{ rb.every(2, 'a'), false, rb.on('woke', { 'a', 1 }) }")).unwrap();
        let expected =
            [Subscription::Every(2.0, msg("a", None)), Subscription::On("woke".into(), msg("a", Some(1.0.into())))];
        assert_eq!(p.subscriptions(), expected);
        for (subscriptions, expected) in [
            ("{ rb.on('x', 'nope') }", "'update' has no handler for the message 'nope'"),
            ("{ 'x' }", "subscription 1 must come from oxybar.on or oxybar.every"),
            ("{ rb.on('x') }", "the second argument of oxybar.on must be a message"),
            ("{ rb.every(1, print) }", "the second argument of oxybar.every must be a message"),
            ("{ rb.every(0, 'a') }", "oxybar.every needs a positive number of seconds"),
        ] {
            let e = load_error(&with(subscriptions));
            assert!(e.contains(expected), "{subscriptions}: {e}");
        }
    }

    #[test]
    fn configs_must_return_a_program() {
        for (source, expected) in [
            ("", "the config must return an oxybar.program"),
            ("return rb.on('x', 'y')", "the config must return an oxybar.program"),
            ("return rb.program {}", "oxybar.program needs a 'state'"),
            ("return rb.program { state = 1 }", "oxybar.program needs a 'view' function"),
            ("return rb.program { state = print, view = print }", "'state': unsupported value of type function"),
            ("return rb.program { state = 1, stat = 1 }", "unknown property 'stat' in oxybar.program"),
            ("rb.exec(print)", "expected string"),
            ("rb.exec({})", "must be a list of strings and numbers, but number 1 is nil"),
            ("rb.exec({ 'x', nil, 'y' })", "but number 2 is nil"),
            ("rb.exec({ 'x', false })", "but number 2 is boolean"),
            ("rb.exec({ 'x', timeout = 1 })", "but number 2 is nil"),
            ("rb.exec('x', print)", "the second argument of oxybar.exec must be a message"),
            ("rb.exec('x', nil, { timeout = 0 })", "'timeout' must be a positive number of seconds"),
            ("rb.exec('x', nil, { timeout = 1/0 })", "'timeout' must be a positive number of seconds"),
        ] {
            let e = load_error(source);
            assert!(e.contains(expected), "{source}: {e}");
        }
    }

    #[test]
    fn views_can_only_send_known_messages() {
        let p = program("", "return rb.container { window = {}, rb.container { on_enter = 'nope' } }");
        let e = p.view(&display(1, 1, 0.0)).unwrap_err().to_string();
        assert!(e.contains("'update' has no handler for the message 'nope'"), "{e}");
    }

    #[test]
    fn values_round_trip() {
        let lua = Lua::new();
        for v in [Value::Nil, Value::from(true), Value::from(2.0), Value::from(2.5), Value::from("s")] {
            assert_eq!(from_lua(&to_lua(&lua, &v).unwrap(), "p").unwrap(), v);
        }
    }

    /// `types/oxybar.lua` is what editors know about the API.
    #[test]
    fn editor_types_match_the_api() {
        let types = include_str!("../../../types/oxybar.lua");
        let lua = Lua::new();
        install(&lua, None).unwrap();
        let api: Table = lua.load("return require('oxybar')").eval().unwrap();
        let mut names: Vec<String> = api.pairs::<String, Function>().map(|p| p.unwrap().0).collect();
        let functions = types.lines().filter_map(|l| l.strip_prefix("function rb.")?.split('(').next());
        let mut typed: Vec<&str> = functions.collect();
        names.sort();
        typed.sort();
        assert_eq!(typed, names);

        // Each `props!(Name { a, b })` is a class `oxybar.Name` with the same properties.
        let props: Vec<&str> = include_str!("style.rs").split("\nprops!(").skip(1).collect();
        assert!(!props.is_empty());
        for declaration in props {
            let (name, rest) = declaration.split_once(" {").unwrap();
            let properties = rest.split_once('}').unwrap().0.split(',').map(str::trim).filter(|p| !p.is_empty());
            let class = types.split_once(&format!("---@class oxybar.{name}\n")).expect(name).1;
            let fields = class.lines().map_while(|l| l.strip_prefix("---@field ")?.split('?').next());
            assert_eq!(fields.collect::<Vec<_>>(), properties.collect::<Vec<_>>(), "{name}");
        }
    }

    #[test]
    fn modules_and_logging() {
        let dir = std::env::temp_dir().join(format!("oxybar-lua-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("views")).unwrap();
        std::fs::write(dir.join("views/hello.lua"), "return 'hi'").unwrap();
        let source = "local rb = require('oxybar')
            rb.log(require('views.hello'), 1, nil, true, rb.config_dir ~= nil)
            return rb.program { state = 1, view = print }";
        let out = logs(None, || assert!(Program::load(source, "t", Some(&dir)).is_ok()));
        assert!(out.ends_with("INFO lua: hi 1 nil true true\n"), "{out}");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
