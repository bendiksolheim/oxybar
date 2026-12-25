//! The bar's data model: the bar, its groups, and the ordered item list.

use crate::style::{Bar, DisplaySel, GroupStyle, PopupStyle, Position};
use crate::view::View;

/// A placed widget.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Item {
    pub name: String,
    pub position: Position,
    pub display: DisplaySel,
    /// The groups around it, from the outside in, as indices into [`Model::groups`]. Items in
    /// the same group are next to each other.
    pub groups: Vec<usize>,
    /// What is on screen now, which is between two views during a transition. `None` is hidden.
    pub view: Option<View>,
    pub popup: PopupStyle,
}

/// An `oxybar.group`: a box around the items that name it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Group {
    pub name: String,
    pub style: GroupStyle,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Model {
    pub bar: Bar,
    /// In screen order within each region.
    pub items: Vec<Item>,
    /// Outer groups come before the groups inside them, so they are drawn behind.
    pub groups: Vec<Group>,
}

impl Model {
    pub fn item(&self, name: &str) -> Option<&Item> {
        self.items.iter().find(|i| i.name == name)
    }

    pub fn item_mut(&mut self, name: &str) -> Option<&mut Item> {
        self.items.iter_mut().find(|i| i.name == name)
    }

    /// Adds an item. Names are unique.
    pub fn add(&mut self, item: Item) -> Result<(), String> {
        if self.item(&item.name).is_some() {
            return Err(format!("there is already a widget named '{}'", item.name));
        }
        self.items.push(item);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn items_have_unique_names() {
        let mut m = Model::default();
        let a = Item { name: "a".into(), ..Item::default() };
        m.add(a.clone()).unwrap();
        assert_eq!(m.add(a.clone()), Err("there is already a widget named 'a'".into()));
        assert_eq!(m.item("a"), Some(&a));
        m.item_mut("a").unwrap().position = Position::Center;
        assert_eq!(m.item("a").unwrap().position, Position::Center);
        assert!(m.item("b").is_none() && m.item_mut("b").is_none());
    }
}
