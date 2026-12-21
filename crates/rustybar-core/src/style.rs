//! Style properties for the bar, items, texts, backgrounds and popups.

use crate::value::{Color, Leaf, Prop, PropError, Value, invalid, join};
use crate::{props, string_enum};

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

    fn get_path(&self, path: &[&str], full: &[&str]) -> Result<Value, PropError> {
        match path.split_first() {
            None => Ok(Value::Str(self.spec())),
            Some((&"family", rest)) => self.family.get_path(rest, full),
            Some((&"style", rest)) => self.style.get_path(rest, full),
            Some((&"size", rest)) => self.size.get_path(rest, full),
            _ => Err(PropError::UnknownProperty(join(full))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Background {
    pub drawing: bool,
    pub color: Color,
    pub border_color: Color,
    pub border_width: f64,
    pub corner_radius: f64,
    /// `0` means the full height of the containing row.
    pub height: f64,
    pub y_offset: f64,
}
props!(Background { drawing, color, border_color, border_width, corner_radius, height, y_offset });

#[derive(Debug, Clone, PartialEq)]
pub struct Text {
    pub drawing: bool,
    pub string: String,
    pub font: Font,
    pub color: Color,
    pub padding_left: f64,
    pub padding_right: f64,
    pub y_offset: f64,
    /// Fixed width of the text itself; `None` means measured.
    pub width: Option<f64>,
    pub align: Align,
    pub background: Background,
}
props!(Text { drawing, string, font, color, padding_left, padding_right, y_offset, width, align, background });

impl Default for Text {
    fn default() -> Self {
        Text {
            drawing: true,
            string: String::new(),
            font: Font::default(),
            color: Color::WHITE,
            padding_left: 0.0,
            padding_right: 0.0,
            y_offset: 0.0,
            width: None,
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

/// Where an item sits. Not a property: `rustybar.bar` decides it from the item's place in the tree.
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

    fn to_value(&self) -> Value {
        match self {
            DisplaySel::All => Value::from("all"),
            DisplaySel::Main => Value::from("main"),
            DisplaySel::Active => Value::from("active"),
            DisplaySel::Index(n) => Value::Number(*n as f64),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PopupStyle {
    pub drawing: bool,
    pub horizontal: bool,
    pub align: Align,
    pub y_offset: f64,
    /// Height of each row; `0` uses the bar height.
    pub height: f64,
    pub blur_radius: f64,
    pub topmost: bool,
    pub background: Background,
}
props!(PopupStyle { drawing, horizontal, align, y_offset, height, blur_radius, topmost, background });

impl Default for PopupStyle {
    fn default() -> Self {
        PopupStyle {
            drawing: false,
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

#[derive(Debug, Clone, PartialEq)]
pub struct ItemStyle {
    pub drawing: bool,
    /// Set by `rustybar.bar`; not a property.
    pub position: Position,
    /// Fixed item width; `None` means computed from content.
    pub width: Option<f64>,
    pub align: Align,
    pub padding_left: f64,
    pub padding_right: f64,
    pub y_offset: f64,
    pub display: DisplaySel,
    /// Mission Control index of the space this item represents, `0` for none.
    pub space: f64,
    pub icon: Text,
    pub label: Text,
    pub background: Background,
    pub popup: PopupStyle,
}
props!(ItemStyle {
    drawing,
    width,
    align,
    padding_left,
    padding_right,
    y_offset,
    display,
    space,
    icon,
    label,
    background,
    popup
});

impl Default for ItemStyle {
    fn default() -> Self {
        ItemStyle {
            drawing: true,
            position: Position::Right,
            width: None,
            align: Align::Left,
            padding_left: 0.0,
            padding_right: 0.0,
            y_offset: 0.0,
            display: DisplaySel::All,
            space: 0.0,
            icon: Text::default(),
            label: Text::default(),
            background: Background::default(),
            popup: PopupStyle::default(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BarPosition {
    #[default]
    Top,
    Bottom,
}
string_enum!(BarPosition { Top = "top", Bottom = "bottom" });

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Topmost {
    /// Below normal windows (SketchyBar's default).
    #[default]
    Off,
    /// Floating window level.
    Window,
    /// Above the native menu bar.
    On,
}
string_enum!(Topmost { Off = "off", Window = "window", On = "on" });

impl Topmost {
    /// The CoreGraphics window level.
    pub fn level(self) -> i32 {
        match self {
            Topmost::Off => -20,
            Topmost::Window => 3,
            Topmost::On => 25,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct BarStyle {
    pub hidden: bool,
    pub position: BarPosition,
    pub height: f64,
    pub color: Color,
    pub border_color: Color,
    pub border_width: f64,
    pub corner_radius: f64,
    pub blur_radius: f64,
    pub margin: f64,
    pub y_offset: f64,
    pub padding_left: f64,
    pub padding_right: f64,
    pub notch_width: f64,
    pub topmost: Topmost,
    pub sticky: bool,
    pub show_in_fullscreen: bool,
    pub display: DisplaySel,
}
props!(BarStyle {
    hidden,
    position,
    height,
    color,
    border_color,
    border_width,
    corner_radius,
    blur_radius,
    margin,
    y_offset,
    padding_left,
    padding_right,
    notch_width,
    topmost,
    sticky,
    show_in_fullscreen,
    display
});

impl Default for BarStyle {
    fn default() -> Self {
        BarStyle {
            hidden: false,
            position: BarPosition::Top,
            height: 25.0,
            color: Color(0x44000000),
            border_color: Color::TRANSPARENT,
            border_width: 0.0,
            corner_radius: 0.0,
            blur_radius: 0.0,
            margin: 0.0,
            y_offset: 0.0,
            padding_left: 0.0,
            padding_right: 0.0,
            notch_width: 200.0,
            topmost: Topmost::Off,
            sticky: true,
            show_in_fullscreen: false,
            display: DisplaySel::All,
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
        let mut t = Text::default();
        t.set("font", &Value::from("Menlo:Regular:11")).unwrap();
        assert_eq!(t.get("font").unwrap(), Value::from("Menlo:Regular:11"));
        t.set("font.family", &Value::from("Monaco")).unwrap();
        t.set("font.style", &Value::from("Bold")).unwrap();
        t.set("font.size", &Value::from(20.0)).unwrap();
        assert_eq!(t.get("font.family").unwrap(), Value::from("Monaco"));
        assert_eq!(t.get("font.style").unwrap(), Value::from("Bold"));
        assert_eq!(t.get("font.size").unwrap(), Value::from(20.0));
        assert!(t.set("font", &Value::from("a:b:c")).is_err());
        assert!(t.set("font", &Value::from(1.0)).is_err());
        assert_eq!(t.set("font.x", &Value::Nil), Err(PropError::UnknownProperty("font.x".into())));
        assert_eq!(t.get("font.x"), Err(PropError::UnknownProperty("font.x".into())));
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
    fn position_is_not_a_property() {
        let mut s = ItemStyle::default();
        assert_eq!(s.position, Position::Right);
        assert_eq!(s.get("position"), Err(PropError::UnknownProperty("position".into())));
        assert!(s.set("position", &Value::from("left")).is_err());
    }

    #[test]
    fn display_selection() {
        let mut s = ItemStyle::default();
        for (input, expected) in [
            (Value::from("all"), DisplaySel::All),
            (Value::from("main"), DisplaySel::Main),
            (Value::from("active"), DisplaySel::Active),
            (Value::from(2.0), DisplaySel::Index(2)),
        ] {
            s.set("display", &input).unwrap();
            assert_eq!(s.display, expected);
            assert_eq!(DisplaySel::from_value(&[], &s.get("display").unwrap()), Ok(expected));
        }
        for bad in [Value::from("1,2"), Value::from("x"), Value::from(0.0), Value::from(1.5), Value::Nil] {
            assert!(s.set("display", &bad).is_err());
        }
        assert!(DisplaySel::All.matches(2, false, false));
        assert!(DisplaySel::Main.matches(2, true, false));
        assert!(!DisplaySel::Main.matches(1, false, true));
        assert!(DisplaySel::Active.matches(1, false, true));
        assert!(DisplaySel::Index(2).matches(2, false, false));
        assert!(!DisplaySel::Index(2).matches(1, true, true));
    }

    #[test]
    fn defaults_and_bar_props() {
        let mut b = BarStyle::default();
        assert_eq!(b.topmost.level(), -20);
        b.set("topmost", &Value::from("on")).unwrap();
        assert_eq!(b.topmost.level(), 25);
        b.set("topmost", &Value::from("window")).unwrap();
        assert_eq!(b.topmost.level(), 3);
        b.set("position", &Value::from("bottom")).unwrap();
        assert_eq!(b.position, BarPosition::Bottom);
        b.set("color", &Value::from(f64::from(0xff000000u32))).unwrap();
        assert_eq!(b.get("color").unwrap(), Value::Color(Color(0xff000000)));
        let p = PopupStyle::default();
        assert!(!p.drawing && p.topmost);
        assert_eq!(b.get("position").unwrap(), Value::from("bottom"));
        assert_eq!(b.get("topmost").unwrap(), Value::from("window"));
        let mut i = ItemStyle::default();
        assert_eq!(i.get("align").unwrap(), Value::from("left"));
        assert_eq!(i.get("popup.drawing").unwrap(), Value::from(false));
        assert!(i.get("popup.nope").is_err());
        assert!(i.set("popup.nope", &Value::Nil).is_err());
        i.set("popup.background.color", &Value::from("0xff00ff00")).unwrap();
        i.set("label.background.corner_radius", &Value::from(4.0)).unwrap();
        assert_eq!(i.popup.background.color, Color(0xff00ff00));
        assert_eq!(i.label.background.corner_radius, 4.0);
        assert!(i.drawing && i.label.drawing && i.icon.drawing);
    }
}
