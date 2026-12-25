//! Style properties for the bar, groups, widgets, texts, backgrounds and popups.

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
            font.size = size.trim().parse().ok()?;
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

/// Space on the left and right. Set with one number for both, or with `left` and `right`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Edges {
    pub left: f64,
    pub right: f64,
}
lerp!(Edges { left, right });

impl Edges {
    pub fn total(self) -> f64 {
        self.left + self.right
    }
}

impl Prop for Edges {
    fn set_path(&mut self, path: &[&str], full: &[&str], value: &Value) -> Result<(), PropError> {
        match path.split_first() {
            None => {
                let both = f64::from_value(full, value)?;
                *self = Edges { left: both, right: both };
                Ok(())
            }
            Some((&"left", rest)) => self.left.set_path(rest, full, value),
            Some((&"right", rest)) => self.right.set_path(rest, full, value),
            _ => Err(PropError::UnknownProperty(join(full))),
        }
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

/// How a widget moves from its previous view to a new one. No duration means immediately.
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

#[derive(Debug, Clone, PartialEq)]
pub struct TextStyle {
    pub font: Font,
    pub color: Color,
    /// Inside the text's background.
    pub padding: Edges,
    pub y_offset: f64,
    /// Fixed width of the text itself; `None` means measured.
    pub width: Option<f64>,
    /// Height of the background; `None` means as high as the widget.
    pub height: Option<f64>,
    pub align: Align,
    pub background: Background,
}
props!(TextStyle { font, color, padding, y_offset, width, height, align, background });
lerp!(TextStyle { font, color, padding, y_offset, width, height, align, background });

impl TextStyle {
    /// The default style with an inherited font and colour.
    pub fn inherit(font: &Font, color: Color) -> TextStyle {
        TextStyle {
            font: font.clone(),
            color,
            padding: Edges::default(),
            y_offset: 0.0,
            width: None,
            height: None,
            align: Align::Left,
            background: Background::default(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
}
snap!(Align, Transition);
string_enum!(Align { Left = "left", Center = "center", Right = "right" });

impl Align {
    /// Offset of content of width `content` inside a box of width `outer`.
    pub fn offset(self, outer: f64, content: f64) -> f64 {
        match self {
            Align::Left => 0.0,
            Align::Center => ((outer - content) / 2.0).max(0.0),
            Align::Right => (outer - content).max(0.0),
        }
    }
}

/// Where an item sits. Not a property: `oxybar.bar` decides it from the item's place in the tree.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Position {
    Left,
    #[default]
    Right,
    Center,
    /// Left of the notch, growing leftward (`notch_left` in Lua).
    CenterLeft,
    /// Right of the notch, growing rightward (`notch_right` in Lua).
    CenterRight,
    /// A child of another item's popup.
    Popup(String),
}

/// Which displays something is shown on. A display number is a 1-based arrangement index.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DisplaySel {
    #[default]
    All,
    Main,
    Active,
    Index(usize),
}

impl DisplaySel {
    pub fn matches(&self, arrangement: usize, is_main: bool, is_active: bool) -> bool {
        match self {
            DisplaySel::All => true,
            DisplaySel::Main => is_main,
            DisplaySel::Active => is_active,
            DisplaySel::Index(n) => *n == arrangement,
        }
    }
}

impl Leaf for DisplaySel {
    fn from_value(path: &[&str], value: &Value) -> Result<Self, PropError> {
        match value {
            Value::Number(n) if *n >= 1.0 && n.fract() == 0.0 => Ok(DisplaySel::Index(*n as usize)),
            Value::Str(s) if s == "all" => Ok(DisplaySel::All),
            Value::Str(s) if s == "main" => Ok(DisplaySel::Main),
            Value::Str(s) if s == "active" => Ok(DisplaySel::Active),
            _ => Err(invalid(path, "all|main|active|<display number>", value)),
        }
    }
}

/// Popups are not in the Lua API yet, so nothing sets these outside the core.
#[derive(Debug, Clone, PartialEq)]
pub struct PopupStyle {
    pub open: bool,
    pub horizontal: bool,
    pub align: Align,
    pub y_offset: f64,
    /// Height of each row; `0` uses the bar height.
    pub height: f64,
    pub blur_radius: f64,
    pub topmost: bool,
    pub background: Background,
}

impl Default for PopupStyle {
    fn default() -> Self {
        PopupStyle {
            open: false,
            horizontal: false,
            align: Align::Left,
            y_offset: 0.0,
            height: 0.0,
            blur_radius: 0.0,
            topmost: true,
            background: Background::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct WidgetStyle {
    /// Fixed width, padding included; `None` means computed from content.
    pub width: Option<f64>,
    /// `None` means as high as the group or bar around it.
    pub height: Option<f64>,
    /// Where the content sits inside a fixed width.
    pub align: Align,
    /// Space between pieces of content.
    pub gap: f64,
    /// Inside the background.
    pub padding: Edges,
    /// Outside the background.
    pub margin: Edges,
    pub y_offset: f64,
    /// Inherited by the content, like `color`.
    pub font: Font,
    pub color: Color,
    pub background: Background,
    pub transition: Transition,
}

impl WidgetStyle {
    /// The default style with an inherited font and colour.
    pub fn inherit(font: &Font, color: Color) -> WidgetStyle {
        WidgetStyle { font: font.clone(), color, ..WidgetStyle::default() }
    }
}
props!(WidgetStyle { width, height, align, gap, padding, margin, y_offset, font, color, background, transition });
lerp!(WidgetStyle { width, height, align, gap, padding, margin, y_offset, font, color, background, transition });

#[derive(Debug, Clone, PartialEq, Default)]
pub struct GroupStyle {
    /// `None` means as high as the group or bar around it.
    pub height: Option<f64>,
    /// Inside the background.
    pub padding: Edges,
    /// Outside the background.
    pub margin: Edges,
    /// Space between the widgets and groups inside, on top of their margins.
    pub gap: f64,
    /// Moves everything inside too.
    pub y_offset: f64,
    /// Inherited by the widgets inside, like `color`.
    pub font: Font,
    pub color: Color,
    pub background: Background,
}

impl GroupStyle {
    /// The default style with an inherited font and colour.
    pub fn inherit(font: &Font, color: Color) -> GroupStyle {
        GroupStyle { font: font.clone(), color, ..GroupStyle::default() }
    }
}
props!(GroupStyle { height, padding, margin, gap, y_offset, font, color, background });

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BarPosition {
    #[default]
    Top,
    Bottom,
}
string_enum!(BarPosition { Top = "top", Bottom = "bottom" });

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

/// The bar's own background, which always fills the bar.
#[derive(Debug, Clone, PartialEq)]
pub struct BarBackground {
    pub color: Color,
    pub border_color: Color,
    pub border_width: f64,
    pub corner_radius: f64,
    /// Blurs what is behind the bar.
    pub blur_radius: f64,
}
props!(BarBackground { color, border_color, border_width, corner_radius, blur_radius });

impl Default for BarBackground {
    fn default() -> Self {
        BarBackground {
            color: Color(0x44000000),
            border_color: Color::TRANSPARENT,
            border_width: 0.0,
            corner_radius: 0.0,
            blur_radius: 0.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct BarStyle {
    pub height: f64,
    pub padding: Edges,
    /// Between the bar and the sides of the screen.
    pub margin: Edges,
    /// Space between the widgets and groups in a region, on top of their margins.
    pub gap: f64,
    pub y_offset: f64,
    /// Inherited by groups and widgets, like `color`.
    pub font: Font,
    pub color: Color,
    pub background: BarBackground,
}
props!(BarStyle { height, padding, margin, gap, y_offset, font, color, background });

impl Default for BarStyle {
    fn default() -> Self {
        BarStyle {
            height: 25.0,
            padding: Edges::default(),
            margin: Edges::default(),
            gap: 0.0,
            y_offset: 0.0,
            font: Font::default(),
            color: Color::WHITE,
            background: BarBackground::default(),
        }
    }
}

/// The bar's settings, with everything visual in `style`.
#[derive(Debug, Clone, PartialEq)]
pub struct Bar {
    pub position: BarPosition,
    pub notch_width: f64,
    pub level: Level,
    pub sticky: bool,
    pub show_in_fullscreen: bool,
    pub display: DisplaySel,
    pub style: BarStyle,
}
props!(Bar { position, notch_width, level, sticky, show_in_fullscreen, display, style });

impl Default for Bar {
    fn default() -> Self {
        Bar {
            position: BarPosition::Top,
            notch_width: 200.0,
            level: Level::Below,
            sticky: true,
            show_in_fullscreen: false,
            display: DisplaySel::All,
            style: BarStyle::default(),
        }
    }
}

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
        assert!(Font::parse(&base, "A:B:x").is_none());
        assert!(Font::parse(&base, "A:B:1:extra").is_none());
    }

    #[test]
    fn font_props() {
        let mut s = GroupStyle::default();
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
        let mut s = WidgetStyle::default();
        s.set("padding", &Value::from(4.0)).unwrap();
        assert_eq!(s.padding, Edges { left: 4.0, right: 4.0 });
        s.set("padding.left", &Value::from(1.0)).unwrap();
        s.set("padding.right", &Value::from(2.0)).unwrap();
        assert_eq!(s.padding.total(), 3.0);
        assert!(s.set("padding", &Value::from("x")).is_err());
        assert_eq!(s.set("padding.top", &Value::from(1.0)), Err(PropError::UnknownProperty("padding.top".into())));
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
        let from = WidgetStyle::default();
        let to = WidgetStyle {
            align: Align::Right,
            gap: 10.0,
            margin: Edges { left: 2.0, right: 4.0 },
            font: Font { family: "Menlo".into(), style: "Bold".into(), size: 24.0 },
            height: Some(20.0),
            background: Background { corner_radius: 20.0, ..Background::default() },
            transition: Transition { duration: 1.0, curve: Curve::Linear },
            ..from.clone()
        };
        let mid = from.lerp(&to, 0.5);
        assert_eq!((mid.gap, mid.margin.right, mid.background.corner_radius), (5.0, 2.0, 10.0));
        assert_eq!(mid.font, Font { size: 19.0, ..to.font.clone() });
        assert_eq!((mid.align, mid.height, &mid.transition), (Align::Right, Some(20.0), &to.transition));
    }

    #[test]
    fn align_offsets() {
        assert_eq!(Align::Left.offset(100.0, 40.0), 0.0);
        assert_eq!(Align::Center.offset(100.0, 40.0), 30.0);
        assert_eq!(Align::Right.offset(100.0, 40.0), 60.0);
        assert_eq!(Align::Right.offset(10.0, 40.0), 0.0);
        assert_eq!(Align::Center.offset(10.0, 40.0), 0.0);
    }

    #[test]
    fn display_selection() {
        let mut b = Bar::default();
        for (input, expected) in [
            (Value::from("all"), DisplaySel::All),
            (Value::from("main"), DisplaySel::Main),
            (Value::from("active"), DisplaySel::Active),
            (Value::from(2.0), DisplaySel::Index(2)),
        ] {
            b.set("display", &input).unwrap();
            assert_eq!(b.display, expected);
        }
        for bad in [Value::from("1,2"), Value::from("x"), Value::from(0.0), Value::from(1.5), Value::Nil] {
            assert!(b.set("display", &bad).is_err());
        }
        assert!(DisplaySel::All.matches(2, false, false));
        assert!(DisplaySel::Main.matches(2, true, false));
        assert!(!DisplaySel::Main.matches(1, false, true));
        assert!(DisplaySel::Active.matches(1, false, true));
        assert!(DisplaySel::Index(2).matches(2, false, false));
        assert!(!DisplaySel::Index(2).matches(1, true, true));
    }

    #[test]
    fn bar_props() {
        let mut b = Bar::default();
        assert_eq!(b.level.window_level(), -20);
        b.set("level", &Value::from("above")).unwrap();
        assert_eq!(b.level.window_level(), 25);
        b.set("level", &Value::from("floating")).unwrap();
        assert_eq!(b.level.window_level(), 3);
        b.set("position", &Value::from("bottom")).unwrap();
        assert_eq!(b.position, BarPosition::Bottom);
        b.set("style.background.color", &Value::from(f64::from(0xff000000u32))).unwrap();
        assert_eq!(b.style.background.color, Color(0xff000000));
        assert!(b.set("style.background.height", &Value::from(1.0)).is_err());
    }
}
