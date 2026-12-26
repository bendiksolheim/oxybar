//! Transitions: moving a container or text from the style it has on screen to a new one along an
//! easing curve.
//!
//! A new style during a transition starts from what is on screen at that moment, so an
//! interrupted transition changes direction smoothly.

use std::collections::BTreeMap;
use std::f64::consts::FRAC_PI_2;

use crate::string_enum;
use crate::style::Style;
use crate::tree::{Content, Id, Node};
use crate::value::Lerp;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Curve {
    #[default]
    Linear,
    Quadratic,
    Sin,
    Tanh,
    Circ,
    Exp,
}
string_enum!(Curve { Linear = "linear", Quadratic = "quadratic", Sin = "sin", Tanh = "tanh", Circ = "circ", Exp = "exp" });

impl Curve {
    /// Maps linear progress `t` in `0..=1` to eased progress, with `ease(0) = 0` and `ease(1) = 1`.
    pub fn ease(self, t: f64) -> f64 {
        let t = t.clamp(0.0, 1.0);
        match self {
            Curve::Linear => t,
            Curve::Quadratic => t * t,
            Curve::Sin => (t * FRAC_PI_2).sin(),
            Curve::Tanh => 0.5 + 0.5 * (4.0 * (t - 0.5)).tanh() / 2.0_f64.tanh(),
            Curve::Circ => (1.0 - (t - 1.0) * (t - 1.0)).sqrt(),
            Curve::Exp if t >= 1.0 => 1.0,
            Curve::Exp => (1.0 - 2.0_f64.powf(-10.0 * t)) / (1.0 - 2.0_f64.powf(-10.0)),
        }
    }
}

/// The way from one style to another, which may be over already.
#[derive(Debug)]
struct Motion {
    from: Style,
    to: Style,
    start: f64,
}

impl Motion {
    fn progress(&self, now: f64) -> f64 {
        let duration = self.to.transition.duration;
        if duration > 0.0 { (now - self.start) / duration } else { 1.0 }
    }

    /// Ends on exactly the new style.
    fn at(&self, now: f64) -> Style {
        let progress = self.progress(now);
        if progress >= 1.0 {
            return self.to.clone();
        }
        self.from.lerp(&self.to, self.to.transition.curve.ease(progress))
    }

    /// Whether there is more to come. Not if only things that cannot be interpolated changed.
    fn is_active(&self, now: f64) -> bool {
        self.progress(now) < 1.0 && self.from.lerp(&self.to, 0.0) != self.to
    }
}

/// The last style of everything on screen, and how it is getting there.
#[derive(Debug, Default)]
pub struct Animator {
    motions: BTreeMap<Id, Motion>,
    active: bool,
}

impl Animator {
    pub fn is_active(&self) -> bool {
        self.active
    }

    /// Replaces the styles in `roots`, which are where everything should end up, with those to
    /// show at time `now`. What was not there before starts in its new style.
    pub fn apply<'a>(&mut self, roots: impl Iterator<Item = &'a mut Node>, now: f64) {
        let mut old = std::mem::take(&mut self.motions);
        self.active = false;
        roots.for_each(|root| self.visit(root, &mut old, now));
    }

    fn visit(&mut self, node: &mut Node, old: &mut BTreeMap<Id, Motion>, now: f64) {
        let motion = match old.remove(&node.id) {
            Some(motion) if motion.to == node.style => motion,
            Some(motion) => Motion { from: motion.at(now), to: node.style.clone(), start: now },
            None => Motion { from: node.style.clone(), to: node.style.clone(), start: now },
        };
        node.style = motion.at(now);
        self.active |= motion.is_active(now);
        self.motions.insert(node.id.clone(), motion);
        if let Content::Children(children) = &mut node.content {
            children.iter_mut().for_each(|child| self.visit(child, old, now));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::style::Transition;
    use crate::testutil::{container, text};
    use crate::value::{Leaf, Value};

    #[test]
    fn curves_start_at_zero_and_end_at_one() {
        for c in [Curve::Linear, Curve::Quadratic, Curve::Sin, Curve::Tanh, Curve::Circ, Curve::Exp] {
            assert!(c.ease(0.0).abs() < 1e-9, "{c:?}");
            assert!((c.ease(1.0) - 1.0).abs() < 1e-9, "{c:?}");
            assert!(c.ease(0.5) > 0.0 && c.ease(0.5) < 1.0, "{c:?}");
            assert_eq!(c.ease(2.0), c.ease(1.0));
        }
        assert_eq!(Curve::Quadratic.ease(0.5), 0.25);
        assert_eq!(Curve::default(), Curve::Linear);
        assert_eq!(Curve::from_value(&[], &Value::from("tanh")), Ok(Curve::Tanh));
    }

    fn style(gap: f64, duration: f64) -> Style {
        Style { gap, transition: Transition { duration, curve: Curve::Linear }, ..Style::default() }
    }

    /// The gap on screen at `now` of a container that should get to `gap`.
    fn show(a: &mut Animator, gap: f64, duration: f64, now: f64) -> f64 {
        let mut node = container(style(gap, duration), vec![]);
        a.apply(std::iter::once(&mut node), now);
        node.style.gap
    }

    #[test]
    fn moves_and_finishes() {
        let mut a = Animator::default();
        assert_eq!(show(&mut a, 0.0, 1.0, 0.0), 0.0);
        assert!(!a.is_active());
        assert_eq!(show(&mut a, 100.0, 1.0, 10.0), 0.0);
        assert!(a.is_active());
        assert_eq!(show(&mut a, 100.0, 1.0, 10.5), 50.0);
        assert_eq!(show(&mut a, 100.0, 1.0, 11.5), 100.0);
        assert!(!a.is_active());
        // Without a duration it changes immediately.
        assert_eq!(show(&mut a, 7.0, 0.0, 12.0), 7.0);
        assert!(!a.is_active());
        // Only the transition changed, so there is nothing to wait for.
        show(&mut a, 7.0, 3.0, 13.0);
        assert!(!a.is_active());
    }

    #[test]
    fn redirects_from_what_is_shown() {
        let mut a = Animator::default();
        show(&mut a, 0.0, 1.0, 0.0);
        show(&mut a, 100.0, 1.0, 0.0);
        assert_eq!(show(&mut a, 0.0, 1.0, 0.5), 50.0);
        assert_eq!(show(&mut a, 0.0, 1.0, 1.0), 25.0);
    }

    #[test]
    fn children_move_and_are_forgotten() {
        let mut a = Animator::default();
        let mut show = |gaps: &[f64], now: f64| {
            let children = gaps.iter().map(|g| text("x", style(*g, 1.0))).collect();
            let mut root = container(Style::default(), children);
            a.apply(std::iter::once(&mut root), now);
            root.children().iter().map(|c| c.style.gap).collect::<Vec<_>>()
        };
        assert_eq!(show(&[0.0, 0.0], 0.0), [0.0, 0.0]);
        assert_eq!(show(&[10.0], 0.0), [0.0]);
        // The second one is new again, so it doesn't move.
        assert_eq!(show(&[10.0, 10.0], 0.5), [5.0, 10.0]);
    }
}
