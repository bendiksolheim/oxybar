//! Turns what Lua describes as looks into plain data: `style` tables, `oxybar.text`,
//! `oxybar.container` and the table a widget's `view` returns.

use mlua::{Function, Table, UserData};

use super::{flatten, from_lua, runtime};
use crate::event::MouseKind;
use crate::style::{TextStyle, WidgetStyle};
use crate::value::{Leaf, Prop, Value};
use crate::view::{Container, Content, Id, Text, View};

/// Property paths and values, in the order they are applied.
pub type Props = Vec<(String, Value)>;

/// Sets properties that have already been checked.
pub fn apply(style: &mut dyn Prop, props: &Props) {
    for (path, value) in props {
        style.set(path, value).expect("properties are checked when parsed");
    }
}

/// Reads the table under `key`, checking its properties against `scratch`.
pub fn style_props(key: &str, value: &mlua::Value, scratch: &mut dyn Prop) -> mlua::Result<Props> {
    let mlua::Value::Table(table) = value else {
        return Err(runtime(format!("'{key}' must be a table, got {}", value.type_name())));
    };
    let mut props = Props::new();
    flatten(table, "", &mut props)?;
    for (path, value) in &props {
        scratch.set(path, value).map_err(|e| runtime(format!("{key}: {e}")))?;
    }
    Ok(props)
}

/// The error for a key that is not a setting, with a hint if it is a style property.
pub fn unknown_key(key: &str, value: &mlua::Value, style: &mut dyn Prop, place: &str) -> mlua::Error {
    let mut props = Props::new();
    let read = match value {
        mlua::Value::Table(t) => flatten(t, key, &mut props),
        v => from_lua(v, key).map(|v| props.push((key.to_owned(), v))),
    };
    if read.is_ok() && !props.is_empty() && props.iter().all(|(path, value)| style.set(path, value).is_ok()) {
        return runtime(format!("'{key}' belongs in {place}"));
    }
    runtime(format!("unknown property '{key}'"))
}

/// A table's string keys in order, and its positional values without `nil` or `false`, so
/// `condition and oxybar.text(...)` can be used for optional content.
pub type Entries = (Vec<(String, mlua::Value)>, Vec<mlua::Value>);

pub fn entries(table: &Table) -> mlua::Result<Entries> {
    let (mut named, mut positional) = (Vec::new(), Vec::new());
    for pair in table.pairs::<mlua::Value, mlua::Value>() {
        match pair? {
            (mlua::Value::String(k), v) => named.push((k.to_str()?.to_owned(), v)),
            (mlua::Value::Integer(_), mlua::Value::Boolean(false)) => {}
            (mlua::Value::Integer(i), v) if i > 0 => positional.push((i, v)),
            (k, _) => {
                return Err(runtime(format!("property names must be strings, got {}", k.type_name())));
            }
        }
    }
    named.sort_by(|a, b| a.0.cmp(&b.0));
    positional.sort_by_key(|p| p.0);
    Ok((named, positional.into_iter().map(|p| p.1).collect()))
}

pub fn function(key: &str, value: &mlua::Value) -> mlua::Result<Function> {
    match value {
        mlua::Value::Function(f) => Ok(f.clone()),
        other => Err(runtime(format!("'{key}' must be a function, got {}", other.type_name()))),
    }
}

/// Reads an `on` table: event names and their handlers.
pub fn handlers(value: &mlua::Value) -> mlua::Result<Vec<(String, Function)>> {
    let mlua::Value::Table(table) = value else {
        return Err(runtime(format!("'on' must be a table of event handlers, got {}", value.type_name())));
    };
    let (named, unnamed) = entries(table)?;
    if !unnamed.is_empty() {
        return Err(runtime("event names in 'on' must be strings"));
    }
    let handler = |(event, f): (String, mlua::Value)| {
        let f = function(&format!("on.{event}"), &f)?;
        Ok((event, f))
    };
    named.into_iter().map(handler).collect()
}

/// What `oxybar.text` returns: a text that inherits from the widget it ends up in.
#[derive(Clone)]
pub struct TextSpec {
    string: String,
    style: Props,
}

impl UserData for TextSpec {}

/// A string or a number, as a string.
fn string(value: &mlua::Value) -> Option<String> {
    String::from_value(&[], &from_lua(value, "").ok()?).ok()
}

