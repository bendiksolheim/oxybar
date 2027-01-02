//! Style properties. Containers and texts have the same ones, and a window has a few of its own.

use crate::anim::Curve;
use crate::value::{Color, Leaf, Lerp, Prop, PropError, Value, invalid, join};
use crate::{lerp, props, snap, string_enum};

#[derive(Debug, Clone, PartialEq)]
pub struct Font {
    pub family: String,
    pub style: String,
    pub size: f64,
}

impl Default for Font {
    fn default() -> Self {
        Font { family: "SF Pro".into(), style: "Semibold".into(), size: 14.0 }
    }
}

impl Font {
    /// Parses `"Family:Style:Size"`; missing parts keep their current values.
    pub fn parse(current: &Font, s: &str) -> Option<Font> {
        let mut parts = s.split(':');
        let mut font = current.clone();
        if let Some(family) = parts.next().filter(|p| !p.is_empty()) {
            font.family = family.to_owned();
        }
        if let Some(style) = parts.next().filter(|p| !p.is_empty()) {
            font.style = style.to_owned();
        }
        if let Some(size) = parts.next() {
            font.size = size.trim().parse().ok().filter(|s: &f64| s.is_finite())?;
        }
        parts.next().is_none().then_some(font)
    }

    pub fn spec(&self) -> String {
        format!("{}:{}:{}", self.family, self.style, crate::value::format_number(self.size))
    }
}

impl Prop for Font {
    fn set_path(&mut self, path: &[&str], full: &[&str], value: &Value) -> Result<(), PropError> {
        match path.split_first() {
            None => match value {
                Value::Str(s) => {
                    *self = Font::parse(self, s).ok_or_else(|| invalid(full, "font 'Family:Style:Size'", value))?;
                    Ok(())
                }
                _ => Err(invalid(full, "font 'Family:Style:Size'", value)),
            },
            Some((&"family", rest)) => self.family.set_path(rest, full, value),
            Some((&"style", rest)) => self.style.set_path(rest, full, value),
            Some((&"size", rest)) => self.size.set_path(rest, full, value),
            _ => Err(PropError::UnknownProperty(join(full))),
        }
    }
}

/// The size moves; the typeface changes immediately.
impl Lerp for Font {
    fn lerp(&self, to: &Font, t: f64) -> Font {
        Font { size: self.size.lerp(&to.size, t), ..to.clone() }
    }
}

/// Space on each side. Set with one number for all, with `x` and `y`, or with one side at a time.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Edges {
    pub left: f64,
    pub right: f64,
    pub top: f64,
    pub bottom: f64,
}
lerp!(Edges { left, right, top, bottom });

impl Prop for Edges {
    fn set_path(&mut self, path: &[&str], full: &[&str], value: &Value) -> Result<(), PropError> {
        let sides: &mut [&mut f64] = match path {
            [] => &mut [&mut self.left, &mut self.right, &mut self.top, &mut self.bottom],
            ["x"] => &mut [&mut self.left, &mut self.right],
            ["y"] => &mut [&mut self.top, &mut self.bottom],
            ["left"] => &mut [&mut self.left],
            ["right"] => &mut [&mut self.right],
            ["top"] => &mut [&mut self.top],
            ["bottom"] => &mut [&mut self.bottom],
            _ => return Err(PropError::UnknownProperty(join(full))),
        };
        let space = f64::from_value(full, value)?;
        sides.iter_mut().for_each(|side| **side = space);
        Ok(())
    }
}

/// Fills the box it belongs to.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Background {
    pub color: Color,
    pub border_color: Color,
    pub border_width: f64,
    pub corner_radius: f64,
}
props!(Background { color, border_color, border_width, corner_radius });
lerp!(Background { color, border_color, border_width, corner_radius });

impl Background {
    /// Whether there is anything to draw.
    pub fn is_visible(&self) -> bool {
        self.color.is_visible() || (self.border_width > 0.0 && self.border_color.is_visible())
    }
}

/// How something moves from its previous style to a new one. No duration means immediately.
#[derive(Debug, Clone, PartialEq)]
pub struct Transition {
    pub duration: f64,
    pub curve: Curve,
}
props!(Transition { duration, curve });

