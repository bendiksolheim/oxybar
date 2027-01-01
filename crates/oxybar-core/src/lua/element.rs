//! Containers and texts: turning what Lua says about them into [`Spec`]s.

use mlua::{Table, UserData};

use super::{MAX_DEPTH, from_lua, optional_message, runtime, userdata};
use crate::style::{Panel, Style, Window};
use crate::tree::{Handlers, Props, Spec, SpecContent, Step};
use crate::value::{Prop, PropError, Value, format_number};

/// What `oxybar.container` and `oxybar.text` return.
#[derive(Clone)]
pub struct Element(Spec);

impl UserData for Element {}

/// `false` and `nil` stand for something that is not there, so `condition and thing` works.
pub fn is_nothing(v: &mlua::Value) -> bool {
    v.is_nil() || v.as_boolean() == Some(false)
}

/// The positional values that are there, with their positions. Lua's own length is not reliable
/// for lists with `nil` in them.
pub fn list(t: &Table) -> mlua::Result<Vec<(usize, mlua::Value)>> {
    let mut out = Vec::new();
    for pair in t.pairs::<mlua::Value, mlua::Value>() {
        let (key, value) = pair?;
        if let Some(i) = key.as_usize().filter(|_| !is_nothing(&value)) {
            out.push((i, value));
        }
    }
    out.sort_by_key(|(i, _)| *i);
    Ok(out)
}

/// Flattens `{ background = { color = 1 } }` into `[("background.color", 1)]`.
fn flatten(table: &Table, prefix: &str, depth: usize, out: &mut Props) -> mlua::Result<()> {
    if depth == 0 {
        return Err(runtime(format!("'{prefix}': tables are nested too deeply")));
    }
    for pair in table.pairs::<mlua::Value, mlua::Value>() {
        let (k, v) = pair?;
        let mlua::Value::String(k) = &k else {
            return Err(runtime(format!("property names must be strings, got {}", k.type_name())));
        };
        let path = format!("{prefix}{}", &*k.to_str()?);
        match &v {
            mlua::Value::Table(t) => flatten(t, &format!("{path}."), depth - 1, out)?,
            _ => out.push((path.clone(), from_lua(&v, &path)?)),
        }
    }
    Ok(())
}

/// Reads a table of properties, in the order to apply them.
fn read(place: &str, value: &mlua::Value) -> mlua::Result<Props> {
    let mut props = Props::new();
    match value {
        mlua::Value::Nil => {}
        mlua::Value::Table(t) => flatten(t, "", MAX_DEPTH, &mut props)?,
        v => return Err(runtime(format!("'{place}' must be a table, got {}", v.type_name()))),
    }
    // Specific properties come last: `padding`, then `padding.x`, then `padding.left`.
    props.sort_by_cached_key(|(path, _)| {
        let axis = path.ends_with(".x") || path.ends_with(".y");
        (path.matches('.').count(), !axis, path.clone())
    });
    Ok(props)
}

/// Sets the properties on `target`, or says which one is wrong.
fn check(place: &str, props: &Props, target: &mut dyn Prop) -> mlua::Result<()> {
    props.iter().try_for_each(|(path, value)| target.set(path, value)).map_err(|e| runtime(format!("{place}: {e}")))
}

/// Whether a name is a style property, for hints.
fn is_style(name: &str) -> bool {
    // Only an unknown name fails with this error, whatever the value.
    name == "hover" || !matches!(Style::default().set(name, &Value::Nil), Err(PropError::UnknownProperty(_)))
}

/// Reads a `style`, and the `hover` in it.
fn style(value: &mlua::Value) -> mlua::Result<(Props, Props)> {
    let mut all = read("style", value)?;
    let mut hover = Props::new();
    all.retain(|(path, value)| {
        let inner = path.strip_prefix("hover.");
        hover.extend(inner.map(|p| (p.to_owned(), value.clone())));
        inner.is_none()
    });
    check("style", &all, &mut Style::default())?;
    check("style.hover", &hover, &mut Style::default())?;
    let can_change = |path: &str| ["color", "background", "transition"].contains(&path.split('.').next().unwrap());
    if let Some((path, _)) = hover.iter().find(|(path, _)| !can_change(path)) {
        return Err(runtime(format!(
            "style.hover: only 'color', 'background' and 'transition' can change, not '{path}'"
        )));
    }
    Ok((all, hover))
}

/// `oxybar.text(string, style)`.
pub fn text(string: &mlua::Value, style_table: &mlua::Value) -> mlua::Result<Element> {
    let string = string_of(string).ok_or_else(|| {
        runtime(format!("the first argument of oxybar.text must be a string or number, got {}", string.type_name()))
    })?;
    let (style, hover) = style(style_table)?;
    let pointless = |(path, _): &&(String, Value)| path == "gap" || path == "direction";
    if !hover.is_empty() {
        return Err(runtime("a text has no 'hover'; put it in a container that has"));
    }
    if let Some((path, _)) = style.iter().find(pointless) {
        return Err(runtime(format!("a text has no '{path}'")));
    }
    Ok(Element(text_spec(string, style)))
}