impl TextSpec {
    /// `oxybar.text(string, style)`, where the style is optional.
    pub fn new(text: &mlua::Value, style: &mlua::Value) -> mlua::Result<TextSpec> {
        let expected = || runtime(format!("oxybar.text needs a string, got {}", text.type_name()));
        let string = string(text).ok_or_else(expected)?;
        let mut scratch = TextStyle::inherit(&Default::default(), Default::default());
        let style = if style.is_nil() { Props::new() } else { style_props("style", style, &mut scratch)? };
        Ok(TextSpec { string, style })
    }
}

/// The events a container can handle.
const CONTAINER_EVENTS: [MouseKind; 2] = [MouseKind::Clicked, MouseKind::Scrolled];

/// The key of a container, which can be a number too.
pub fn container_key(value: &mlua::Value) -> mlua::Result<String> {
    let expected = || runtime(format!("a container's key must be a string or a number, got {}", value.type_name()));
    string(value).ok_or_else(expected)
}

/// What `oxybar.container` returns: a box that inherits from what it ends up in.
#[derive(Clone)]
pub struct ContainerSpec {
    key: Option<String>,
    style: Props,
    on: Vec<(String, Function)>,
    content: Vec<ContentSpec>,
}

impl UserData for ContainerSpec {}

impl ContainerSpec {
    pub fn parse(table: &Table) -> mlua::Result<ContainerSpec> {
        let mut spec = ContainerSpec { key: None, style: Props::new(), on: Vec::new(), content: Vec::new() };
        let (named, positional) = entries(table)?;
        for (key, value) in named {
            match key.as_str() {
                "key" => spec.key = Some(container_key(&value)?),
                "style" => spec.style = style_props(&key, &value, &mut WidgetStyle::default())?,
                "on" => spec.on = handlers(&value)?,
                _ => {
                    return Err(unknown_key(&key, &value, &mut WidgetStyle::default(), "the container's 'style'"));
                }
            }
        }
        if spec.style.iter().any(|(path, _)| path.starts_with("transition")) {
            return Err(runtime("containers have no 'transition': the widget's moves everything inside it"));
        }
        if let Some((event, _)) = spec.on.iter().find(|(e, _)| !CONTAINER_EVENTS.iter().any(|k| k.event() == e)) {
            let [clicked, scrolled] = CONTAINER_EVENTS.map(MouseKind::event);
            let only = format!("containers only get '{clicked}' and '{scrolled}'");
            return Err(runtime(format!("{only}: handle '{event}' in the widget's 'on'")));
        }
        for value in &positional {
            collect(value, &mut spec.content)?;
        }
        Ok(spec)
    }
}

#[derive(Clone)]
enum ContentSpec {
    Text(TextSpec),
    Container(ContainerSpec),
}

/// Adds a piece of content or a (nested) list of them to `out`.
fn collect(value: &mlua::Value, out: &mut Vec<ContentSpec>) -> mlua::Result<()> {
    let expected = |got: &str| {
        runtime(format!("expected a string, an oxybar.text, an oxybar.container or a list of them, got {got}"))
    };
    if let mlua::Value::Table(list) = value {
        let (named, positional) = entries(list)?;
        if let Some((key, _)) = named.first() {
            return Err(expected(&format!("a table with key '{key}'")));
        }
        return positional.iter().try_for_each(|v| collect(v, out));
    }
    let described = value.as_userdata().and_then(|ud| {
        let text = ud.borrow::<TextSpec>().ok().map(|t| ContentSpec::Text(t.clone()));
        text.or_else(|| ud.borrow::<ContainerSpec>().ok().map(|c| ContentSpec::Container(c.clone())))
    });
    let plain = || string(value).map(|string| ContentSpec::Text(TextSpec { string, style: Props::new() }));
    out.push(described.or_else(plain).ok_or_else(|| expected(value.type_name()))?);
    Ok(())
}

/// The event handlers of the containers in a view.
pub type Handlers = Vec<(Id, String, Function)>;

/// Turns descriptions into content that has inherited its fonts and colours.
#[derive(Default)]
struct Builder {
    keys: Vec<String>,
    handlers: Handlers,
}

impl Builder {
    fn content(&mut self, specs: &[ContentSpec], parent: &Id, around: &WidgetStyle) -> mlua::Result<Vec<Content>> {
        specs.iter().enumerate().map(|(i, spec)| self.piece(spec, i, parent, around)).collect()
    }

