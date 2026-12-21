//! The declarative half of the Lua API: `rustybar.widget`, `rustybar.extend`, `rustybar.group`
//! and `rustybar.bar`, which turns a tree of widgets and groups into the flat item list.
//!
//! A widget is an inert description. Nothing exists until `rustybar.bar` places it: then the
//! item is created, styled (bar `style`, then group `style`s from the outside in, then the
//! widget's own properties) and its behaviour (`on`, `update`, `every`, `update_on`, `setup`)
//! is wired up.

use mlua::{AnyUserData, Function, Lua, Table, UserData, UserDataFields};

use super::{ItemHandle, Shared, event_names, flatten, from_lua, lua_err};
use crate::model::{ItemKind, Target};
use crate::style::{ItemStyle, Position};
use crate::value::{Prop, Value};
use crate::world::Subscription;

pub type Props = Vec<(String, Value)>;

fn runtime(msg: impl Into<String>) -> mlua::Error {
    mlua::Error::runtime(msg.into())
}

/// Prefixes an error with where in the tree it happened.
fn context(at: &str, e: mlua::Error) -> mlua::Error {
    runtime(format!("{at}: {}", e.to_string().trim_start_matches("runtime error: ")))
}

/// Property paths Lua may not set: placement comes from the tree, and popups are not in the Lua API.
pub fn check_path(path: &str) -> mlua::Result<()> {
    if path == "position" {
        return Err(runtime("'position' is decided by where the widget is placed in rustybar.bar"));
    }
    if path == "popup" || path.starts_with("popup.") {
        return Err(runtime(format!("'{path}': popups are not supported in the Lua API")));
    }
    Ok(())
}

/// Flattens one key of a property table and checks it against an item's properties.
fn item_prop(key: &str, value: &mlua::Value, out: &mut Props) -> mlua::Result<()> {
    let mut props = Vec::new();
    match value {
        mlua::Value::Table(t) => flatten(t, key, &mut props)?,
        v => props.push((key.to_owned(), from_lua(v, key)?)),
    }
    let mut scratch = ItemStyle::default();
    for (path, value) in &props {
        check_path(path)?;
        scratch.set(path, value).map_err(|e| runtime(e.to_string()))?;
    }
    out.extend(props);
    Ok(())
}

fn string_key(key: &mlua::Value) -> mlua::Result<String> {
    match key {
        mlua::Value::String(s) => Ok(s.to_str()?.to_owned()),
        other => Err(runtime(format!("property names must be strings, got {}", other.type_name()))),
    }
}

fn function(key: &str, value: mlua::Value) -> mlua::Result<Function> {
    match value {
        mlua::Value::Function(f) => Ok(f),
        other => Err(runtime(format!("'{key}' must be a function, got {}", other.type_name()))),
    }
}

/// An item's look and behaviour, before it is placed.
#[derive(Clone, Default)]
pub struct Widget {
    pub name: Option<String>,
    pub props: Props,
    pub update: Vec<Function>,
    pub every: Option<f64>,
    pub update_on: Vec<String>,
    pub on: Vec<(String, Function)>,
    pub setup: Vec<Function>,
}

impl UserData for Widget {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_field_method_get("name", |_, this| Ok(this.name.clone()));
    }
}

