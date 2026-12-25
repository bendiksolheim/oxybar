//! What a widget's `view` function returns, as plain data: a container style and its content.

use crate::style::{TextStyle, WidgetStyle};
use crate::value::Lerp;

/// A piece of content. Icons are glyphs, so they are texts too.
#[derive(Debug, Clone, PartialEq)]
pub struct Text {
    pub string: String,
    pub style: TextStyle,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct View {
    pub style: WidgetStyle,
    pub content: Vec<Text>,
}

/// Styles move, matching up content by position. Strings and added or removed content change
/// immediately.
impl Lerp for View {
    fn lerp(&self, to: &View, t: f64) -> View {
        let text = |(i, next): (usize, &Text)| {
            let from = self.content.get(i).map_or(&next.style, |c| &c.style);
            Text { string: next.string.clone(), style: from.lerp(&next.style, t) }
        };
        View { style: self.style.lerp(&to.style, t), content: to.content.iter().enumerate().map(text).collect() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::style::Font;
    use crate::value::Color;

    #[test]
    fn content_is_matched_by_position() {
        let text = |s: &str, y_offset: f64| Text {
            string: s.into(),
            style: TextStyle { y_offset, ..TextStyle::inherit(&Font::default(), Color::WHITE) },
        };
        let from = View { content: vec![text("a", 0.0)], ..View::default() };
        let mut to = View { content: vec![text("b", 10.0), text("new", 4.0)], ..View::default() };
        to.style.gap = 2.0;
        let mid = from.lerp(&to, 0.5);
        assert_eq!(mid.content, [text("b", 5.0), text("new", 4.0)]);
        assert_eq!(mid.style.gap, 1.0);
        assert_eq!(to.lerp(&from, 0.0).content, [text("a", 10.0)]);
    }
}
