//! The declarative half of the Lua API: `oxybar.widget`, `oxybar.map_view`, `oxybar.group` and
//! `oxybar.bar`, which places a tree of widgets and groups on the bar.
//!
//! A widget is an inert description. Nothing exists until `oxybar.bar` places it: then it gets
//! an item in the model and its state, and its `view` decides what is shown.
//!
//! Style inherits as in CSS: a box gets `font` and `color` from the box around it unless its own
//! `style` sets them, and every other property starts from its default. What a widget's view
//! returns is applied on top of the widget's own `style`.

use mlua::{AnyUserData, Function, Lua, Table, UserData, UserDataFields};

use super::tasks::{self, Instance, TICK, Timer};
use super::view::{Props, apply, entries, style_props, unknown_key};
use super::{Shared, flatten, from_lua, runtime};
use crate::model::{self, Item};
use crate::style::{Bar, BarStyle, DisplaySel, Font, GroupStyle, Position, WidgetStyle};
use crate::value::{Color, Leaf, Prop, PropError, Value};

/// Prefixes an error with where in the tree it happened.
fn context(at: &str, e: mlua::Error) -> mlua::Error {
    runtime(format!("{at}: {}", e.to_string().trim_start_matches("runtime error: ")))
}

fn prop_err(e: PropError) -> mlua::Error {
    runtime(e.to_string())
}

fn function(key: &str, value: &mlua::Value) -> mlua::Result<Function> {
    match value {
        mlua::Value::Function(f) => Ok(f.clone()),
        other => Err(runtime(format!("'{key}' must be a function, got {}", other.type_name()))),
    }
}

/// Keys that widgets had before `view`, and what to do instead.
const REMOVED: [(&str, &str); 7] = [
    ("icon", "return an oxybar.text from 'view'"),
    ("label", "return an oxybar.text from 'view'"),
    ("drawing", "return nil from 'view' to hide the widget"),
    ("update", "return the new state from handlers in 'on'"),
    ("update_on", "add a handler for each event to 'on'"),
    ("setup", "make 'state' a function"),
    ("position", "a widget's place in oxybar.bar decides its position"),
];

/// A widget before it is placed.
#[derive(Clone)]
pub struct Widget {
    name: String,
    /// The part of its look that never changes.
    style: Props,
    state: mlua::Value,
    view: Function,
    maps: Vec<Function>,
    on: Vec<(String, Function)>,
    every: Option<f64>,
    space: u32,
    display: DisplaySel,
}

impl UserData for Widget {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_field_method_get("name", |_, this| Ok(this.name.clone()));
    }
}

impl Widget {
    pub fn parse(table: &Table) -> mlua::Result<Widget> {
        let (named, positional) = entries(table)?;
        if !positional.is_empty() {
            return Err(runtime("a widget's content goes in the table that 'view' returns"));
        }
        let (mut name, mut view, mut state) = (None, None, mlua::Value::Nil);
        let mut style = Props::new();
        let (mut on, mut every, mut space, mut display) = (Vec::new(), None, 0, DisplaySel::All);
        for (key, value) in named {
            match key.as_str() {
                "name" => match &value {
                    mlua::Value::String(s) => name = Some(s.to_str()?.to_owned()),
                    other => return Err(runtime(format!("'name' must be a string, got {}", other.type_name()))),
                },
                "state" => state = value,
                "view" => view = Some(function("view", &value)?),
                "every" => match from_lua(&value, &key) {
                    Ok(Value::Number(n)) if n > 0.0 => every = Some(n),
                    _ => return Err(runtime("'every' must be a positive number of seconds")),
                },
                "on" => {
                    let mlua::Value::Table(t) = &value else {
                        let got = value.type_name();
                        return Err(runtime(format!("'on' must be a table of event handlers, got {got}")));
                    };
                    let (handlers, unnamed) = entries(t)?;
                    if !unnamed.is_empty() {
                        return Err(runtime("event names in 'on' must be strings"));
                    }
                    for (event, f) in handlers {
                        let f = function(&format!("on.{event}"), &f)?;
                        on.push((event, f));
                    }
                }
                "style" => style = style_props(&key, &value, &mut WidgetStyle::default())?,
                "space" => {
                    let value = from_lua(&value, &key)?;
                    space = f64::from_value(&["space"], &value).map_err(prop_err)? as u32;
                }
                "display" => {
                    let value = from_lua(&value, &key)?;
                    display = DisplaySel::from_value(&["display"], &value).map_err(prop_err)?;
                }
                _ => {
                    if let Some((_, instead)) = REMOVED.iter().find(|(k, _)| *k == key) {
                        return Err(runtime(format!("widgets no longer have '{key}': {instead}")));
                    }
                    return Err(unknown_key(&key, &value, &mut WidgetStyle::default(), "the widget's 'style'"));
                }
            }
        }
        let name = name.ok_or_else(|| runtime("a widget needs a 'name'"))?;
        let view = view.ok_or_else(|| runtime(format!("widget \"{name}\" needs a 'view'")))?;
        if every.is_some() && !on.iter().any(|(event, _)| event == TICK) {
            return Err(runtime(format!("widget \"{name}\" has 'every' but no 'tick' handler in 'on'")));
        }
        Ok(Widget { name, style, state, view, maps: Vec::new(), on, every, space, display })
    }