impl Default for Transition {
    fn default() -> Self {
        Transition { duration: 0.0, curve: Curve::Tanh }
    }
}

/// A width or height.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Length {
    /// As large as the content.
    #[default]
    Fit,
    Points(f64),
    /// Of what is around it, from 0 to 1.
    Percent(f64),
    /// An equal share of the room that is left.
    Fill,
}

fn percent(s: &str) -> Option<f64> {
    s.strip_suffix('%')?.trim().parse().ok().filter(|p: &f64| p.is_finite()).map(|p| p / 100.0)
}

impl Leaf for Length {
    fn from_value(path: &[&str], value: &Value) -> Result<Self, PropError> {
        let length = match value {
            Value::Number(n) => Some(Length::Points(*n)),
            Value::Str(s) if s == "fill" => Some(Length::Fill),
            Value::Str(s) => percent(s).map(Length::Percent),
            _ => None,
        };
        length.ok_or_else(|| invalid(path, "a number, \"50%\" or \"fill\"", value))
    }
}

/// Only sizes in points are known here, so other changes are immediate.
impl Lerp for Length {
    fn lerp(&self, to: &Length, t: f64) -> Length {
        match (self, to) {
            (Length::Points(a), Length::Points(b)) => Length::Points(a.lerp(b, t)),
            _ => *to,
        }
    }
}

/// The smallest or largest a size can be. `Fit` is no limit, and `Fill` is not one.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Limit(pub Length);

impl Lerp for Limit {
    fn lerp(&self, to: &Limit, t: f64) -> Limit {
        Limit(self.0.lerp(&to.0, t))
    }
}

impl Leaf for Limit {
    fn from_value(path: &[&str], value: &Value) -> Result<Self, PropError> {
        let limit = Length::from_value(path, value).ok().filter(|l| *l != Length::Fill);
        limit.map(Limit).ok_or_else(|| invalid(path, "a number or \"50%\"", value))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AlignX {
    #[default]
    Left,
    Center,
    Right,
}
string_enum!(AlignX { Left = "left", Center = "center", Right = "right" });

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AlignY {
    Top,
    #[default]
    Center,
    Bottom,
}
string_enum!(AlignY { Top = "top", Center = "center", Bottom = "bottom" });

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Direction {
    #[default]
    Row,
    Column,
}
string_enum!(Direction { Row = "row", Column = "column" });

/// How the ends of a stroke look.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Cap {
    /// Straight, exactly where the stroke ends.
    #[default]
    Butt,
    /// A half circle beyond it.
    Round,
}
string_enum!(Cap { Butt = "butt", Round = "round" });
snap!(AlignX, AlignY, Direction, Transition, Cap);

/// The style of a container or text.
#[derive(Debug, Clone, PartialEq)]
pub struct Style {
    /// Sizes include the padding.
    pub width: Length,
    pub height: Length,
    pub min_width: Limit,
    pub max_width: Limit,
    /// Where the content sits, whichever direction it is laid out in.
    pub align_x: AlignX,
    pub align_y: AlignY,
    pub direction: Direction,
    /// Space between the children.
    pub gap: f64,
    /// Inside the background.
    pub padding: Edges,
    /// Outside the background.
    pub margin: Edges,
    /// Inherited, like `color`.
    pub font: Font,
    pub color: Color,
    pub background: Background,
    /// Also moves everything inside that has no transition of its own.
    pub transition: Transition,
}
props!(Style {
    width,
    height,
    min_width,
    max_width,
    align_x,
    align_y,
    direction,
    gap,
    padding,
    margin,
    font,
    color,
    background,
    transition
});
lerp!(Style {
    width,
    height,
    min_width,
    max_width,
    align_x,
    align_y,
    direction,
    gap,
    padding,
    margin,
    font,
    color,
    background,
    transition
});

impl Default for Style {
    fn default() -> Self {
        Style {
            width: Length::Fit,
            height: Length::Fit,
            min_width: Limit::default(),
            max_width: Limit::default(),
            align_x: AlignX::default(),
            align_y: AlignY::default(),
            direction: Direction::default(),
            gap: 0.0,
            padding: Edges::default(),
            margin: Edges::default(),
            font: Font::default(),
            color: Color::WHITE,
            background: Background::default(),
            transition: Transition::default(),
        }
    }
}

impl Style {
    /// What something inside a box with this style starts from.
    pub fn inherited(&self) -> Style {
        Style { font: self.font.clone(), color: self.color, transition: self.transition.clone(), ..Style::default() }
    }
}

/// A part of a circle, drawn in a container and as large as fits in it.
#[derive(Debug, Clone, PartialEq)]
pub struct Arc {
    /// Fractions of a turn, clockwise from the top.
    pub from: f64,
    pub to: f64,
    /// Inwards from the edge of the circle.
    pub thickness: f64,
    pub color: Color,
    pub cap: Cap,
    pub transition: Transition,
}
props!(Arc { from, to, thickness, color, cap, transition });
lerp!(Arc { from, to, thickness, color, cap, transition });

impl Arc {
    /// A whole circle, with what it inherits from the container it is drawn in.
    pub fn inherited(around: &Style) -> Arc {
        Arc {
            from: 0.0,
            to: 1.0,
            thickness: 2.0,
            color: around.color,
            cap: Cap::default(),
            transition: around.transition.clone(),
        }
    }
}

/// The side of the screen a window is at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Edge {
    #[default]
    Top,
    Bottom,
    Left,
    Right,
}
impl Edge {
    pub fn opposite(self) -> Edge {
        match self {
            Edge::Top => Edge::Bottom,
            Edge::Bottom => Edge::Top,
            Edge::Left => Edge::Right,
            Edge::Right => Edge::Left,
        }
    }
}
string_enum!(Edge { Top = "top", Bottom = "bottom", Left = "left", Right = "right" });

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Level {
    /// Behind normal windows (SketchyBar's default).
    #[default]
    Below,
    /// Over normal windows.
    Floating,
    /// Over the macOS menu bar too, and in its place.
    Above,
}
string_enum!(Level { Below = "below", Floating = "floating", Above = "above" });

