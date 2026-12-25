//! Dynamically typed property values and the path-based property system.
//!
//! Every style struct implements [`Prop`], so Lua can set a property by a dotted path such as
//! `background.color`. [`Lerp`] is what transitions use to move from one style to another.

use std::fmt;

/// A colour stored as `0xAARRGGBB`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Color(pub u32);

impl Color {
    pub const TRANSPARENT: Color = Color(0);
    pub const WHITE: Color = Color(0xffff_ffff);

    pub fn a(self) -> u8 {
        (self.0 >> 24) as u8
    }
    pub fn r(self) -> u8 {
        (self.0 >> 16) as u8
    }
    pub fn g(self) -> u8 {
        (self.0 >> 8) as u8
    }
    pub fn b(self) -> u8 {
        self.0 as u8
    }

    /// `(r, g, b, a)` in `0.0..=1.0`.
    pub fn rgba(self) -> (f64, f64, f64, f64) {
        let f = |c: u8| f64::from(c) / 255.0;
        (f(self.r()), f(self.g()), f(self.b()), f(self.a()))
    }

    pub fn is_visible(self) -> bool {
        self.a() != 0
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Nil,
    Bool(bool),
    Number(f64),
    Str(String),
    /// Only in event data; styles are flattened to paths.
    Table(Vec<(Value, Value)>),
}

impl Value {
    pub fn type_name(&self) -> &'static str {
        match self {
            Value::Nil => "nil",
            Value::Bool(_) => "boolean",
            Value::Number(_) => "number",
            Value::Str(_) => "string",
            Value::Table(_) => "table",
        }
    }
}

impl From<&str> for Value {
    fn from(s: &str) -> Self {
        Value::Str(s.to_owned())
    }
}

impl From<f64> for Value {
    fn from(n: f64) -> Self {
        Value::Number(n)
    }
}

impl From<bool> for Value {
    fn from(b: bool) -> Self {
        Value::Bool(b)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum PropError {
    UnknownProperty(String),
    InvalidValue { path: String, expected: &'static str, got: String },
}

impl fmt::Display for PropError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PropError::UnknownProperty(p) => write!(f, "unknown property '{p}'"),
            PropError::InvalidValue { path, expected, got } => {
                write!(f, "invalid value for '{path}': expected {expected}, got {got}")
            }
        }
    }
}

impl std::error::Error for PropError {}

/// Formats a property path for error messages.
pub fn join(path: &[&str]) -> String {
    path.join(".")
}

pub fn invalid(path: &[&str], expected: &'static str, got: &Value) -> PropError {
    PropError::InvalidValue { path: join(path), expected, got: got.type_name().to_owned() }
}

/// A property tree node. `path` is relative to this node; `full` is the whole path for errors.
pub trait Prop {
    fn set_path(&mut self, path: &[&str], full: &[&str], value: &Value) -> Result<(), PropError>;

    fn set(&mut self, path: &str, value: &Value) -> Result<(), PropError> {
        let parts: Vec<&str> = path.split('.').collect();
        self.set_path(&parts, &parts, value)
    }
}

/// A leaf property: only valid with an empty remaining path.
pub trait Leaf: Sized {
    fn from_value(path: &[&str], value: &Value) -> Result<Self, PropError>;
}

impl<T: Leaf> Prop for T {
    fn set_path(&mut self, path: &[&str], full: &[&str], value: &Value) -> Result<(), PropError> {
        if !path.is_empty() {
            return Err(PropError::UnknownProperty(join(full)));
        }
        *self = T::from_value(full, value)?;
        Ok(())
    }
}

impl Leaf for f64 {
    fn from_value(path: &[&str], value: &Value) -> Result<Self, PropError> {
        match value {
            Value::Number(n) => Ok(*n),
            _ => Err(invalid(path, "number", value)),
        }
    }
}

