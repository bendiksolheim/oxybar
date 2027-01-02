//! What a program's view returns, as plain data: containers with children, and texts.
//!
//! A [`Spec`] is what the view said, and only that. [`Spec::resolve`] turns it into a [`Node`]
//! with complete styles, given what the mouse is over, so hovering needs no Lua.

use crate::style::{Arc, Panel, Style, Window};
use crate::value::{Prop, Value};

/// Property paths and values, in the order they are applied.
pub type Props = Vec<(String, Value)>;

/// Sets properties that have already been checked.
fn apply(style: &mut dyn Prop, props: &Props) {
    for (path, value) in props {
        style.set(path, value).expect("properties are checked when parsed");
    }
}

/// Which child of a container something is: by its key, or else by its position. A list in a list
/// has a position in each.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Step {
    Key(String),
    Position(Vec<usize>),
}

/// What something on screen is known by, also after the view has run again: its display, and the
/// steps from there. The first step is a window.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Id {
    pub display: u32,
    pub steps: Vec<Step>,
}

impl Id {
    pub fn root(display: u32, step: Step) -> Id {
        Id { display, steps: vec![step] }
    }

    fn child(&self, step: Step) -> Id {
        let mut steps = self.steps.clone();
        steps.push(step);
        Id { display: self.display, steps }
    }

    /// Whether this is `other` or something in it.
    pub fn is_within(&self, other: &Id) -> bool {
        self.display == other.display && self.steps.starts_with(&other.steps)
    }
}

/// Something for `update` to handle.
#[derive(Debug, Clone, PartialEq)]
pub struct Message {
    pub name: String,
    pub data: Option<Value>,
}

/// The messages a container sends when something happens to it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Handlers {
    pub click: Option<Message>,
    pub scroll: Option<Message>,
    pub enter: Option<Message>,
    pub exit: Option<Message>,
}