impl Widget {
    pub fn parse(table: &Table) -> mlua::Result<Widget> {
        let mut w = Widget::default();
        let mut pairs = table.pairs::<mlua::Value, mlua::Value>().collect::<mlua::Result<Vec<_>>>()?;
        pairs.sort_by_key(|(k, _)| k.to_string().unwrap_or_default());
        for (k, v) in pairs {
            let key = string_key(&k)?;
            match key.as_str() {
                "name" => match v {
                    mlua::Value::String(s) => w.name = Some(s.to_str()?.to_owned()),
                    other => return Err(runtime(format!("'name' must be a string, got {}", other.type_name()))),
                },
                "update" => w.update.push(function("update", v)?),
                "setup" => w.setup.push(function("setup", v)?),
                "every" => match v {
                    mlua::Value::Integer(n) if n > 0 => w.every = Some(n as f64),
                    mlua::Value::Number(n) if n > 0.0 => w.every = Some(n),
                    _ => return Err(runtime("'every' must be a positive number of seconds")),
                },
                "update_on" => w.update_on.extend(event_names(v)?),
                "on" => {
                    let mlua::Value::Table(t) = v else {
                        return Err(runtime(format!("'on' must be a table of event handlers, got {}", v.type_name())));
                    };
                    let mut handlers = t
                        .pairs::<mlua::Value, mlua::Value>()
                        .map(|pair| {
                            let (event, f) = pair?;
                            let event =
                                string_key(&event).map_err(|_| runtime("event names in 'on' must be strings"))?;
                            Ok((event.clone(), function(&format!("on.{event}"), f)?))
                        })
                        .collect::<mlua::Result<Vec<_>>>()?;
                    handlers.sort_by(|a, b| a.0.cmp(&b.0));
                    w.on.extend(handlers);
                }
                "style" => return Err(runtime("'style' is only allowed on rustybar.bar and rustybar.group")),
                _ => item_prop(&key, &v, &mut w.props)?,
            }
        }
        Ok(w)
    }

    /// `self` with `other` layered on top: properties and `every` from `other` win, handlers chain.
    pub fn merge(mut self, other: Widget) -> Widget {
        self.name = other.name.or(self.name);
        self.props.extend(other.props);
        self.update.extend(other.update);
        self.every = other.every.or(self.every);
        self.update_on.extend(other.update_on);
        self.on.extend(other.on);
        self.setup.extend(other.setup);
        self
    }
}

/// A background drawn behind its children, which also passes `style` down to them.
#[derive(Clone, Default)]
pub struct Group {
    pub props: Props,
    pub style: Props,
    pub children: Vec<Node>,
}

impl UserData for Group {}

impl Group {
    pub fn parse(table: &Table) -> mlua::Result<Group> {
        let mut g = Group::default();
        let len = table.raw_len() as i64;
        let mut pairs = table.pairs::<mlua::Value, mlua::Value>().collect::<mlua::Result<Vec<_>>>()?;
        pairs.sort_by_key(|(k, _)| k.to_string().unwrap_or_default());
        for (k, v) in pairs {
            if matches!(k, mlua::Value::Integer(i) if (1..=len).contains(&i)) {
                continue;
            }
            let key = string_key(&k)?;
            match (key.as_str(), &v) {
                ("style", mlua::Value::Table(t)) => g.style.extend(style_table(t)?),
                ("style", other) => return Err(runtime(format!("'style' must be a table, got {}", other.type_name()))),
                _ => item_prop(&key, &v, &mut g.props)?,
            }
        }
        for child in table.sequence_values::<mlua::Value>() {
            collect(&child?, &mut g.children)?;
        }
        Ok(g)
    }
}