impl Leaf for bool {
    fn from_value(path: &[&str], value: &Value) -> Result<Self, PropError> {
        match value {
            Value::Bool(b) => Ok(*b),
            _ => Err(invalid(path, "boolean", value)),
        }
    }
}

impl Leaf for String {
    fn from_value(path: &[&str], value: &Value) -> Result<Self, PropError> {
        match value {
            Value::Str(s) => Ok(s.clone()),
            Value::Number(n) => Ok(format_number(*n)),
            _ => Err(invalid(path, "string", value)),
        }
    }
}

/// Formats integral numbers without a trailing `.0`.
pub fn format_number(n: f64) -> String {
    if n.fract() == 0.0 && n.abs() < 1e15 { format!("{}", n as i64) } else { format!("{n}") }
}

/// Reads `#rrggbb` and `#rrggbbaa`, as in CSS.
fn css_color(s: &str) -> Option<Color> {
    let hex = s.strip_prefix('#').filter(|h| h.bytes().all(|b| b.is_ascii_hexdigit()))?;
    let rgba = match hex.len() {
        6 => format!("{hex}ff"),
        8 => hex.to_owned(),
        _ => return None,
    };
    u32::from_str_radix(&rgba, 16).ok().map(|c| Color(c.rotate_right(8)))
}

/// Strings are CSS colours and numbers are `0xAARRGGBB`.
impl Leaf for Color {
    fn from_value(path: &[&str], value: &Value) -> Result<Self, PropError> {
        let color = match value {
            Value::Number(n) if *n >= 0.0 && *n <= f64::from(u32::MAX) && n.fract() == 0.0 => {
                let color = Color(*n as u32);
                // `0xff0000` is a colour whose alpha was forgotten.
                if !color.is_visible() && color != Color::TRANSPARENT {
                    return Err(invalid(path, "a color with alpha, such as 0xffrrggbb", value));
                }
                Some(color)
            }
            Value::Str(s) => css_color(s),
            _ => None,
        };
        color.ok_or_else(|| invalid(path, "0xaarrggbb, \"#rrggbb\" or \"#rrggbbaa\"", value))
    }
}

/// `None` means "dynamic" (computed from content).
impl Leaf for Option<f64> {
    fn from_value(path: &[&str], value: &Value) -> Result<Self, PropError> {
        match value {
            Value::Nil => Ok(None),
            Value::Str(s) if s == "dynamic" => Ok(None),
            _ => f64::from_value(path, value).map(Some),
        }
    }
}

/// Values a transition can move between. `t` goes from 0 to 1.
pub trait Lerp {
    fn lerp(&self, to: &Self, t: f64) -> Self;
}

impl Lerp for f64 {
    fn lerp(&self, to: &f64, t: f64) -> f64 {
        self + (to - self) * t
    }
}

/// Interpolates each ARGB channel independently.
impl Lerp for Color {
    fn lerp(&self, to: &Color, t: f64) -> Color {
        let ch = |shift: u32| {
            let a = f64::from((self.0 >> shift) as u8);
            let b = f64::from((to.0 >> shift) as u8);
            (a.lerp(&b, t).round().clamp(0.0, 255.0) as u32) << shift
        };
        Color(ch(24) | ch(16) | ch(8) | ch(0))
    }
}

/// A computed size is not known here, so changing to or from one is immediate.
impl Lerp for Option<f64> {
    fn lerp(&self, to: &Option<f64>, t: f64) -> Option<f64> {
        match (self, to) {
            (Some(a), Some(b)) => Some(a.lerp(b, t)),
            _ => *to,
        }
    }
}

/// Implements [`Lerp`] for a struct whose fields all implement [`Lerp`].
#[macro_export]
macro_rules! lerp {
    ($ty:ident { $($field:ident),* $(,)? }) => {
        impl $crate::value::Lerp for $ty {
            fn lerp(&self, to: &Self, t: f64) -> Self {
                $ty { $($field: self.$field.lerp(&to.$field, t)),* }
            }
        }
    };
}