    /// The widget with `f` changing what its view returns.
    pub fn map_view(value: &mlua::Value, f: Function) -> mlua::Result<Widget> {
        let widget = value.as_userdata().and_then(|ud| ud.borrow::<Widget>().ok().map(|w| w.clone()));
        let expected = || runtime(format!("oxybar.map_view needs a widget, got {}", value.type_name()));
        let mut widget = widget.ok_or_else(expected)?;
        widget.maps.push(f);
        Ok(widget)
    }
}

/// A box around its children, which inherit its font and colour.
#[derive(Clone)]
pub struct Group {
    style: Props,
    children: Vec<Node>,
}

impl UserData for Group {}

impl Group {
    pub fn parse(table: &Table) -> mlua::Result<Group> {
        let mut g = Group { style: Props::new(), children: Vec::new() };
        let (named, positional) = entries(table)?;
        for (key, value) in named {
            match key.as_str() {
                "style" => g.style = style_props(&key, &value, &mut GroupStyle::default())?,
                _ => return Err(unknown_key(&key, &value, &mut GroupStyle::default(), "the group's 'style'")),
            }
        }
        for child in &positional {
            collect(child, &mut g.children)?;
        }
        Ok(g)
    }
}

#[derive(Clone)]
pub enum Node {
    Widget(Widget),
    Group(Group),
}

