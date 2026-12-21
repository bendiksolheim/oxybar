//! Dynamically typed property values and the path-based property system.
//!
//! Every style struct implements [`Prop`], so a property can be read or written by a dotted
//! path such as `label.background.color`. Lua, IPC and the animator all go through this.

use std::fmt;

use serde::Serialize;

/// A colour stored as `0xAARRGGBB`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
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

    /// Interpolates each ARGB channel independently.
    pub fn lerp(self, to: Color, t: f64) -> Color {
        let ch = |shift: u32| {
            let a = f64::from((self.0 >> shift) as u8);
            let b = f64::from((to.0 >> shift) as u8);
            ((a + (b - a) * t).round().clamp(0.0, 255.0) as u32) << shift
        };
        Color(ch(24) | ch(16) | ch(8) | ch(0))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(untagged)]
pub enum Value {
    Nil,
    Bool(bool),
    Number(f64),
    Color(Color),
    Str(String),
}

impl Value {
    pub fn type_name(&self) -> &'static str {
        match self {
            Value::Nil => "nil",
            Value::Bool(_) => "boolean",
            Value::Number(_) => "number",
            Value::Color(_) => "color",
            Value::Str(_) => "string",
        }
    }

    /// Interpolates numbers and colours; anything else snaps to `to` at the end.
    pub fn lerp(&self, to: &Value, t: f64) -> Value {
        match (self, to) {
            (Value::Number(a), Value::Number(b)) => Value::Number(a + (b - a) * t),
            (Value::Color(a), Value::Color(b)) => Value::Color(a.lerp(*b, t)),
            _ if t >= 1.0 => to.clone(),
            _ => self.clone(),
        }
    }

    /// True if [`Value::lerp`] produces intermediate values between the two.
    pub fn can_interpolate(&self, to: &Value) -> bool {
        matches!((self, to), (Value::Number(_), Value::Number(_)) | (Value::Color(_), Value::Color(_)))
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
    fn get_path(&self, path: &[&str], full: &[&str]) -> Result<Value, PropError>;

    fn set(&mut self, path: &str, value: &Value) -> Result<(), PropError> {
        let parts: Vec<&str> = path.split('.').collect();
        self.set_path(&parts, &parts, value)
    }

    fn get(&self, path: &str) -> Result<Value, PropError> {
        let parts: Vec<&str> = path.split('.').collect();
        self.get_path(&parts, &parts)
    }
}

/// A leaf property: only valid with an empty remaining path.
pub trait Leaf: Sized {
    fn from_value(current: &Self, path: &[&str], value: &Value) -> Result<Self, PropError>;
    fn to_value(&self) -> Value;
}

impl<T: Leaf> Prop for T {
    fn set_path(&mut self, path: &[&str], full: &[&str], value: &Value) -> Result<(), PropError> {
        if !path.is_empty() {
            return Err(PropError::UnknownProperty(join(full)));
        }
        *self = T::from_value(self, full, value)?;
        Ok(())
    }

    fn get_path(&self, path: &[&str], full: &[&str]) -> Result<Value, PropError> {
        if !path.is_empty() {
            return Err(PropError::UnknownProperty(join(full)));
        }
        Ok(self.to_value())
    }
}

impl Leaf for f64 {
    fn from_value(_: &Self, path: &[&str], value: &Value) -> Result<Self, PropError> {
        match value {
            Value::Number(n) => Ok(*n),
            Value::Str(s) => s.trim().parse().map_err(|_| invalid(path, "number", value)),
            _ => Err(invalid(path, "number", value)),
        }
    }
    fn to_value(&self) -> Value {
        Value::Number(*self)
    }
}

impl Leaf for bool {
    fn from_value(current: &Self, path: &[&str], value: &Value) -> Result<Self, PropError> {
        match value {
            Value::Bool(b) => Ok(*b),
            Value::Str(s) => match s.as_str() {
                "on" | "true" => Ok(true),
                "off" | "false" => Ok(false),
                "toggle" => Ok(!current),
                _ => Err(invalid(path, "boolean", value)),
            },
            _ => Err(invalid(path, "boolean", value)),
        }
    }
    fn to_value(&self) -> Value {
        Value::Bool(*self)
    }
}