/// Implements [`Lerp`] for types with nothing in between: they change immediately.
#[macro_export]
macro_rules! snap {
    ($($ty:ty),* $(,)?) => {
        $(impl $crate::value::Lerp for $ty {
            fn lerp(&self, to: &Self, _: f64) -> Self {
                to.clone()
            }
        })*
    };
}

/// Implements [`Prop`] for a struct whose fields all implement [`Prop`].
#[macro_export]
macro_rules! props {
    ($ty:ty { $($field:ident),* $(,)? }) => {
        impl $crate::value::Prop for $ty {
            fn set_path(
                &mut self,
                path: &[&str],
                full: &[&str],
                value: &$crate::value::Value,
            ) -> Result<(), $crate::value::PropError> {
                match path.split_first() {
                    $(Some((&stringify!($field), rest)) => self.$field.set_path(rest, full, value),)*
                    Some(_) => Err($crate::value::PropError::UnknownProperty($crate::value::join(full))),
                    None => Err($crate::value::invalid(full, "table", value)),
                }
            }
        }
    };
}

/// Implements [`Leaf`] for a fieldless enum parsed from fixed strings.
#[macro_export]
macro_rules! string_enum {
    ($ty:ident { $($variant:ident = $s:literal),* $(,)? }) => {
        impl $crate::value::Leaf for $ty {
            fn from_value(
                path: &[&str],
                value: &$crate::value::Value,
            ) -> Result<Self, $crate::value::PropError> {
                match value {
                    $($crate::value::Value::Str(s) if s == $s => Ok($ty::$variant),)*
                    _ => Err($crate::value::invalid(path, concat!($($s, " "),*), value)),
                }
            }
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, Default, PartialEq)]
    struct Inner {
        size: f64,
        on: bool,
    }
    props!(Inner { size, on });

    #[derive(Debug, Default, PartialEq)]
    struct Outer {
        name: String,
        color: Color,
        width: Option<f64>,
        inner: Inner,
        mode: Mode,
    }
    props!(Outer { name, color, width, inner, mode });

    #[derive(Debug, Default, PartialEq, Clone, Copy)]
    enum Mode {
        #[default]
        Fast,
        Slow,
    }
    string_enum!(Mode { Fast = "fast", Slow = "slow" });

    #[test]
    fn color_channels() {
        let c = Color(0x80ff4000);
        assert_eq!((c.a(), c.r(), c.g(), c.b()), (0x80, 0xff, 0x40, 0x00));
        let (r, g, b, a) = c.rgba();
        assert_eq!((r, b), (1.0, 0.0));
        assert!((g - 64.0 / 255.0).abs() < 1e-9 && (a - 128.0 / 255.0).abs() < 1e-9);
        assert!(c.is_visible());
        assert!(!Color::TRANSPARENT.is_visible());
    }

    #[test]
    fn interpolation() {
        assert_eq!(0.0.lerp(&10.0, 0.25), 2.5);
        assert_eq!(Color(0x00000000).lerp(&Color(0xff00ff10), 0.5), Color(0x80008008));
        assert_eq!(Color::TRANSPARENT.lerp(&Color::WHITE, 1.0), Color::WHITE);
        assert_eq!(Some(1.0).lerp(&Some(3.0), 0.5), Some(2.0));
        assert_eq!(Some(1.0).lerp(&None, 0.0), None);
        assert_eq!(None.lerp(&Some(3.0), 0.0), Some(3.0));
    }

    #[test]
    fn type_names() {
        let names = [Value::Nil, Value::from(true), Value::from(1.0), Value::from("a"), Value::Table(vec![])]
            .map(|v| v.type_name());
        assert_eq!(names, ["nil", "boolean", "number", "string", "table"]);
    }

    #[test]
    fn nested_set() {
        let mut o = Outer::default();
        o.set("name", &Value::from("x")).unwrap();
        assert_eq!(o.name, "x");
        o.set("name", &Value::from(3.0)).unwrap();
        assert_eq!(o.name, "3");
        o.set("color", &Value::from(f64::from(0xff112233u32))).unwrap();
        assert_eq!(o.color, Color(0xff112233));
        o.set("color", &Value::from("#ff0010")).unwrap();
        assert_eq!(o.color, Color(0xffff0010));
        o.set("color", &Value::from("#FF001080")).unwrap();
        assert_eq!(o.color, Color(0x80ff0010));
        o.set("color", &Value::from(0.0)).unwrap();
        assert_eq!(o.color, Color::TRANSPARENT);
        o.set("inner.size", &Value::from(4.5)).unwrap();
        o.set("inner.on", &Value::from(true)).unwrap();
        assert_eq!(o.inner, Inner { size: 4.5, on: true });
        o.set("width", &Value::from(10.0)).unwrap();
        assert_eq!(o.width, Some(10.0));
        o.set("width", &Value::from("dynamic")).unwrap();
        assert_eq!(o.width, None);
        o.set("width", &Value::from(1.0)).unwrap();
        o.set("width", &Value::Nil).unwrap();
        assert_eq!(o.width, None);
        o.set("mode", &Value::from("slow")).unwrap();
        assert_eq!(o.mode, Mode::Slow);
        o.set("mode", &Value::from("fast")).unwrap();
        assert_eq!(o.mode, Mode::Fast);
    }

    #[test]
    fn errors() {
        let mut o = Outer::default();
        let unknown = |p: &str| PropError::UnknownProperty(p.to_owned());
        assert_eq!(o.set("nope", &Value::Nil), Err(unknown("nope")));
        assert_eq!(o.set("inner.nope", &Value::Nil), Err(unknown("inner.nope")));
        assert_eq!(o.set("name.deep", &Value::Nil), Err(unknown("name.deep")));
        let bad = |p: &str, e: &'static str, g: &str| PropError::InvalidValue {
            path: p.to_owned(),
            expected: e,
            got: g.to_owned(),
        };
        assert_eq!(o.set("inner", &Value::from(1.0)), Err(bad("inner", "table", "number")));
        assert_eq!(o.set("inner.size", &Value::from("5")), Err(bad("inner.size", "number", "string")));
        assert_eq!(o.set("inner.size", &Value::Nil), Err(bad("inner.size", "number", "nil")));
        assert_eq!(o.set("inner.on", &Value::from("on")), Err(bad("inner.on", "boolean", "string")));
        assert_eq!(o.set("name", &Value::Nil), Err(bad("name", "string", "nil")));
        let color = "0xaarrggbb, \"#rrggbb\" or \"#rrggbbaa\"";
        assert_eq!(o.set("color", &Value::from(-1.0)), Err(bad("color", color, "number")));
        assert_eq!(o.set("color", &Value::Nil), Err(bad("color", color, "nil")));
        for s in ["zz", "#zzzzzz", "#fff", "#+f0000", "ff0000", "0xffff0000"] {
            assert_eq!(o.set("color", &Value::from(s)), Err(bad("color", color, "string")), "{s}");
        }
        let forgotten = bad("color", "a color with alpha, such as 0xffrrggbb", "number");
        assert_eq!(o.set("color", &Value::from(f64::from(0xff0000))), Err(forgotten));
        assert_eq!(o.set("mode", &Value::from("x")), Err(bad("mode", "fast slow ", "string")));
        let msg = bad("a", "number", "nil").to_string();
        assert_eq!(msg, "invalid value for 'a': expected number, got nil");
        assert_eq!(unknown("b").to_string(), "unknown property 'b'");
    }

    #[test]
    fn number_formatting() {
        assert_eq!(format_number(3.0), "3");
        assert_eq!(format_number(3.5), "3.5");
        assert_eq!(format_number(1e20), "100000000000000000000");
    }
}
