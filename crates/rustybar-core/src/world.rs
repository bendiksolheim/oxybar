//! Mutable state shared between the event loop and the Lua API.

use std::collections::BTreeMap;

use mlua::Function;

use crate::anim::{Animator, Curve};
use crate::model::{ItemKind, Model, ModelError, Target};
use crate::platform::Display;
use crate::timers::Timers;
use crate::value::Value;

/// Writes a log line to stderr.
pub fn log(msg: &str) {
    eprintln!("rustybar: {msg}");
}

#[derive(Debug, Clone)]
pub struct Subscription {
    pub event: String,
    /// Item-scoped subscriptions also receive that item's mouse events.
    pub item: Option<String>,
    pub func: Function,
}

/// Work the event loop must do on behalf of Lua.
#[derive(Debug)]
pub enum Effect {
    Exec {
        cmd: String,
        callback: Option<Function>,
    },
    Trigger {
        event: String,
        env: Vec<(String, Value)>,
    },
    /// Reload the config (`rustybar.reload()`).
    Reload,
}

#[derive(Debug, Default)]
pub struct World {
    pub model: Model,
    pub animator: Animator,
    pub timers: Timers<Function>,
    pub subscriptions: Vec<Subscription>,
    /// Custom event names, mapped to the distributed notification that triggers them, if any.
    pub custom_events: BTreeMap<String, Option<String>>,
    pub effects: Vec<Effect>,
    /// Set while inside `rustybar.animate`.
    pub animation: Option<(Curve, f64)>,
    pub now: f64,
    pub displays: Vec<Display>,
    /// The model changed since the last render.
    pub dirty: bool,
    /// `rustybar.bar` has run.
    pub bar_built: bool,
}

impl World {
    /// Sets a property, animating it if inside an animation block and the value can be interpolated.
    pub fn set_prop(&mut self, target: &Target, path: &str, value: &Value) -> Result<(), ModelError> {
        let current = self.model.get(target, path)?;
        self.model.set(target, path, value)?;
        self.dirty = true;
        let to = self.model.get(target, path)?;
        match self.animation {
            Some((curve, duration)) if duration > 0.0 && current.can_interpolate(&to) => {
                self.model.set(target, path, &current)?;
                self.animator.add(target.clone(), path, current, to, (curve, duration), self.now);
            }
            _ => self.animator.cancel(target, path),
        }
        Ok(())
    }

    pub fn add_item(&mut self, name: &str, kind: ItemKind) -> Result<(), ModelError> {
        self.model.add(name, kind)?;
        self.dirty = true;
        Ok(())
    }

    pub fn remove_item(&mut self, name: &str) -> Result<(), ModelError> {
        self.model.remove(name)?;
        let target = Target::Item(name.to_owned());
        self.animator.cancel_target(&target);
        self.subscriptions.retain(|s| s.item.as_deref() != Some(name));
        self.dirty = true;
        Ok(())
    }

    /// Advances animations to `now`.
    pub fn step_animations(&mut self, now: f64) {
        self.now = now;
        for (target, path, value) in self.animator.step(now) {
            // The item may have been removed mid-animation; that is not an error.
            let _ = self.model.set(&target, &path, &value);
            self.dirty = true;
        }
    }

    /// Subscriptions matching an event; item-scoped events only reach that item's subscribers.
    pub fn subscribers(&self, event: &str, only_item: Option<&str>) -> Vec<Subscription> {
        self.subscriptions
            .iter()
            .filter(|s| s.event == event && (only_item.is_none() || s.item.as_deref() == only_item))
            .cloned()
            .collect()
    }

    /// The custom event triggered by a distributed notification.
    pub fn event_for_notification(&self, notification: &str) -> Option<String> {
        self.custom_events.iter().find(|(_, n)| n.as_deref() == Some(notification)).map(|(e, _)| e.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mlua::Lua;

    fn world() -> World {
        let mut w = World::default();
        w.add_item("a", ItemKind::Item).unwrap();
        w
    }

    fn a() -> Target {
        Target::Item("a".into())
    }

    #[test]
    fn plain_set_is_immediate() {
        let mut w = world();
        w.set_prop(&a(), "width", &Value::from(10.0)).unwrap();
        assert_eq!(w.model.get(&a(), "width").unwrap(), Value::from(10.0));
        assert!(w.dirty);
        assert!(w.set_prop(&a(), "nope", &Value::Nil).is_err());
        assert!(w.set_prop(&a(), "width", &Value::from("x")).is_err());
    }

    #[test]
    fn animated_set_tweens() {
        let mut w = world();
        w.set_prop(&a(), "padding_left", &Value::from(0.0)).unwrap();
        w.animation = Some((Curve::Linear, 1.0));
        w.set_prop(&a(), "padding_left", &Value::from(10.0)).unwrap();
        // Strings cannot be tweened and change immediately.
        w.set_prop(&a(), "label.string", &Value::from("x")).unwrap();
        assert_eq!(w.model.get(&a(), "padding_left").unwrap(), Value::from(0.0));
        assert_eq!(w.model.get(&a(), "label.string").unwrap(), Value::from("x"));
        w.dirty = false;
        w.step_animations(0.5);
        assert_eq!(w.model.get(&a(), "padding_left").unwrap(), Value::from(5.0));
        assert!(w.dirty);
        w.step_animations(1.0);
        assert!(!w.animator.is_active());
        // A direct set cancels a running animation.
        w.set_prop(&a(), "padding_left", &Value::from(20.0)).unwrap();
        w.animation = None;
        w.set_prop(&a(), "padding_left", &Value::from(3.0)).unwrap();
        assert!(!w.animator.is_active());
    }

    #[test]
    fn removing_an_item_mid_animation() {
        let mut w = world();
        w.animation = Some((Curve::Linear, 1.0));
        w.set_prop(&a(), "y_offset", &Value::from(10.0)).unwrap();
        w.animation = None;
        w.model.remove("a").unwrap();
        w.step_animations(0.5);
        assert!(w.animator.is_active());
        assert!(w.remove_item("a").is_err());
        assert!(w.add_item("a", ItemKind::Item).is_ok());
        assert!(w.add_item("a", ItemKind::Item).is_err());
        w.remove_item("a").unwrap();
        assert!(!w.animator.is_active());
    }

    #[test]
    fn subscriptions_and_notifications() {
        let lua = Lua::new();
        let f: Function = lua.load("return function() end").eval().unwrap();
        let mut w = world();
        let sub = |event: &str, item: Option<&str>| Subscription {
            event: event.into(),
            item: item.map(Into::into),
            func: f.clone(),
        };
        w.subscriptions = vec![sub("x", None), sub("x", Some("a")), sub("y", Some("b"))];
        assert_eq!(w.subscribers("x", None).len(), 2);
        assert_eq!(w.subscribers("x", Some("a")).len(), 1);
        assert_eq!(w.subscribers("y", Some("a")).len(), 0);
        w.remove_item("a").unwrap();
        assert_eq!(w.subscriptions.len(), 2);
        w.custom_events.insert("plain".into(), None);
        w.custom_events.insert("dark".into(), Some("AppleInterfaceThemeChangedNotification".into()));
        assert_eq!(w.event_for_notification("AppleInterfaceThemeChangedNotification"), Some("dark".into()));
        assert_eq!(w.event_for_notification("other"), None);
        log("test log line");
    }
}