fn text_spec(string: String, style: Props) -> Spec {
    Spec {
        key: None,
        style,
        hover: Props::new(),
        on: Handlers::default(),
        window: None,
        panel: None,
        content: SpecContent::Text(string),
    }
}

fn string_of(v: &mlua::Value) -> Option<String> {
    match v {
        mlua::Value::String(s) => Some(s.to_string_lossy()),
        mlua::Value::Integer(i) => Some(i.to_string()),
        mlua::Value::Number(n) => Some(format_number(*n)),
        _ => None,
    }
}

/// Collects what is in a list, and in the lists in it. `at` is where the list itself is.
fn collect(t: &Table, at: &[usize], out: &mut Vec<(Step, Spec)>) -> mlua::Result<()> {
    if at.len() == MAX_DEPTH {
        return Err(runtime("lists are nested too deeply"));
    }
    for (i, value) in list(t)? {
        let position = [at, &[i]].concat();
        if let mlua::Value::Table(t) = &value {
            collect(t, &position, out)?;
            continue;
        }
        if let Some(string) = string_of(&value) {
            // An empty text would only add a gap.
            if !string.is_empty() {
                out.push((Step::Position(position), text_spec(string, Props::new())));
            }
            continue;
        }
        let spec = userdata::<Element>(&value).map(|e| e.0);
        let spec = spec.ok_or_else(|| {
            runtime(format!("expected a container, a text or a list of them, got {}", value.type_name()))
        })?;
        let step = spec.key.clone().map_or(Step::Position(position), Step::Key);
        if out.iter().any(|(s, _)| matches!(s, Step::Key(_)) && *s == step) {
            return Err(runtime(format!("two containers next to each other have the key '{}'", spec.key.unwrap())));
        }
        out.push((step, spec));
    }
    Ok(())
}

/// `oxybar.container { key, window, style, on_*, ...children }`.
pub fn container(t: &Table) -> mlua::Result<Element> {
    for pair in t.pairs::<mlua::Value, mlua::Value>() {
        let (k, _) = pair?;
        let Some(k) = k.as_string().map(|k| k.to_string_lossy()) else { continue };
        match k.as_str() {
            "key" | "window" | "panel" | "style" | "on_click" | "on_scroll" | "on_enter" | "on_exit" => {}
            _ if is_style(&k) => return Err(runtime(format!("'{k}' belongs in 'style'"))),
            _ => return Err(runtime(format!("unknown property '{k}' in oxybar.container"))),
        }
    }
    let key: mlua::Value = t.get("key")?;
    let key = if key.is_nil() {
        None
    } else {
        Some(string_of(&key).ok_or_else(|| runtime("'key' must be a string or number"))?)
    };
    let window: mlua::Value = t.get("window")?;
    let window = if window.is_nil() {
        None
    } else {
        let mut settings = Window::default();
        check("window", &read("window", &window)?, &mut settings)?;
        Some(settings)
    };
    let panel: mlua::Value = t.get("panel")?;
    let panel = if panel.is_nil() {
        None
    } else {
        let mut settings = Panel::default();
        check("panel", &read("panel", &panel)?, &mut settings)?;
        Some(settings)
    };
    if window.is_some() && panel.is_some() {
        return Err(runtime("a container can't have both a 'window' and a 'panel'"));
    }
    let (style, hover) = style(&t.get("style")?)?;
    let on = |name: &str| optional_message(&t.get(name)?, &format!("'{name}'"));
    let on =
        Handlers { click: on("on_click")?, scroll: on("on_scroll")?, enter: on("on_enter")?, exit: on("on_exit")? };
    let mut children = Vec::new();
    collect(t, &[], &mut children)?;
    if children.iter().any(|(_, c)| c.window.is_some()) {
        return Err(runtime("only the outermost containers can have a 'window'; inside them it is a 'panel'"));
    }
    Ok(Element(Spec { key, style, hover, on, window, panel, content: SpecContent::Children(children) }))
}