    fn piece(&mut self, spec: &ContentSpec, i: usize, parent: &Id, around: &WidgetStyle) -> mlua::Result<Content> {
        let spec = match spec {
            ContentSpec::Text(text) => {
                let mut style = TextStyle::inherit(&around.font, around.color);
                apply(&mut style, &text.style);
                return Ok(Content::Text(Text { string: text.string.clone(), style }));
            }
            ContentSpec::Container(spec) => spec,
        };
        if let Some(key) = &spec.key {
            if self.keys.contains(key) {
                return Err(runtime(format!("there is already a container with key '{key}' in this widget")));
            }
            self.keys.push(key.clone());
        }
        let id = parent.child(spec.key.as_ref(), i);
        self.handlers.extend(spec.on.iter().map(|(event, f)| (id.clone(), event.clone(), f.clone())));
        let mut style = WidgetStyle::inherit(&around.font, around.color);
        apply(&mut style, &spec.style);
        let content = self.content(&spec.content, &id, &style)?;
        Ok(Content::Container(Container { id, view: View { style, content } }))
    }
}

/// Reads what a `view` returned, on top of `base`, the widget's own style.
pub fn parse(value: &mlua::Value, base: &WidgetStyle) -> mlua::Result<Option<(View, Handlers)>> {
    let table = match value {
        // `false` too, so a view can `return state and { ... }`.
        mlua::Value::Nil | mlua::Value::Boolean(false) => return Ok(None),
        mlua::Value::Table(t) => t,
        other => return Err(runtime(format!("'view' must return a table or nil, got {}", other.type_name()))),
    };
    let mut view = View { style: base.clone(), content: Vec::new() };
    let (named, positional) = entries(table)?;
    for (key, value) in named {
        if key != "style" {
            return Err(unknown_key(&key, &value, &mut WidgetStyle::default(), "the view's 'style'"));
        }
        style_props("style", &value, &mut view.style)?;
    }
    let mut specs = Vec::new();
    for value in &positional {
        collect(value, &mut specs)?;
    }
    let mut builder = Builder::default();
    view.content = builder.content(&specs, &Id::default(), &view.style)?;
    Ok(Some((view, builder.handlers)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lua::Runtime;
    use crate::style::{Align, Background, Edges, Font};
    use crate::value::Color;

    fn view(src: &str, base: &WidgetStyle) -> mlua::Result<Option<View>> {
        Ok(parse(&Runtime::new(None)?.lua.load(src).eval()?, base)?.map(|v| v.0))
    }

    fn err(src: &str) -> String {
        view(src, &WidgetStyle::default()).unwrap_err().to_string()
    }

    #[test]
    fn content_inherits_font_and_colour() {
        let base = WidgetStyle {
            gap: 3.0,
            color: Color::WHITE,
            font: Font { family: "Menlo".into(), ..Font::default() },
            ..WidgetStyle::default()
        };
        let src = r#"{
            style = { color = 0xff000001, padding = { left = 2 }, background = { color = 0xff000002 } },
            "plain",
            oxybar.text(7, { font = "::20", padding = 1, align = "center" }),
            oxybar.text("own", { color = 0xff000003 }),
            oxybar.text("bare"),
        }"#;
        let v = view(src, &base).unwrap().unwrap();
        assert_eq!((v.style.gap, v.style.padding), (3.0, Edges { left: 2.0, right: 0.0 }));
        let strings: Vec<_> = v.content.iter().map(|t| t.text().string.as_str()).collect();
        assert_eq!(strings, ["plain", "7", "own", "bare"]);
        let [plain, sized, own, bare] = [0, 1, 2, 3].map(|i| v.content[i].text());
        assert_eq!(plain.style, TextStyle::inherit(&base.font, Color(0xff000001)));
        assert_eq!(bare.style, plain.style);
        assert_eq!(sized.style.font, Font { family: "Menlo".into(), size: 20.0, ..Font::default() });
        assert_eq!((sized.style.padding.total(), sized.style.align), (2.0, Align::Center));
        assert_eq!(own.style.color, Color(0xff000003));
        // The background and the padding are the widget's alone.
        assert_eq!((&own.style.background, own.style.padding), (&Background::default(), Edges::default()));
    }

    #[test]
    fn optional_content_and_hidden_widgets() {
        let base = WidgetStyle::default();
        assert_eq!(view("nil", &base).unwrap(), None);
        assert_eq!(view("false", &base).unwrap(), None);
        assert_eq!(view("{}", &base).unwrap(), Some(View::default()));
        let v = view("{ false, 'a', nil, 'b', nil, false }", &base).unwrap().unwrap();
        assert_eq!(v.content.iter().map(|t| t.text().string.as_str()).collect::<Vec<_>>(), ["a", "b"]);
    }

    #[test]
    fn containers_nest_and_inherit() {
        let src = r#"{
            style = { color = 0xff000001, gap = 5 },
            {
                "first",
                { oxybar.container { key = 7, style = { font = "::20", gap = 2 }, "in", { false, oxybar.container { "deep" } } } },
            },
            {},
            oxybar.container { style = { color = 0xff000002, padding = 3 }, oxybar.text("own") },
        }"#;
        let v = view(src, &WidgetStyle::default()).unwrap().unwrap();
        assert_eq!((v.content.len(), v.content[0].text().string.as_str()), (3, "first"));
        let keyed = v.content[1].container();
        assert_eq!(keyed.id.own_key().unwrap(), "7");
        // Only the font and the colour come from outside.
        let font = Font { size: 20.0, ..Font::default() };
        assert_eq!(keyed.view.style, WidgetStyle { gap: 2.0, ..WidgetStyle::inherit(&font, Color(0xff000001)) });
        let deep = keyed.view.content[1].container();
        assert_eq!(deep.id, Id { key: Some("7".into()), path: vec![1] });
        assert_eq!(deep.view.content[0].text().style, TextStyle::inherit(&font, Color(0xff000001)));
        let own = v.content[2].container();
        assert_eq!(own.id, Id { key: None, path: vec![2] });
        assert_eq!((own.view.style.padding.left, own.view.content[0].text().style.color), (3.0, Color(0xff000002)));
    }

    #[test]
    fn container_errors() {
        for (src, expected) in [
            ("{ key = {} }", "a container's key must be a string or a number, got table"),
            ("{ key = true }", "a container's key must be a string or a number, got boolean"),
            ("{ gap = 1 }", "'gap' belongs in the container's 'style'"),
            ("{ state = 1 }", "unknown property 'state'"),
            ("{ style = { nope = 1 } }", "style: unknown property 'nope'"),
            ("{ style = { transition = { duration = 1 } } }", "containers have no 'transition': the widget's moves"),
            ("{ on = 1 }", "'on' must be a table of event handlers, got integer"),
            ("{ on = { mouse_clicked = 1 } }", "'on.mouse_clicked' must be a function, got integer"),
            (
                "{ on = { mouse_clicked = print, mouse_entered = print } }",
                "containers only get 'mouse_clicked' and 'mouse_scrolled': handle 'mouse_entered' in the widget's 'on'",
            ),
            ("{ print }", "or a list of them, got function"),
            ("{ key = 'a', { oxybar.container { key = 'a' } } }", "there is already a container with key 'a'"),
        ] {
            let e = err(&format!("{{ oxybar.container {src} }}"));
            assert!(e.contains(expected), "{src}: {e}");
        }
    }

    #[test]
    fn errors_say_what_is_wrong() {
        for (src, expected) in [
            ("true", "'view' must return a table or nil, got boolean"),
            ("'x'", "'view' must return a table or nil, got string"),
            ("{ gap = 2 }", "'gap' belongs in the view's 'style'"),
            ("{ background = { color = 0xff000001 } }", "'background' belongs in the view's 'style'"),
            ("{ nope = 2 }", "unknown property 'nope'"),
            ("{ nope = print }", "unknown property 'nope'"),
            ("{ background = {} }", "unknown property 'background'"),
            ("{ style = 1 }", "'style' must be a table, got integer"),
            ("{ style = { nope = 1 } }", "style: unknown property 'nope'"),
            ("{ style = { gap = 'x' } }", "style: invalid value for 'gap': expected number, got string"),
            ("{ style = { [1] = 2 } }", "property names must be strings, got integer"),
            ("{ style = { gap = print } }", "'gap': unsupported value of type function"),
            ("{ true }", "or a list of them, got boolean"),
            ("{ { a = 1 } }", "or a list of them, got a table with key 'a'"),
            (
                "{ oxybar.widget { name = 'a', view = print } }",
                "expected a string, an oxybar.text, an oxybar.container or a list of them, got userdata",
            ),
            ("{ [0] = 'x' }", "property names must be strings, got integer"),
            ("{ [1.5] = 'x' }", "property names must be strings, got number"),
            ("oxybar.text()", "oxybar.text needs a string, got nil"),
            ("oxybar.text { 'a' }", "oxybar.text needs a string, got table"),
            ("oxybar.text('a', 1)", "'style' must be a table, got integer"),
            ("oxybar.text('a', { gap = 1 })", "style: unknown property 'gap'"),
        ] {
            let e = err(src);
            assert!(e.contains(expected), "{src}: {e}");
        }
    }
}
