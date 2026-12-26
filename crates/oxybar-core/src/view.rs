//! What a widget's `view` function returns, as plain data: a style and content, which is texts and
//! containers with content of their own.

use crate::style::{TextStyle, WidgetStyle};
use crate::value::Lerp;

/// A piece of content. Icons are glyphs, so they are texts too.
#[derive(Debug, Clone, PartialEq)]
pub struct Text {
    pub string: String,
    pub style: TextStyle,
}

/// Which container in a widget something is about, also after the view has been rendered again:
/// the nearest key, and the positions inside that container that lead to this one.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Id {
    pub key: Option<String>,
    pub path: Vec<usize>,
}

impl Id {
    /// The id of a container with this key, or else at position `index` inside this one.
    pub fn child(&self, key: Option<&String>, index: usize) -> Id {
        match key {
            Some(key) => Id { key: Some(key.clone()), path: Vec::new() },
            None => Id { key: self.key.clone(), path: [&self.path[..], &[index]].concat() },
        }
    }

    /// The container's own key, if it has one.
    pub fn own_key(&self) -> Option<&String> {
        self.key.as_ref().filter(|_| self.path.is_empty())
    }
}

/// An `oxybar.container`: a box inside a widget. Its style has no transition, since the widget's
/// moves everything inside. Its event handlers are kept by the widget, as they can't be compared.
#[derive(Debug, Clone, PartialEq)]
pub struct Container {
    pub id: Id,
    pub view: View,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Content {
    Text(Text),
    Container(Container),
}

impl Content {
    /// The text, where it is known to be one.
    pub fn text(&self) -> &Text {
        let Content::Text(text) = self else { panic!("expected a text, got {self:?}") };
        text
    }

    /// The container, where it is known to be one.
    pub fn container(&self) -> &Container {
        let Content::Container(container) = self else { panic!("expected a container, got {self:?}") };
        container
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct View {
    pub style: WidgetStyle,
    pub content: Vec<Content>,
}

/// Styles move, matching up texts by position and containers by id. Strings and added or removed
/// content change immediately.
impl Lerp for View {
    fn lerp(&self, to: &View, t: f64) -> View {
        let content = |(i, next): (usize, &Content)| match next {
            Content::Text(next) => {
                let from = match self.content.get(i) {
                    Some(Content::Text(from)) => &from.style,
                    _ => &next.style,
                };
                Content::Text(Text { string: next.string.clone(), style: from.lerp(&next.style, t) })
            }
            Content::Container(next) => {
                let same = |c: &&Content| matches!(c, Content::Container(c) if c.id == next.id);
                let from = self.content.iter().find(same).map_or(&next.view, |c| &c.container().view);
                Content::Container(Container { id: next.id.clone(), view: from.lerp(&next.view, t) })
            }
        };
        View { style: self.style.lerp(&to.style, t), content: to.content.iter().enumerate().map(content).collect() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::style::Font;
    use crate::value::Color;

    fn text(s: &str, y_offset: f64) -> Content {
        let style = TextStyle { y_offset, ..TextStyle::inherit(&Font::default(), Color::WHITE) };
        Content::Text(Text { string: s.into(), style })
    }

    fn container(id: Id, gap: f64, content: Vec<Content>) -> Content {
        let style = WidgetStyle { gap, ..WidgetStyle::default() };
        Content::Container(Container { id, view: View { style, content } })
    }

    fn view(content: Vec<Content>) -> View {
        View { content, ..View::default() }
    }

    #[test]
    fn texts_are_matched_by_position() {
        let from = view(vec![text("a", 0.0)]);
        let mut to = view(vec![text("b", 10.0), text("new", 4.0)]);
        to.style.gap = 2.0;
        let mid = from.lerp(&to, 0.5);
        assert_eq!(mid.content, [text("b", 5.0), text("new", 4.0)]);
        assert_eq!(mid.style.gap, 1.0);
        assert_eq!(to.lerp(&from, 0.0).content, [text("a", 10.0)]);
    }

    #[test]
    fn containers_are_matched_by_key_or_position() {
        let root = Id::default();
        let key = |k: &str| root.child(Some(&k.to_owned()), 0);
        let from = view(vec![
            container(key("a"), 0.0, vec![]),
            container(key("b"), 10.0, vec![text("x", 0.0)]),
            container(root.child(None, 2), 20.0, vec![]),
            text("text", 8.0),
        ]);
        let to = view(vec![
            container(key("b"), 20.0, vec![text("y", 2.0)]),
            container(key("new"), 7.0, vec![]),
            container(root.child(None, 2), 40.0, vec![]),
            container(root.child(None, 3), 9.0, vec![]),
        ]);
        let expected = [
            container(key("b"), 15.0, vec![text("y", 1.0)]),
            container(key("new"), 7.0, vec![]),
            container(root.child(None, 2), 30.0, vec![]),
            container(root.child(None, 3), 9.0, vec![]),
        ];
        assert_eq!(from.lerp(&to, 0.5).content, expected);
        // A text where there was a container starts from its own style.
        assert_eq!(to.lerp(&view(vec![text("z", 6.0)]), 0.5).content, [text("z", 6.0)]);
    }

    #[test]
    fn ids_start_from_the_nearest_key() {
        let a = Id::default().child(None, 1).child(Some(&"a".to_owned()), 5);
        assert_eq!(a, Id { key: Some("a".into()), path: vec![] });
        assert_eq!(a.own_key().unwrap(), "a");
        let inside = a.child(None, 2).child(None, 0);
        assert_eq!(inside, Id { key: Some("a".into()), path: vec![2, 0] });
        assert_eq!(inside.own_key(), None);
        assert_eq!(Id::default().own_key(), None);
    }
}
