//! Turns what Lua describes as looks into plain data: `style` tables, `oxybar.text` and the
//! table a widget's `view` returns.

use mlua::{Table, UserData};

use super::{flatten, from_lua, runtime};
use crate::style::{TextStyle, WidgetStyle};
use crate::value::{Leaf, Prop, Value};
use crate::view::{Text, View};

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

/// What `oxybar.text` returns: a text that inherits from the widget it ends up in.
#[derive(Clone)]
pub struct TextSpec {
    string: String,
    style: Props,
}

impl UserData for TextSpec {}

fn string(value: &mlua::Value) -> mlua::Result<String> {
    let expected = || runtime(format!("expected an oxybar.text or a string, got {}", value.type_name()));
    let value = from_lua(value, "text").map_err(|_| expected())?;
    String::from_value(&["text"], &value).map_err(|_| expected())
}

impl TextSpec {
    /// `oxybar.text(string, style)`, where the style is optional.
    pub fn new(text: &mlua::Value, style: &mlua::Value) -> mlua::Result<TextSpec> {
        let expected = |_| runtime(format!("oxybar.text needs a string, got {}", text.type_name()));
        let string = string(text).map_err(expected)?;
        let mut scratch = TextStyle::inherit(&Default::default(), Default::default());
        let style = if style.is_nil() { Props::new() } else { style_props("style", style, &mut scratch)? };
        Ok(TextSpec { string, style })
    }

    fn of(value: &mlua::Value) -> mlua::Result<TextSpec> {
        if let mlua::Value::UserData(ud) = value
            && let Ok(text) = ud.borrow::<TextSpec>()
        {
            return Ok(text.clone());
        }
        Ok(TextSpec { string: string(value)?, style: Props::new() })
    }
}

/// Reads what a `view` returned, on top of `base`, the widget's own style.
pub fn parse(value: &mlua::Value, base: &WidgetStyle) -> mlua::Result<Option<View>> {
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
    for value in &positional {
        let text = TextSpec::of(value)?;
        let mut style = TextStyle::inherit(&view.style.font, view.style.color);
        apply(&mut style, &text.style);
        view.content.push(Text { string: text.string, style });
    }
    Ok(Some(view))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lua::Runtime;
    use crate::style::{Align, Background, Edges, Font};
    use crate::value::Color;

    fn view(src: &str, base: &WidgetStyle) -> mlua::Result<Option<View>> {
        parse(&Runtime::new(None)?.lua.load(src).eval()?, base)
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
        let strings: Vec<_> = v.content.iter().map(|t| t.string.as_str()).collect();
        assert_eq!(strings, ["plain", "7", "own", "bare"]);
        let [plain, sized, own, bare] = &v.content[..] else { panic!() };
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
        assert_eq!(v.content.iter().map(|t| t.string.as_str()).collect::<Vec<_>>(), ["a", "b"]);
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
            ("{ true }", "expected an oxybar.text or a string, got boolean"),
            ("{ {} }", "expected an oxybar.text or a string, got table"),
            ("{ oxybar.widget { name = 'a', view = print } }", "expected an oxybar.text or a string, got userdata"),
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