impl Level {
    /// The CoreGraphics window level.
    pub fn window_level(self) -> i32 {
        match self {
            Level::Below => -20,
            Level::Floating => 3,
            Level::Above => 25,
        }
    }
}

/// The settings of a container that is a window of its own.
#[derive(Debug, Clone, PartialEq)]
pub struct Window {
    pub edge: Edge,
    pub level: Level,
    /// Stay on screen when switching spaces.
    pub sticky: bool,
    /// Blurs what is behind the window.
    pub blur_radius: f64,
    pub show_in_fullscreen: bool,
}
props!(Window { edge, level, sticky, blur_radius, show_in_fullscreen });

impl Default for Window {
    fn default() -> Self {
        Window {
            edge: Edge::default(),
            level: Level::default(),
            sticky: true,
            blur_radius: 0.0,
            show_in_fullscreen: false,
        }
    }
}

/// The settings of a container that is a window of its own, next to the window it is in.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Panel {
    /// Blurs what is behind the panel.
    pub blur_radius: f64,
    /// How it opens and closes.
    pub transition: Transition,
}
props!(Panel { blur_radius, transition });

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn font_parsing() {
        let base = Font::default();
        let f = Font::parse(&base, "Hack Nerd Font:Bold:17.0").unwrap();
        assert_eq!(f, Font { family: "Hack Nerd Font".into(), style: "Bold".into(), size: 17.0 });
        assert_eq!(f.spec(), "Hack Nerd Font:Bold:17");
        let g = Font::parse(&f, "::12").unwrap();
        assert_eq!((g.family.as_str(), g.style.as_str(), g.size), ("Hack Nerd Font", "Bold", 12.0));
        assert_eq!(Font::parse(&base, "A").unwrap().style, "Semibold");
        assert!(Font::parse(&base, "A:B:x").is_none() && Font::parse(&base, "A:B:nan").is_none());
        assert!(Font::parse(&base, "A:B:1:extra").is_none());
    }

    #[test]
    fn font_props() {
        let mut s = Style::default();
        s.set("font", &Value::from("Menlo:Regular:11")).unwrap();
        assert_eq!(s.font, Font { family: "Menlo".into(), style: "Regular".into(), size: 11.0 });
        s.set("font.family", &Value::from("Monaco")).unwrap();
        s.set("font.style", &Value::from("Bold")).unwrap();
        s.set("font.size", &Value::from(20.0)).unwrap();
        assert_eq!(s.font, Font { family: "Monaco".into(), style: "Bold".into(), size: 20.0 });
        assert!(s.set("font", &Value::from("a:b:c")).is_err());
        assert!(s.set("font", &Value::from(1.0)).is_err());
        assert_eq!(s.set("font.x", &Value::Nil), Err(PropError::UnknownProperty("font.x".into())));
    }

    #[test]
    fn edges() {
        let mut s = Style::default();
        s.set("padding", &Value::from(4.0)).unwrap();
        assert_eq!(s.padding, Edges { left: 4.0, right: 4.0, top: 4.0, bottom: 4.0 });
        for (i, side) in ["x", "y", "left", "right", "top", "bottom"].iter().enumerate() {
            s.set(&format!("padding.{side}"), &Value::from(i as f64)).unwrap();
        }
        assert_eq!(s.padding, Edges { left: 2.0, right: 3.0, top: 4.0, bottom: 5.0 });
        s.set("padding.x", &Value::from(9.0)).unwrap();
        assert_eq!(s.padding, Edges { left: 9.0, right: 9.0, top: 4.0, bottom: 5.0 });
        assert!(s.set("padding", &Value::from("x")).is_err());
        assert_eq!(s.set("padding.z", &Value::from(1.0)), Err(PropError::UnknownProperty("padding.z".into())));
    }

    #[test]
    fn lengths() {
        let mut s = Style::default();
        for (value, expected) in [
            (Value::from(5.0), Length::Points(5.0)),
            (Value::from("50%"), Length::Percent(0.5)),
            (Value::from("fill"), Length::Fill),
        ] {
            s.set("width", &value).unwrap();
            assert_eq!(s.width, expected);
        }
        for bad in [Value::from("x"), Value::from("x%"), Value::from("inf%"), Value::from(true)] {
            assert!(s.set("width", &bad).is_err());
        }
        s.set("max_width", &Value::from("25%")).unwrap();
        assert_eq!(s.max_width, Limit(Length::Percent(0.25)));
        let error = s.set("max_width", &Value::from("fill")).unwrap_err().to_string();
        assert_eq!(error, "invalid value for 'max_width': expected a number or \"50%\", got string");
    }

    #[test]
    fn background_visibility() {
        let mut b = Background { corner_radius: 4.0, ..Background::default() };
        assert!(!b.is_visible());
        b.border_color = Color::WHITE;
        assert!(!b.is_visible());
        b.border_width = 1.0;
        assert!(b.is_visible());
        assert!(Background { color: Color(0x01000000), ..Background::default() }.is_visible());
    }

    #[test]
    fn styles_interpolate() {
        let from = Style { width: Length::Points(10.0), ..Style::default() };
        let to = Style {
            width: Length::Points(20.0),
            height: Length::Points(20.0),
            align_x: AlignX::Right,
            gap: 10.0,
            font: Font { family: "Menlo".into(), style: "Bold".into(), size: 24.0 },
            background: Background { corner_radius: 20.0, ..Background::default() },
            transition: Transition { duration: 1.0, curve: Curve::Linear },
            ..from.clone()
        };
        let mid = from.lerp(&to, 0.5);
        assert_eq!((mid.gap, mid.width, mid.background.corner_radius), (5.0, Length::Points(15.0), 10.0));
        assert_eq!(mid.font, Font { size: 19.0, ..to.font.clone() });
        assert_eq!((mid.align_x, mid.height, &mid.transition), (AlignX::Right, to.height, &to.transition));
    }

    #[test]
    fn window_settings() {
        let mut w = Window::default();
        assert_eq!(w.level.window_level(), -20);
        w.set("level", &Value::from("above")).unwrap();
        assert_eq!(w.level.window_level(), 25);
        w.set("level", &Value::from("floating")).unwrap();
        assert_eq!(w.level.window_level(), 3);
        w.set("edge", &Value::from("left")).unwrap();
        assert_eq!(w.edge, Edge::Left);
    }
}