/// Adds a widget, a group or a (nested) list of them to `out`.
fn collect(value: &mlua::Value, out: &mut Vec<Node>) -> mlua::Result<()> {
    let expected = |got: &str| runtime(format!("expected a widget, group or list, got {got}"));
    match value {
        mlua::Value::UserData(ud) => out.push(node(ud).ok_or_else(|| expected("userdata"))?),
        mlua::Value::Table(t) => {
            let (named, positional) = entries(t)?;
            if let Some((key, _)) = named.first() {
                return Err(expected(&format!("a table with key '{key}'")));
            }
            for child in &positional {
                collect(child, out)?;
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

/// The bar's regions, with the position their items get.
pub const REGIONS: [(&str, Position); 5] = [
    ("left", Position::Left),
    ("center", Position::Center),
    ("right", Position::Right),
    ("notch_left", Position::CenterLeft),
    ("notch_right", Position::CenterRight),
];

/// What `oxybar.bar` was given, split into its parts.
pub struct BarSpec {
    bar: Bar,
    regions: Vec<(usize, Vec<Node>)>,
}

impl BarSpec {
    pub fn parse(table: &Table) -> mlua::Result<BarSpec> {
        let mut spec = BarSpec { bar: Bar::default(), regions: Vec::new() };
        let (named, positional) = entries(table)?;
        if !positional.is_empty() {
            return Err(runtime("widgets go in one of the bar's regions, such as 'left'"));
        }
        for (key, value) in named {
            if let Some(index) = REGIONS.iter().position(|r| r.0 == key) {
                let mut nodes = Vec::new();
                collect(&value, &mut nodes).map_err(|e| context(&key, e))?;
                spec.regions.push((index, nodes));
                continue;
            }
            match key.as_str() {
                "style" => {
                    style_props(&key, &value, &mut spec.bar.style)?;
                }
                _ => {
                    let mut props = Props::new();
                    match &value {
                        mlua::Value::Table(t) => flatten(t, &key, &mut props)?,
                        v => props.push((key.clone(), from_lua(v, &key)?)),
                    }
                    for (path, prop) in &props {
                        spec.bar.set(path, prop).map_err(|e| match e {
                            PropError::UnknownProperty(_) => {
                                unknown_key(&key, &value, &mut BarStyle::default(), "the bar's 'style'")
                            }
                            e => prop_err(e),
                        })?;
                    }
                }
            }
        }
        spec.regions.sort_by_key(|r| r.0);
        Ok(spec)
    }
}

/// A widget with its place in the tree.
struct Placed {
    path: String,
    position: Position,
    /// The groups around it, from the outside in.
    groups: Vec<usize>,
    base: WidgetStyle,
    widget: Widget,
}

#[derive(Default)]
struct Plan {
    leaves: Vec<Placed>,
    groups: Vec<model::Group>,
}

impl Plan {
    /// Walks `nodes`, which are inside `groups` and inherit `font` and `color`.
    fn walk(&mut self, nodes: &[Node], path: &str, position: &Position, groups: &[usize], font: &Font, color: Color) {
        for (i, node) in nodes.iter().enumerate() {
            let path = format!("{path}[{}]", i + 1);
            match node {
                Node::Widget(w) => {
                    let (position, widget) = (position.clone(), w.clone());
                    let mut base = WidgetStyle::inherit(font, color);
                    apply(&mut base, &w.style);
                    self.leaves.push(Placed { path, position, groups: groups.to_vec(), base, widget });
                }
                Node::Group(g) => {
                    let mut style = GroupStyle::inherit(font, color);
                    apply(&mut style, &g.style);
                    let (font, color) = (style.font.clone(), style.color);
                    let index = self.groups.len();
                    self.groups.push(model::Group { name: format!("group.{}", index + 1), style });
                    let groups = [groups, &[index]].concat();
                    self.walk(&g.children, &path, position, &groups, &font, color);
                }
            }
        }
    }
}

/// Places the widgets of a parsed `oxybar.bar`, and shows those that have a state already.
pub fn build(lua: &Lua, world: &Shared, spec: BarSpec) -> mlua::Result<()> {
    let style = &spec.bar.style;
    let mut plan = Plan::default();
    for (index, nodes) in &spec.regions {
        let (region, position) = &REGIONS[*index];
        plan.walk(nodes, region, position, &[], &style.font, style.color);
    }

    {
        let mut w = world.borrow_mut();
        w.dirty = true;
        w.model.bar = spec.bar;
        w.model.groups = plan.groups;
        for leaf in &plan.leaves {
            let Widget { name, display, .. } = &leaf.widget;
            let (position, groups) = (leaf.position.clone(), leaf.groups.clone());
            let item = Item { name: name.clone(), position, display: *display, groups, ..Item::default() };
            w.model.add(item).map_err(|e| runtime(format!("{} \"{name}\": {e}", leaf.path)))?;
        }
    }

    for (index, Placed { path, base, widget, .. }) in plan.leaves.into_iter().enumerate() {
        let Widget { name, state, view, maps, on, every, space, .. } = widget;
        let at = format!("{path} \"{name}\": view");
        let instance = Instance::new(name, base, view, maps, on, state, space);
        let ready = instance.is_ready();
        {
            let mut w = world.borrow_mut();
            w.widgets.push(instance);
            let now = w.now;
            if let Some(seconds) = every {
                w.timers.add(now, seconds, true, Timer::Tick(index));
            }
        }
        if ready {
            tasks::render(lua, world, index).map_err(|e| context(&at, e))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::lua::Runtime;
    use crate::style::{DisplaySel, GroupStyle, Position, WidgetStyle};
    use crate::value::Color;
    use crate::view::View;

    /// `w(name, style)` makes a widget that shows its name.
    const HELPERS: &str = r#"
        rb = require("oxybar")
        w = function(name, style) return rb.widget { name = name, view = function() return { style = style, name } end } end
    "#;

    fn rt(src: &str) -> Runtime {
        let rt = Runtime::new(None).unwrap();
        rt.exec(HELPERS, "helpers").unwrap();
        rt.exec(src, "t").unwrap();
        rt
    }

    fn err(src: &str) -> String {
        let rt = rt("");
        rt.exec(src, "t").unwrap_err().to_string()
    }

    fn view(rt: &Runtime, name: &str) -> View {
        rt.world.borrow().model.item(name).unwrap().view.clone().unwrap()
    }

    #[test]
    fn regions_read_left_to_right() {
        let rt = rt(r#"rb.bar {
            left = { w("l1"), { w("l2"), { w("l3"), false } } },
            center = { w("c1") },
            right = { w("r1"), w("r2") },
            notch_left = { w("q1"), w("q2") },
            notch_right = { w("e1") },
        }"#);
        let world = rt.world.borrow();
        let names: Vec<_> = world.model.items.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names, ["l1", "l2", "l3", "c1", "r1", "r2", "q1", "q2", "e1"]);
        let pos = |n: &str| world.model.item(n).unwrap().position.clone();
        assert_eq!(
            [pos("l1"), pos("c1"), pos("r1"), pos("q1"), pos("e1")],
            [Position::Left, Position::Center, Position::Right, Position::CenterLeft, Position::CenterRight]
        );
    }

    #[test]
    fn only_font_and_color_are_inherited() {
        let rt = rt(r#"rb.bar {
            position = "bottom",
            style = {
                height = 30, gap = 1, margin = 1, padding = 1, y_offset = 1,
                font = "Menlo", color = 0xff000001, background = { color = 0xff0000bb },
            },
            right = {
                rb.group {
                    style = { height = 20, margin = 2, background = { color = 0xff0000aa }, font = "::20", gap = 5 },
                    w("a", { gap = 3 }),
                    rb.group { style = { color = 0xff000002 }, w("b") },
                },
                w("c"),
                rb.group {},
            },
        }"#);
        let (a, b, c) = (view(&rt, "a"), view(&rt, "b"), view(&rt, "c"));
        let colors = [&a, &b, &c].map(|v| v.content[0].style.color);
        assert_eq!(colors, [Color(0xff000001), Color(0xff000002), Color(0xff000001)]);
        let fonts = [&a, &b, &c].map(|v| (v.content[0].style.font.family.clone(), v.content[0].style.font.size));
        assert_eq!(fonts, [20.0, 20.0, 14.0].map(|size| ("Menlo".to_owned(), size)));
        // Everything else is the box's own, also between groups.
        let own = |v: &View| WidgetStyle::inherit(&v.style.font, v.style.color);
        assert_eq!(a.style, WidgetStyle { gap: 3.0, ..own(&a) });
        assert_eq!([&b.style, &c.style], [&own(&b), &own(&c)]);

        let world = rt.world.borrow();
        let groups = ["a", "b", "c"].map(|n| world.model.item(n).unwrap().groups.clone());
        assert_eq!(groups, [vec![0], vec![0, 1], vec![]]);
        let names: Vec<_> = world.model.groups.iter().map(|g| g.name.as_str()).collect();
        assert_eq!(names, ["group.1", "group.2", "group.3"]);
        let style = &world.model.groups[0].style;
        assert_eq!((style.background.color, style.gap), (Color(0xff0000aa), 5.0));
        let inner = &world.model.groups[1].style;
        assert_eq!(inner, &GroupStyle::inherit(&style.font, Color(0xff000002)));
        assert_eq!(world.model.bar.style.height, 30.0);
        assert_eq!(world.model.bar.position, crate::style::BarPosition::Bottom);
        assert!(world.dirty);
    }

    #[test]
    fn a_view_adds_to_the_widgets_own_style() {
        let rt = rt(r#"rb.bar {
            left = { rb.widget {
                name = "a",
                style = { gap = 2, margin = 2, y_offset = 1, color = 0xff000001 },
                view = function() return { style = { gap = 3 }, "x" } end,
            } },
        }"#);
        let a = view(&rt, "a");
        assert_eq!((a.style.y_offset, a.style.margin.left, a.style.gap), (1.0, 2.0, 3.0));
        assert_eq!(a.content[0].style.color, Color(0xff000001));
    }

    #[test]
    fn widget_settings() {
        let rt = rt(r#"
            local clock = rb.widget {
                name = "clock", every = 5, space = 3, display = "main",
                state = function() return 1 end,
                on = { tick = print },
                view = function(state, ctx) return { state, tostring(ctx.selected) } end,
            }
            assert(clock.name == "clock")
            rb.bar { left = { clock, w("a") } }
        "#);
        let world = rt.world.borrow();
        let item = world.model.item("clock").unwrap();
        assert_eq!(item.display, DisplaySel::Main);
        assert!(item.view.is_none(), "hidden until its state function has run");
        assert_eq!(world.timers.next_deadline(), Some(5.0));
        drop(world);
        rt.start();
        let clock = view(&rt, "clock").content;
        assert_eq!(clock.iter().map(|t| t.string.as_str()).collect::<Vec<_>>(), ["1", "false"]);
    }

    #[test]
    fn widget_errors() {
        for (src, expected) in [
            ("{ name = 1 }", "'name' must be a string, got integer"),
            ("{ view = print }", "a widget needs a 'name'"),
            ("{ name = 'a' }", "widget \"a\" needs a 'view'"),
            ("{ view = 1 }", "'view' must be a function, got integer"),
            ("{ every = 0 }", "'every' must be a positive number"),
            ("{ every = -1.5 }", "'every' must be a positive number"),
            ("{ every = 'x' }", "'every' must be a positive number"),
            ("{ name = 'a', view = print, every = 1 }", "widget \"a\" has 'every' but no 'tick' handler in 'on'"),
            ("{ on = 1 }", "'on' must be a table of event handlers, got integer"),
            ("{ on = { print } }", "event names in 'on' must be strings"),
            ("{ on = { x = 1 } }", "'on.x' must be a function, got integer"),
            ("{ space = 'x' }", "invalid value for 'space': expected number, got string"),
            ("{ space = {} }", "'space': unsupported value of type table"),
            ("{ display = 'x' }", "invalid value for 'display'"),
            ("{ display = {} }", "'display': unsupported value of type table"),
            ("{ nope = 1 }", "unknown property 'nope'"),
            ("{ gap = 1 }", "'gap' belongs in the widget's 'style'"),
            ("{ style = 1 }", "'style' must be a table, got integer"),
            ("{ style = { nope = 1 } }", "style: unknown property 'nope'"),
            ("{ 'text' }", "a widget's content goes in the table that 'view' returns"),
            ("{ icon = {} }", "widgets no longer have 'icon': return an oxybar.text from 'view'"),
            ("{ setup = print }", "widgets no longer have 'setup': make 'state' a function"),
            ("{ [true] = 2 }", "property names must be strings, got boolean"),
        ] {
            let e = err(&format!("oxybar.widget {src}"));
            assert!(e.contains(expected), "{src}: {e}");
        }
        for (arg, got) in [("1", "integer"), ("rb.group {}", "userdata")] {
            let e = err(&format!("rb.map_view({arg}, print)"));
            assert!(e.contains(&format!("oxybar.map_view needs a widget, got {got}")), "{e}");
        }
    }

    #[test]
    fn group_and_bar_errors() {
        for (src, expected) in [
            ("rb.group { style = 1 }", "'style' must be a table, got integer"),
            ("rb.group { style = { nope = 1 } }", "style: unknown property 'nope'"),
            ("rb.group { background = { color = 0xff000001 } }", "'background' belongs in the group's 'style'"),
            ("rb.group { 1 }", "expected a widget, group or list, got integer"),
            ("rb.group { { a = 1 } }", "expected a widget, group or list, got a table with key 'a'"),
            ("rb.group { print }", "got function"),
            ("rb.group { rb.text('x') }", "expected a widget, group or list, got userdata"),
            ("rb.bar { style = 1 }", "'style' must be a table, got integer"),
            ("rb.bar { nope = 1 }", "unknown property 'nope'"),
            ("rb.bar { nope = print }", "'nope': unsupported value of type function"),
            ("rb.bar { nope = { a = print } }", "'nope.a': unsupported value of type function"),
            ("rb.bar { sticky = 1 }", "invalid value for 'sticky': expected boolean, got number"),
            ("rb.bar { height = 1 }", "'height' belongs in the bar's 'style'"),
            ("rb.bar { padding = { left = 1 } }", "'padding' belongs in the bar's 'style'"),
            ("rb.bar { w('a') }", "widgets go in one of the bar's regions"),
            ("rb.bar { right = 'x' }", "right: expected a widget, group or list, got string"),
            (
                "rb.bar { left = { w('x') }, right = { w('y'), w('x') } }",
                "right[2] \"x\": there is already a widget named 'x'",
            ),
            (
                "rb.bar { left = { rb.group { rb.widget { name = 'x', view = function() error('boom') end } } } }",
                "left[1][1] \"x\": view: ",
            ),
            ("rb.bar { left = { w('x', { nope = 1 }) } }", "left[1] \"x\": view: style: unknown property 'nope'"),
        ] {
            let e = err(src);
            assert!(e.contains(expected), "{src}: {e}");
        }
    }
}
