//! The bar's data model: global bar style, the item template and the ordered item list.

use serde::Serialize;

use crate::style::{BarStyle, ItemStyle};
use crate::value::{Prop, PropError, Value};

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum ItemKind {
    Item,
    /// A background drawn behind a run of member items.
    Bracket {
        members: Vec<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Item {
    pub name: String,
    pub kind: ItemKind,
    pub style: ItemStyle,
}

/// What a property path is applied to.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
pub enum Target {
    Bar,
    Default,
    Item(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum ModelError {
    Prop(PropError),
    DuplicateItem(String),
    NoSuchItem(String),
}

impl std::fmt::Display for ModelError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ModelError::Prop(e) => e.fmt(f),
            ModelError::DuplicateItem(n) => write!(f, "item '{n}' already exists"),
            ModelError::NoSuchItem(n) => write!(f, "no item named '{n}'"),
        }
    }
}

impl std::error::Error for ModelError {}

impl From<PropError> for ModelError {
    fn from(e: PropError) -> Self {
        ModelError::Prop(e)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Model {
    pub bar: BarStyle,
    pub defaults: ItemStyle,
    pub items: Vec<Item>,
}

impl Model {
    pub fn item(&self, name: &str) -> Option<&Item> {
        self.items.iter().find(|i| i.name == name)
    }

    /// Adds an item using the current defaults as its starting style.
    pub fn add(&mut self, name: &str, kind: ItemKind) -> Result<(), ModelError> {
        if self.item(name).is_some() {
            return Err(ModelError::DuplicateItem(name.to_owned()));
        }
        let mut style = self.defaults.clone();
        if let ItemKind::Bracket { .. } = kind {
            // A bracket has no text of its own and draws its background by default.
            style.icon.drawing = false;
            style.label.drawing = false;
            style.background.drawing = true;
        }
        self.items.push(Item { name: name.to_owned(), kind, style });
        Ok(())
    }

    pub fn remove(&mut self, name: &str) -> Result<(), ModelError> {
        let before = self.items.len();
        self.items.retain(|i| i.name != name);
        if self.items.len() == before {
            return Err(ModelError::NoSuchItem(name.to_owned()));
        }
        Ok(())
    }

    fn target_mut(&mut self, target: &Target) -> Result<&mut dyn Prop, ModelError> {
        match target {
            Target::Bar => Ok(&mut self.bar),
            Target::Default => Ok(&mut self.defaults),
            Target::Item(name) => self
                .items
                .iter_mut()
                .find(|i| &i.name == name)
                .map(|i| &mut i.style as &mut dyn Prop)
                .ok_or_else(|| ModelError::NoSuchItem(name.clone())),
        }
    }

    pub fn set(&mut self, target: &Target, path: &str, value: &Value) -> Result<(), ModelError> {
        Ok(self.target_mut(target)?.set(path, value)?)
    }

    pub fn get(&mut self, target: &Target, path: &str) -> Result<Value, ModelError> {
        Ok(self.target_mut(target)?.get(path)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::value::Color;

    #[test]
    fn add_uses_defaults() {
        let mut m = Model::default();
        m.set(&Target::Default, "label.color", &Value::from("0xff00ff00")).unwrap();
        m.add("a", ItemKind::Item).unwrap();
        assert_eq!(m.item("a").unwrap().style.label.color, Color(0xff00ff00));
        assert_eq!(m.add("a", ItemKind::Item), Err(ModelError::DuplicateItem("a".into())));
        m.add("b", ItemKind::Bracket { members: vec!["a".into()] }).unwrap();
        let b = &m.item("b").unwrap().style;
        assert!(b.background.drawing && !b.icon.drawing && !b.label.drawing);
        assert!(m.item("c").is_none());
    }

    #[test]
    fn set_get_remove() {
        let mut m = Model::default();
        m.add("a", ItemKind::Item).unwrap();
        let a = Target::Item("a".into());
        m.set(&a, "width", &Value::from(5.0)).unwrap();
        assert_eq!(m.get(&a, "width").unwrap(), Value::Number(5.0));
        m.set(&Target::Bar, "height", &Value::from(40.0)).unwrap();
        assert_eq!(m.get(&Target::Bar, "height").unwrap(), Value::Number(40.0));
        assert_eq!(m.get(&Target::Default, "width").unwrap(), Value::Nil);
        let missing = Target::Item("z".into());
        assert_eq!(m.set(&missing, "width", &Value::Nil), Err(ModelError::NoSuchItem("z".into())));
        let err = m.set(&a, "nope", &Value::Nil).unwrap_err();
        assert_eq!(err.to_string(), "unknown property 'nope'");
        assert_eq!(ModelError::DuplicateItem("x".into()).to_string(), "item 'x' already exists");
        assert_eq!(ModelError::NoSuchItem("x".into()).to_string(), "no item named 'x'");
        m.remove("a").unwrap();
        assert_eq!(m.remove("a"), Err(ModelError::NoSuchItem("a".into())));
    }
}