/// Properties from a `style` table, checked against an item's properties.
fn style_table(table: &Table) -> mlua::Result<Props> {
    let mut out = Vec::new();
    for pair in table.pairs::<mlua::Value, mlua::Value>() {
        let (k, v) = pair?;
        item_prop(&string_key(&k)?, &v, &mut out)?;
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(out)
}

#[derive(Clone)]
pub enum Node {
    Widget(Widget),
    Group(Group),
}

/// Adds a widget, a group or a (nested) list of them to `out`.
pub fn collect(value: &mlua::Value, out: &mut Vec<Node>) -> mlua::Result<()> {
    let expected = |got: &str| runtime(format!("expected a widget, group or list, got {got}"));
    match value {
        mlua::Value::UserData(ud) => out.push(node(ud).ok_or_else(|| expected("userdata"))?),
        mlua::Value::Table(t) => {
            let len = t.raw_len() as i64;
            for pair in t.pairs::<mlua::Value, mlua::Value>() {
                let (k, _) = pair?;
                if !matches!(k, mlua::Value::Integer(i) if (1..=len).contains(&i)) {
                    return Err(expected(&format!("a table with key '{}'", k.to_string()?)));
                }
            }
            for child in t.sequence_values::<mlua::Value>() {
                collect(&child?, out)?;
            }
        }
        other => return Err(expected(other.type_name())),
    }
    Ok(())
}

fn node(ud: &AnyUserData) -> Option<Node> {
    if let Ok(w) = ud.borrow::<Widget>() {
        return Some(Node::Widget(w.clone()));
    }
    ud.borrow::<Group>().ok().map(|g| Node::Group(g.clone()))
}

/// The widget argument of `rustybar.extend`, or a partial given as a table.
pub fn widget_arg(value: &mlua::Value, what: &str) -> mlua::Result<Widget> {
    match value {
        mlua::Value::Table(t) => Widget::parse(t),
        mlua::Value::UserData(ud) if ud.is::<Widget>() => Ok(ud.borrow::<Widget>()?.clone()),
        other => Err(runtime(format!("{what} must be a widget or a table, got {}", other.type_name()))),
    }
}

/// The bar's regions, in the order they are built, with the position their items get and
/// whether the layout places them right to left (so they are added in reverse).
const REGIONS: [(&str, Position, bool); 5] = [
    ("left", Position::Left, false),
    ("center", Position::Center, false),
    ("right", Position::Right, true),
    ("notch_left", Position::CenterLeft, true),
    ("notch_right", Position::CenterRight, false),
];

/// What `rustybar.bar` was given, split into its parts.
#[derive(Default)]
pub struct BarSpec {
    pub props: Props,
    pub style: Props,
    pub regions: Vec<(usize, Vec<Node>)>,
}

impl BarSpec {
    pub fn parse(table: &Table) -> mlua::Result<BarSpec> {
        let mut spec = BarSpec::default();
        let mut pairs = table.pairs::<mlua::Value, mlua::Value>().collect::<mlua::Result<Vec<_>>>()?;
        pairs.sort_by_key(|(k, _)| k.to_string().unwrap_or_default());
        for (k, v) in pairs {
            let key = string_key(&k)?;
            if let Some(index) = REGIONS.iter().position(|r| r.0 == key) {
                let mut nodes = Vec::new();
                collect(&v, &mut nodes).map_err(|e| context(&key, e))?;
                spec.regions.push((index, nodes));
                continue;
            }
            match (key.as_str(), &v) {
                ("style", mlua::Value::Table(t)) => spec.style = style_table(t)?,
                ("style", other) => return Err(runtime(format!("'style' must be a table, got {}", other.type_name()))),
                (_, mlua::Value::Table(t)) => flatten(t, &key, &mut spec.props)?,
                _ => spec.props.push((key.clone(), from_lua(&v, &key)?)),
            }
        }
        spec.regions.sort_by_key(|r| r.0);
        Ok(spec)
    }
}

/// A widget with its place in the tree.
struct Leaf {
    path: String,
    name: String,
    position: Position,
    cascade: Props,
    widget: Widget,
}

struct PlannedGroup {
    name: String,
    props: Props,
    members: Vec<String>,
}

#[derive(Default)]
struct Plan {
    leaves: Vec<Leaf>,
    groups: Vec<PlannedGroup>,
}

impl Plan {
    /// Walks `nodes`, returning the names of the items under them in screen order.
    fn walk(&mut self, nodes: &[Node], path: &str, position: &Position, cascade: &Props) -> mlua::Result<Vec<String>> {
        let mut names = Vec::new();
        for (i, node) in nodes.iter().enumerate() {
            let path = format!("{path}[{}]", i + 1);
            match node {
                Node::Widget(w) => {
                    let name = w.name.clone().ok_or_else(|| runtime(format!("{path}: widget has no name")))?;
                    if w.update.is_empty() && (w.every.is_some() || !w.update_on.is_empty()) {
                        return Err(runtime(format!("{path} \"{name}\": 'every' and 'update_on' need an 'update'")));
                    }
                    names.push(name.clone());
                    let leaf =
                        Leaf { path, name, position: position.clone(), cascade: cascade.clone(), widget: w.clone() };
                    self.leaves.push(leaf);
                }
                Node::Group(g) => {
                    let index = self.groups.len();
                    let name = format!("group.{}", index + 1);
                    let props = g.props.clone();
                    self.groups.push(PlannedGroup { name, props, members: Vec::new() });
                    let inner = [cascade.clone(), g.style.clone()].concat();
                    let members = self.walk(&g.children, &path, position, &inner)?;
                    self.groups[index].members = members.clone();
                    names.extend(members);
                }
            }
        }
        Ok(names)
    }
}

/// Creates the items of a parsed `rustybar.bar`, then runs `setup` and the first `update`s.
pub fn build(lua: &Lua, world: &Shared, spec: BarSpec) -> mlua::Result<()> {
    {
        let mut w = world.borrow_mut();
        for (path, value) in &spec.props {
            w.set_prop(&Target::Bar, path, value).map_err(lua_err)?;
        }
    }

    let mut plan = Plan::default();
    let mut regions = Vec::new();
    for (index, nodes) in &spec.regions {
        let (region, position, reversed) = &REGIONS[*index];
        let first = plan.leaves.len();
        plan.walk(nodes, region, position, &spec.style)?;
        regions.push((first..plan.leaves.len(), *reversed));
    }

    // Groups first: outer groups come before inner ones, so they are drawn behind them.
    // Only `rustybar.bar` creates items and it runs once, so the model is empty here.
    for g in &plan.groups {
        let mut w = world.borrow_mut();
        w.add_item(&g.name, ItemKind::Group { members: g.members.clone() }).expect("group names are unique");
        let target = Target::Item(g.name.clone());
        for (path, value) in &g.props {
            w.set_prop(&target, path, value).expect("properties are checked when parsed");
        }
    }

    let mut order: Vec<usize> = Vec::new();
    for (range, reversed) in regions {
        if reversed {
            order.extend(range.rev());
        } else {
            order.extend(range);
        }
    }
    for &i in &order {
        let leaf = &plan.leaves[i];
        let mut w = world.borrow_mut();
        w.add_item(&leaf.name, ItemKind::Item).map_err(|e| runtime(format!("{} \"{}\": {e}", leaf.path, leaf.name)))?;
        let target = Target::Item(leaf.name.clone());
        w.model.items.last_mut().expect("the item just added").style.position = leaf.position.clone();
        for (path, value) in leaf.cascade.iter().chain(&leaf.widget.props) {
            w.set_prop(&target, path, value).expect("properties are checked when parsed");
        }
    }

    // Behaviour, in screen order, once every item exists.
    let mut updates = Vec::new();
    for leaf in &plan.leaves {
        let handle = ItemHandle { name: leaf.name.clone(), world: world.clone() };
        let w = &leaf.widget;
        let mut subs = Vec::new();
        for (event, f) in &w.on {
            subs.push((event.clone(), bind(lua, &handle, vec![f.clone()], "")?));
        }
        if !w.update.is_empty() {
            let update = bind(lua, &handle, w.update.clone(), "every")?;
            subs.extend(w.update_on.iter().map(|e| (e.clone(), update.clone())));
            if let Some(seconds) = w.every {
                let mut world = world.borrow_mut();
                let now = world.now;
                world.timers.add(now, seconds, true, update.clone());
            }
            updates.push((leaf, update));
        }
        let mut world = world.borrow_mut();
        for (event, func) in subs {
            world.subscriptions.push(Subscription { event, item: Some(leaf.name.clone()), func });
        }
    }
    for leaf in &plan.leaves {
        let handle = ItemHandle { name: leaf.name.clone(), world: world.clone() };
        for f in &leaf.widget.setup {
            f.call::<()>(handle.clone()).map_err(|e| context(&format!("{} \"{}\": setup", leaf.path, leaf.name), e))?;
        }
    }
    for (leaf, update) in updates {
        let env = lua.create_table()?;
        env.set("event", "init")?;
        update.call::<()>(env).map_err(|e| context(&format!("{} \"{}\": update", leaf.path, leaf.name), e))?;
    }
    Ok(())
}

/// A Lua function calling each of `funcs` with the item's handle and the event environment.
/// Called without an environment (by a timer), it gets `{ event = <timer_event> }`.
fn bind(lua: &Lua, handle: &ItemHandle, funcs: Vec<Function>, timer_event: &'static str) -> mlua::Result<Function> {
    let handle = handle.clone();
    lua.create_function(move |lua, env: Option<Table>| {
        let env = match env {
            Some(t) => t,
            None => {
                let t = lua.create_table()?;
                t.set("event", timer_event)?;
                t
            }
        };
        for f in &funcs {
            f.call::<()>((handle.clone(), env.clone()))?;
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use crate::lua::Runtime;
    use crate::model::{ItemKind, Target};
    use crate::style::Position;
    use crate::value::{Color, Value};

    fn rt() -> Runtime {
        Runtime::new(None).unwrap()
    }

    fn err(src: &str) -> String {
        rt().exec(src, "t").unwrap_err().to_string()
    }

    fn names(rt: &Runtime) -> Vec<String> {
        rt.world.borrow().model.items.iter().map(|i| i.name.clone()).collect()
    }

    fn seen(rt: &Runtime) -> Vec<String> {
        rt.lua.globals().get("seen").unwrap()
    }

    #[test]
    fn regions_read_left_to_right() {
        let rt = rt();
        rt.exec(
            r#"
            local rb = require("rustybar")
            local w = function(name) return rb.widget { name = name } end
            rb.bar {
                left = { w("l1"), { w("l2"), { w("l3") } } },
                center = { w("c1") },
                right = { w("r1"), w("r2") },
                notch_left = { w("q1"), w("q2") },
                notch_right = { w("e1") },
            }
            "#,
            "t",
        )
        .unwrap();
        // Right-to-left regions are added in reverse, so `r2` (rightmost) is placed first.
        assert_eq!(names(&rt), ["l1", "l2", "l3", "c1", "r2", "r1", "q2", "q1", "e1"]);
        let w = rt.world.borrow();
        let pos = |n: &str| w.model.item(n).unwrap().style.position.clone();
        assert_eq!(
            [pos("l1"), pos("c1"), pos("r1"), pos("q1"), pos("e1")],
            [Position::Left, Position::Center, Position::Right, Position::CenterLeft, Position::CenterRight]
        );
    }

    #[test]
    fn styles_cascade_and_groups_become_items() {
        let rt = rt();
        rt.exec(
            r#"
            local rb = require("rustybar")
            rb.bar {
                height = 30,
                font = { },
                style = { padding_left = 1, label = { color = 0xff000001 } },
                right = {
                    rb.group {
                        background = { color = 0xff0000aa },
                        style = { padding_left = 2, icon = { string = "g" } },
                        rb.widget { name = "a", padding_left = 3 },
                        rb.group { style = { label = { color = 0xff000002 } }, rb.widget { name = "b" } },
                    },
                    rb.widget { name = "c" },
                    rb.group { },
                },
            }
            "#,
            "t",
        )
        .unwrap();
        let w = rt.world.borrow();
        let item = |n: &str| w.model.item(n).unwrap();
        // Bar style, then groups outside-in, then the widget's own properties.
        assert_eq!(item("a").style.padding_left, 3.0);
        assert_eq!(item("b").style.padding_left, 2.0);
        assert_eq!(item("c").style.padding_left, 1.0);
        assert_eq!(item("b").style.icon.string, "g");
        assert_eq!(item("a").style.label.color, Color(0xff000001));
        assert_eq!(item("b").style.label.color, Color(0xff000002));
        assert_eq!(item("c").style.icon.string, "");
        // A group's own look is not cascaded.
        assert!(!item("a").style.background.drawing);
        assert_eq!(item("group.1").style.background.color, Color(0xff0000aa));
        assert_eq!(item("group.1").kind, ItemKind::Group { members: vec!["a".into(), "b".into()] });
        assert_eq!(item("group.2").kind, ItemKind::Group { members: vec!["b".into()] });
        assert_eq!(item("group.3").kind, ItemKind::Group { members: vec![] });
        // Outer groups come first so they are drawn behind inner ones.
        assert_eq!(
            w.model.items.iter().map(|i| i.name.as_str()).collect::<Vec<_>>()[..3],
            ["group.1", "group.2", "group.3"]
        );
        assert_eq!(w.model.bar.height, 30.0);
    }

    #[test]
    fn behaviour_is_wired_with_self() {
        let rt = rt();
        rt.world.borrow_mut().now = 10.0;
        rt.exec(
            r#"
            local rb = require("rustybar")
            seen = {}
            local function log(tag) return function(self, env) table.insert(seen, tag .. ":" .. self.name .. ":" .. env.event) end end
            rb.bar { left = { rb.widget {
                name = "a",
                update = log("update"),
                every = 5,
                update_on = "ping",
                on = { pong = log("on") },
                setup = function(self) table.insert(seen, "setup:" .. self.name) end,
            }, rb.widget { name = "b", every = 0.5, update = log("b") } } }
            "#,
            "t",
        )
        .unwrap();
        assert_eq!(seen(&rt), ["setup:a", "update:a:init", "b:b:init"]);
        let none = |_: Option<&str>| Vec::new();
        rt.dispatch("ping", None, &none);
        rt.dispatch("pong", None, &none);
        let due = rt.world.borrow_mut().timers.due(15.0);
        for f in &due {
            rt.call(f, ());
        }
        assert_eq!(&seen(&rt)[3..], ["update:a:ping", "on:a:pong", "b:b:every", "update:a:every"]);
    }

    #[test]
    fn extend_layers_and_chains() {
        let rt = rt();
        rt.exec(
            r#"
            local rb = require("rustybar")
            seen = {}
            local base = rb.widget {
                name = "base", width = 10, every = 5, label = { string = "x" },
                update = function() table.insert(seen, "base") end,
                on = { go = function() table.insert(seen, "base go") end },
            }
            assert(base.name == "base")
            local hover = rb.widget { on = { go = function() table.insert(seen, "hover go") end } }
            local w = rb.extend(rb.extend(base, { name = "w", width = 20, every = 7, update = function() table.insert(seen, "extra") end }), hover)
            assert(base.name == "base" and w.name == "w")
            rb.bar { left = { w, rb.extend(base, {}) } }
            "#,
            "t",
        )
        .unwrap();
        assert_eq!(seen(&rt), ["base", "extra", "base"]);
        rt.dispatch("go", Some("w"), &|_| Vec::new());
        assert_eq!(&seen(&rt)[3..], ["base go", "hover go"]);
        let mut w = rt.world.borrow_mut();
        assert_eq!(w.model.get(&Target::Item("w".into()), "width").unwrap(), Value::from(20.0));
        assert_eq!(w.model.get(&Target::Item("base".into()), "width").unwrap(), Value::from(10.0));
        assert_eq!(w.timers.next_deadline(), Some(5.0));
    }

    #[test]
    fn widget_errors() {
        for (src, expected) in [
            ("{ name = 1 }", "'name' must be a string, got integer"),
            ("{ update = 1 }", "'update' must be a function, got integer"),
            ("{ setup = 'x' }", "'setup' must be a function, got string"),
            ("{ every = 0 }", "'every' must be a positive number"),
            ("{ every = -1.5 }", "'every' must be a positive number"),
            ("{ every = 'x' }", "'every' must be a positive number"),
            ("{ update_on = 1 }", "expected event name(s)"),
            ("{ on = 1 }", "'on' must be a table of event handlers, got integer"),
            ("{ on = { [1] = print } }", "event names in 'on' must be strings"),
            ("{ on = { x = 1 } }", "'on.x' must be a function, got integer"),
            ("{ style = {} }", "'style' is only allowed on rustybar.bar and rustybar.group"),
            ("{ nope = 1 }", "unknown property 'nope'"),
            ("{ width = 'wide' }", "invalid value for 'width'"),
            ("{ position = 'left' }", "'position' is decided by"),
            ("{ popup = { drawing = true } }", "'popup.drawing': popups are not supported"),
            ("{ label = { [1] = 2 } }", "property names must be strings, got integer"),
            ("{ [1] = 2 }", "property names must be strings, got integer"),
        ] {
            let e = err(&format!("rustybar.widget {src}"));
            assert!(e.contains(expected), "{src}: {e}");
        }
        assert!(err("rustybar.extend(1, {})").contains("the first argument must be a widget or a table, got integer"));
        let e = err("rustybar.extend({}, rustybar.group {})");
        assert!(e.contains("the second argument must be a widget or a table, got userdata"), "{e}");
    }

    #[test]
    fn group_and_bar_errors() {
        for (src, expected) in [
            ("rustybar.group { style = 1 }", "'style' must be a table, got integer"),
            ("rustybar.group { style = { nope = 1 } }", "unknown property 'nope'"),
            ("rustybar.group { 1 }", "expected a widget, group or list, got integer"),
            ("rustybar.group { [5] = 1 }", "property names must be strings, got integer"),
            ("rustybar.group { { a = 1 } }", "expected a widget, group or list, got a table with key 'a'"),
            ("rustybar.group { print }", "got function"),
            ("rustybar.bar { style = 1 }", "'style' must be a table, got integer"),
            ("rustybar.bar { nope = 1 }", "unknown property 'nope'"),
            ("rustybar.bar { [1] = 1 }", "property names must be strings"),
            ("rustybar.bar { right = 'x' }", "right: expected a widget, group or list, got string"),
            ("rustybar.bar { left = { rustybar.widget {} } }", "left[1]: widget has no name"),
            (
                "rustybar.bar { left = { rustybar.group { rustybar.widget { name = 'x', every = 1 } } } }",
                "left[1][1] \"x\": 'every' and 'update_on' need an 'update'",
            ),
            (
                "rustybar.bar { left = { rustybar.widget { name = 'x', update_on = 'y' } } }",
                "'every' and 'update_on' need an 'update'",
            ),
            (
                "rustybar.bar { left = { rustybar.widget { name = 'x' } }, right = { rustybar.widget { name = 'y' }, rustybar.widget { name = 'x' } } }",
                "right[2] \"x\": item 'x' already exists",
            ),
            (
                "rustybar.bar { left = { rustybar.widget { name = 'x', setup = function() error('boom') end } } }",
                "left[1] \"x\": setup: ",
            ),
            (
                "rustybar.bar { left = { rustybar.widget { name = 'x', update = function() error('boom') end } } }",
                "left[1] \"x\": update: ",
            ),
        ] {
            let e = err(src);
            assert!(e.contains(expected), "{src}: {e}");
        }
    }

    #[test]
    fn foreign_userdata_is_rejected() {
        let rt = rt();
        rt.exec("rustybar.bar { left = { rustybar.widget { name = 'a', setup = function(self) h = self end } } }", "t")
            .unwrap();
        let e = rt.exec("rustybar.group { h }", "t").unwrap_err().to_string();
        assert!(e.contains("expected a widget, group or list, got userdata"), "{e}");
    }
}