/// What a view returned: a window, a list of them, or nothing.
pub fn roots(v: &mlua::Value) -> mlua::Result<Vec<(Step, Spec)>> {
    let mut roots = Vec::new();
    match v {
        v if is_nothing(v) => {}
        mlua::Value::Table(t) => collect(t, &[], &mut roots)?,
        v => {
            let element = userdata::<Element>(v).map(|e| e.0);
            let error = || runtime(format!("'view' must return containers, got {}", v.type_name()));
            let spec = element.ok_or_else(error)?;
            // As the first in a list, so returning a list later changes nothing.
            roots.push((spec.key.clone().map_or(Step::Position(vec![1]), Step::Key), spec));
        }
    }
    if roots.iter().any(|(_, r)| r.window.is_none()) {
        return Err(runtime("the containers that 'view' returns need a 'window', such as { edge = \"top\" }"));
    }
    Ok(roots)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mlua::Lua;

    /// The windows from a view that returns `source`.
    fn view(source: &str) -> Result<Vec<(Step, Spec)>, String> {
        let lua = Lua::new();
        super::super::install(&lua, None).unwrap();
        let source = format!("local rb = require('oxybar')\nreturn {source}");
        lua.load(source).eval().and_then(|v| roots(&v)).map_err(|e| e.to_string())
    }

    fn children(spec: &Spec) -> Vec<Step> {
        let SpecContent::Children(children) = &spec.content else { panic!() };
        children.iter().map(|(step, _)| step.clone()).collect()
    }

    fn at(position: &[usize]) -> Step {
        Step::Position(position.to_vec())
    }

    #[test]
    fn children_keep_their_position() {
        let root = view(
            "rb.container { window = {}, nil, 'a', false, { 1, { 2.5 } }, '', rb.text('b'), rb.container { key = 3 } }",
        );
        let expected = [at(&[2]), at(&[4, 1]), at(&[4, 2, 1]), at(&[6]), Step::Key("3".into())];
        assert_eq!(children(&root.unwrap()[0].1), expected);
    }

    #[test]
    fn views_return_windows() {
        let steps = |source: &str| view(source).unwrap().into_iter().map(|r| r.0).collect::<Vec<_>>();
        assert!(steps("nil").is_empty() && steps("false").is_empty());
        assert_eq!(steps("rb.container { window = { edge = 'left' } }"), [at(&[1])]);
        assert_eq!(steps("rb.container { key = 'a', window = {} }"), [Step::Key("a".into())]);
        assert_eq!(
            steps("{ rb.container { window = {} }, false, rb.container { window = {} } }"),
            [at(&[1]), at(&[3])]
        );
    }

    #[test]
    fn styles_are_flattened_with_specific_properties_last() {
        let source = "rb.container { window = {}, on_click = { 'go', 3 }, style = {
            padding = { left = 1, x = 2 }, hover = { background = { color = '#ffffff' }, color = '#000000' } } }";
        let spec = view(source).unwrap().remove(0).1;
        let paths = |p: &Props| p.iter().map(|(path, _)| path.clone()).collect::<Vec<_>>();
        assert_eq!(paths(&spec.style), ["padding.x", "padding.left"]);
        assert_eq!(paths(&spec.hover), ["color", "background.color"]);
        assert_eq!(spec.on.click.unwrap().data, Some(Value::from(3.0)));
    }

    #[test]
    fn errors() {
        for (source, expected) in [
            ("1", "'view' must return containers, got integer"),
            ("rb.container {}", "need a 'window'"),
            ("rb.container { rb.container { window = {} } }", "only the outermost containers can have a 'window'"),
            ("rb.container { panel = {} }", "need a 'window'"),
            ("rb.container { window = {}, panel = {} }", "can't have both a 'window' and a 'panel'"),
            ("rb.container { panel = { edge = 'top' } }", "panel: unknown property 'edge'"),
            ("rb.container { true }", "expected a container, a text or a list of them, got boolean"),
            ("rb.container { width = 3 }", "'width' belongs in 'style'"),
            ("rb.container { hover = {} }", "'hover' belongs in 'style'"),
            ("rb.container { on_clik = 'x' }", "unknown property 'on_clik'"),
            ("rb.container { key = {} }", "'key' must be a string or number"),
            ("rb.container { rb.container { key = 1 }, rb.container { key = 1 } }", "have the key '1'"),
            ("rb.container { on_click = print }", "'on_click' must be a message"),
            ("rb.container { window = { edge = 'x' } }", "window: invalid value for 'edge'"),
            ("rb.container { style = 3 }", "'style' must be a table, got integer"),
            ("rb.container { style = { widht = 3 } }", "style: unknown property 'widht'"),
            ("rb.container { style = { 3 } }", "property names must be strings, got integer"),
            ("rb.container { style = { hover = { widht = 3 } } }", "style.hover: unknown property 'widht'"),
            ("rb.container { style = { hover = { width = 3 } } }", "not 'width'"),
            ("rb.container { style = { hover = 3 } }", "style: unknown property 'hover'"),
            ("rb.text({})", "must be a string or number, got table"),
            ("rb.text('x', { gap = 3 })", "a text has no 'gap'"),
            ("rb.text('x', { hover = { color = 0 } })", "a text has no 'hover'"),
            ("(function() local t = {} t[1] = t return rb.container(t) end)()", "lists are nested too deeply"),
            ("(function() local t = {} t.t = t return rb.text('x', t) end)()", "tables are nested too deeply"),
        ] {
            let e = view(source).expect_err(source);
            assert!(e.contains(expected), "{source}: {e}");
        }
    }
}