impl Leaf for String {
    fn from_value(_: &Self, path: &[&str], value: &Value) -> Result<Self, PropError> {
        match value {
            Value::Str(s) => Ok(s.clone()),
            Value::Number(n) => Ok(format_number(*n)),
            _ => Err(invalid(path, "string", value)),
        }
    }
    fn to_value(&self) -> Value {
        Value::Str(self.clone())
    }
}

/// Formats integral numbers without a trailing `.0`.
pub fn format_number(n: f64) -> String {
    if n.fract() == 0.0 && n.abs() < 1e15 { format!("{}", n as i64) } else { format!("{n}") }
}

impl Leaf for Color {
    fn from_value(_: &Self, path: &[&str], value: &Value) -> Result<Self, PropError> {
        match value {
            Value::Color(c) => Ok(*c),
            Value::Number(n) if *n >= 0.0 && *n <= f64::from(u32::MAX) && n.fract() == 0.0 => Ok(Color(*n as u32)),
            Value::Str(s) => {
                let hex = s.trim().trim_start_matches("0x").trim_start_matches('#');
                u32::from_str_radix(hex, 16).map(Color).map_err(|_| invalid(path, "color", value))
            }
            _ => Err(invalid(path, "color", value)),
        }
    }
    fn to_value(&self) -> Value {
        Value::Color(*self)
    }
}