impl Handlers {
    pub fn messages(&self) -> impl Iterator<Item = &Message> {
        [&self.click, &self.scroll, &self.enter, &self.exit].into_iter().flatten()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum SpecContent {
    Text(String),
    /// With the place of each.
    Children(Vec<(Step, Spec)>),
}

/// A shape as the view described it.
#[derive(Debug, Clone, PartialEq)]
pub struct ShapeSpec {
    pub key: Option<String>,
    pub arc: Props,
}

/// A container or text as the view described it.
#[derive(Debug, Clone, PartialEq)]
pub struct Spec {
    pub key: Option<String>,
    pub style: Props,
    /// On top of `style` while the mouse is over it.
    pub hover: Props,
    pub on: Handlers,
    /// Only for the outermost containers.
    pub window: Option<Window>,
    /// Only for those inside others.
    pub panel: Option<Panel>,
    /// Between the background and the content, with the place of each. Always empty for a text.
    pub draw: Vec<(Step, ShapeSpec)>,
    pub content: SpecContent,
}

impl Spec {
    /// Calls `f` with this and everything in it.
    pub fn visit<E>(&self, f: &mut dyn FnMut(&Spec) -> Result<(), E>) -> Result<(), E> {
        f(self)?;
        match &self.content {
            SpecContent::Text(_) => Ok(()),
            SpecContent::Children(children) => children.iter().try_for_each(|(_, child)| child.visit(f)),
        }
    }

    /// The complete styles, inherited from `around`.
    pub fn resolve(&self, id: Id, around: &Style, is_hovered: &dyn Fn(&Id) -> bool) -> Node {
        let mut style = around.inherited();
        apply(&mut style, &self.style);
        if !self.hover.is_empty() && is_hovered(&id) {
            apply(&mut style, &self.hover);
        }
        let shape = |(step, s): &(Step, ShapeSpec)| {
            let mut arc = Arc::inherited(&style);
            apply(&mut arc, &s.arc);
            Shape { id: id.child(step.clone()), arc }
        };
        let draw = self.draw.iter().map(shape).collect();
        let content = match &self.content {
            SpecContent::Text(string) => Content::Text(string.clone()),
            SpecContent::Children(children) => {
                let child = |(step, c): &(Step, Spec)| c.resolve(id.child(step.clone()), &style, is_hovered);
                Content::Children(children.iter().map(child).collect())
            }
        };
        let tracked = !self.hover.is_empty() || self.on.enter.is_some() || self.on.exit.is_some();
        Node { id, style, on: self.on.clone(), tracked, panel: self.panel.clone(), draw, content }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Content {
    Text(String),
    Children(Vec<Node>),
}

/// A shape with the looks it has on screen.
#[derive(Debug, Clone, PartialEq)]
pub struct Shape {
    /// Unique among shapes only: a child of the same container can have the same one.
    pub id: Id,
    pub arc: Arc,
}

/// A container or text with the style it has on screen.
#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    pub id: Id,
    pub style: Style,
    pub on: Handlers,
    /// It matters when the mouse comes and goes.
    pub tracked: bool,
    /// Makes it a window of its own, next to what it is in.
    pub panel: Option<Panel>,
    pub draw: Vec<Shape>,
    pub content: Content,
}

impl Node {
    /// Empty for a text.
    pub fn children(&self) -> &[Node] {
        match &self.content {
            Content::Text(_) => &[],
            Content::Children(children) => children,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::value::Color;

    fn position(i: usize) -> Step {
        Step::Position(vec![i])
    }

    fn spec(style: &[(&str, Value)], hover: &[(&str, Value)], content: SpecContent) -> Spec {
        let props = |p: &[(&str, Value)]| p.iter().map(|(k, v)| ((*k).to_owned(), v.clone())).collect();
        Spec {
            key: None,
            style: props(style),
            hover: props(hover),
            on: Handlers::default(),
            window: None,
            panel: None,
            draw: Vec::new(),
            content,
        }
    }

    #[test]
    fn hovering_changes_what_is_inherited() {
        let text = spec(&[], &[], SpecContent::Text("x".into()));
        let style = [("color", Value::from("#111111")), ("gap", Value::from(4.0)), ("transition.duration", 1.0.into())];
        let hover = [("color", Value::from("#222222"))];
        let root = spec(&style, &hover, SpecContent::Children(vec![(position(1), text)]));
        let id = Id::root(1, position(1));
        let node = root.resolve(id.clone(), &Style::default(), &|_| false);
        let child = &node.children()[0];
        assert_eq!((child.style.color, child.style.gap), (Color(0xff111111), 0.0));
        assert_eq!(child.style.transition.duration, 1.0);
        assert!(node.tracked && !child.tracked && child.children().is_empty());
        let node = root.resolve(id.clone(), &Style::default(), &|i| *i == id);
        assert_eq!(node.children()[0].style.color, Color(0xff222222));
    }

    #[test]
    fn shapes_inherit_from_their_container() {
        let style = [("color", Value::from("#111111")), ("transition.duration", 1.0.into())];
        let mut root = spec(&style, &[("color", "#222222".into())], SpecContent::Children(vec![]));
        let shape =
            |props: &[(&str, Value)]| ShapeSpec { key: None, arc: spec(props, &[], root.content.clone()).style };
        root.draw = vec![(position(1), shape(&[])), (position(2), shape(&[("color", "#333333".into())]))];
        let id = Id::root(1, position(1));
        let node = root.resolve(id.clone(), &Style::default(), &|_| false);
        assert_eq!(node.draw.iter().map(|s| s.arc.color).collect::<Vec<_>>(), [Color(0xff111111), Color(0xff333333)]);
        assert_eq!((node.draw[0].arc.to, node.draw[0].arc.transition.duration), (1.0, 1.0));
        assert!(node.draw[1].id.is_within(&id) && node.draw[1].id != node.draw[0].id);
        let node = root.resolve(id, &Style::default(), &|_| true);
        assert_eq!(node.draw.iter().map(|s| s.arc.color).collect::<Vec<_>>(), [Color(0xff222222), Color(0xff333333)]);
    }

    #[test]
    fn ids_know_what_is_around_them() {
        let root = Id::root(1, position(1));
        let child = root.child(Step::Key("a".into()));
        assert!(child.is_within(&root) && child.is_within(&child) && !root.is_within(&child));
        assert!(!child.is_within(&Id::root(2, position(1))));
    }
}
