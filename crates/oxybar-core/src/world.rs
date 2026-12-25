//! Mutable state shared between the event loop and the Lua API.

use mlua::Function;

use crate::anim::Animator;
use crate::lua::{Instance, Task, Timer};
use crate::model::Model;
use crate::platform::Display;
use crate::timers::Timers;
use crate::value::Value;
use crate::view::View;

/// Work the event loop must do on behalf of Lua.
#[derive(Debug)]
pub enum Effect {
    /// Run a command, then resume the task that waits for it.
    Exec {
        cmd: String,
        timeout: f64,
        task: Task,
    },
    Trigger {
        event: String,
        env: Vec<(String, Value)>,
    },
    /// Reload the config (`oxybar.reload()`).
    Reload,
}

#[derive(Debug, Default)]
pub struct World {
    pub model: Model,
    /// The widgets on the bar in screen order. Each has an item in the model by the same name.
    pub widgets: Vec<Instance>,
    pub animator: Animator,
    pub timers: Timers<Timer>,
    /// From `oxybar.subscribe`: event names and their handlers.
    pub subscriptions: Vec<(String, Function)>,
    pub effects: Vec<Effect>,
    pub now: f64,
    pub displays: Vec<Display>,
    /// The model changed since the last render.
    pub dirty: bool,
    /// `oxybar.bar` has run.
    pub bar_built: bool,
}

impl World {
    /// Shows a widget's new view, or starts moving towards it.
    pub fn show(&mut self, name: &str, view: Option<View>) {
        let item = self.model.item_mut(name).expect("every widget has an item");
        let view = self.animator.show(name, item.view.as_ref(), view, self.now);
        if view != item.view {
            item.view = view;
            self.dirty = true;
        }
    }

    /// Advances transitions to `now`.
    pub fn step_animations(&mut self, now: f64) {
        self.now = now;
        for (name, view) in self.animator.step(now) {
            self.model.item_mut(&name).expect("items are never removed").view = Some(view);
            self.dirty = true;
        }
    }

    /// The `oxybar.subscribe` handlers for an event.
    pub fn subscribers(&self, event: &str) -> Vec<Function> {
        self.subscriptions.iter().filter(|(e, _)| e == event).map(|(_, f)| f.clone()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::anim::Curve;
    use crate::style::{Position, Transition};
    use crate::testutil::item;

    #[test]
    fn views_are_shown_and_animated() {
        let mut w = World::default();
        w.model.add(item("a", Position::Left, &[])).unwrap();
        let gap = |w: &World| w.model.item("a").unwrap().view.as_ref().unwrap().style.gap;
        let mut view = View::default();
        w.show("a", Some(view.clone()));
        assert!(!w.dirty, "nothing changed");
        view.style.gap = 10.0;
        w.show("a", Some(view.clone()));
        assert!(w.dirty);
        assert_eq!(gap(&w), 10.0);

        view.style.gap = 20.0;
        view.style.transition = Transition { duration: 1.0, curve: Curve::Linear };
        w.show("a", Some(view));
        w.dirty = false;
        w.step_animations(0.5);
        assert!(w.dirty);
        assert_eq!(gap(&w), 15.0);
        w.step_animations(1.0);
        assert!(!w.animator.is_active());
        w.dirty = false;
        w.show("a", None);
        assert!(w.dirty && w.model.item("a").unwrap().view.is_none());
    }
}