/// `None` means "dynamic" (computed from content).
impl Leaf for Option<f64> {
    fn from_value(current: &Self, path: &[&str], value: &Value) -> Result<Self, PropError> {
        match value {
            Value::Nil => Ok(None),
            Value::Str(s) if s == "dynamic" => Ok(None),
            _ => f64::from_value(&current.unwrap_or(0.0), path, value).map(Some),
        }
    }
    fn to_value(&self) -> Value {
        self.map_or(Value::Nil, Value::Number)
    }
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
                    _ => Err($crate::value::PropError::UnknownProperty($crate::value::join(full))),
                }
            }

            fn get_path(
                &self,
                path: &[&str],
                full: &[&str],
            ) -> Result<$crate::value::Value, $crate::value::PropError> {
                match path.split_first() {
                    $(Some((&stringify!($field), rest)) => self.$field.get_path(rest, full),)*
                    _ => Err($crate::value::PropError::UnknownProperty($crate::value::join(full))),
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
                _: &Self,
                path: &[&str],
                value: &$crate::value::Value,
            ) -> Result<Self, $crate::value::PropError> {
                match value {
                    $($crate::value::Value::Str(s) if s == $s => Ok($ty::$variant),)*
                    _ => Err($crate::value::invalid(path, concat!($($s, " "),*), value)),
                }
            }
            fn to_value(&self) -> $crate::value::Value {
                match self {
                    $($ty::$variant => $crate::value::Value::Str($s.to_owned()),)*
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
    fn color_channels_and_lerp() {
        let c = Color(0x80ff4000);
        assert_eq!((c.a(), c.r(), c.g(), c.b()), (0x80, 0xff, 0x40, 0x00));
        let (r, g, b, a) = c.rgba();
        assert_eq!((r, b), (1.0, 0.0));
        assert!((g - 64.0 / 255.0).abs() < 1e-9 && (a - 128.0 / 255.0).abs() < 1e-9);
        assert!(c.is_visible());
        assert!(!Color::TRANSPARENT.is_visible());
        assert_eq!(Color(0x00000000).lerp(Color(0xff00ff10), 0.5), Color(0x80008008));
        assert_eq!(Color::TRANSPARENT.lerp(Color::WHITE, 1.0), Color::WHITE);
    }

    #[test]
    fn value_lerp_and_names() {
        assert_eq!(Value::Number(0.0).lerp(&Value::Number(10.0), 0.25), Value::Number(2.5));
        assert_eq!(Value::Color(Color(0)).lerp(&Value::Color(Color(0xff000000)), 1.0), Value::Color(Color(0xff000000)));
        let a = Value::from("a");
        let b = Value::from("b");
        assert_eq!(a.lerp(&b, 0.5), a);
        assert_eq!(a.lerp(&b, 1.0), b);
        assert!(Value::from(1.0).can_interpolate(&Value::Number(2.0)));
        assert!(Value::Color(Color(1)).can_interpolate(&Value::Color(Color(2))));
        assert!(!a.can_interpolate(&b));
        let names: Vec<_> = [Value::Nil, Value::from(true), Value::from(1.0), Value::Color(Color(0)), a]
            .iter()
            .map(Value::type_name)
            .collect();
        assert_eq!(names, ["nil", "boolean", "number", "color", "string"]);
    }

    #[test]
    fn nested_set_and_get() {
        let mut o = Outer::default();
        o.set("name", &Value::from("x")).unwrap();
        o.set("name", &Value::from(3.0)).unwrap();
        assert_eq!(o.name, "3");
        o.set("color", &Value::from(f64::from(0xff112233u32))).unwrap();
        assert_eq!(o.color, Color(0xff112233));
        o.set("color", &Value::from("0xff000001")).unwrap();
        assert_eq!(o.color, Color(0xff000001));
        o.set("color", &Value::from("#ff000002")).unwrap();
        assert_eq!(o.get("color").unwrap(), Value::Color(Color(0xff000002)));
        o.set("color", &Value::Color(Color(7))).unwrap();
        assert_eq!(o.color, Color(7));
        o.set("inner.size", &Value::from(4.5)).unwrap();
        o.set("inner.size", &Value::from(" 5 ")).unwrap();
        assert_eq!(o.get("inner.size").unwrap(), Value::Number(5.0));
        o.set("inner.on", &Value::from(true)).unwrap();
        o.set("inner.on", &Value::from("toggle")).unwrap();
        assert!(!o.inner.on);
        o.set("inner.on", &Value::from("on")).unwrap();
        o.set("inner.on", &Value::from("true")).unwrap();
        assert!(o.inner.on);
        o.set("inner.on", &Value::from("off")).unwrap();
        o.set("inner.on", &Value::from("false")).unwrap();
        assert_eq!(o.get("inner.on").unwrap(), Value::Bool(false));
        o.set("width", &Value::from(10.0)).unwrap();
        assert_eq!(o.get("width").unwrap(), Value::Number(10.0));
        o.set("width", &Value::from("dynamic")).unwrap();
        assert_eq!(o.get("width").unwrap(), Value::Nil);
        o.set("width", &Value::from(1.0)).unwrap();
        o.set("width", &Value::Nil).unwrap();
        assert_eq!(o.width, None);
        o.set("mode", &Value::from("slow")).unwrap();
        assert_eq!(o.get("mode").unwrap(), Value::from("slow"));
        o.set("mode", &Value::from("fast")).unwrap();
        assert_eq!(o.get("mode").unwrap(), Value::from("fast"));
        assert_eq!(o.get("name").unwrap(), Value::from("3"));
    }

    #[test]
    fn errors() {
        let mut o = Outer::default();
        let unknown = |p: &str| PropError::UnknownProperty(p.to_owned());
        assert_eq!(o.set("nope", &Value::Nil), Err(unknown("nope")));
        assert_eq!(o.get("nope"), Err(unknown("nope")));
        assert_eq!(o.set("name.deep", &Value::Nil), Err(unknown("name.deep")));
        assert_eq!(o.get("name.deep"), Err(unknown("name.deep")));
        let bad = |p: &str, e: &'static str, g: &str| PropError::InvalidValue {
            path: p.to_owned(),
            expected: e,
            got: g.to_owned(),
        };
        assert_eq!(o.set("inner.size", &Value::from("x")), Err(bad("inner.size", "number", "string")));
        assert_eq!(o.set("inner.size", &Value::Nil), Err(bad("inner.size", "number", "nil")));
        assert_eq!(o.set("inner.on", &Value::from("maybe")), Err(bad("inner.on", "boolean", "string")));
        assert_eq!(o.set("inner.on", &Value::from(1.0)), Err(bad("inner.on", "boolean", "number")));
        assert_eq!(o.set("name", &Value::Nil), Err(bad("name", "string", "nil")));
        assert_eq!(o.set("color", &Value::from(-1.0)), Err(bad("color", "color", "number")));
        assert_eq!(o.set("color", &Value::from("zz")), Err(bad("color", "color", "string")));
        assert_eq!(o.set("color", &Value::Nil), Err(bad("color", "color", "nil")));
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
