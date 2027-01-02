//! Transitions: moving a container, text or shape from the style it has on screen to a new one along an
//! easing curve.
//!
//! A new style during a transition starts from what is on screen at that moment, so an
//! interrupted transition changes direction smoothly.

use std::collections::BTreeMap;
use std::f64::consts::FRAC_PI_2;

use crate::string_enum;
use crate::style::{Arc, Style, Transition};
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

/// Looks that know how to get to new ones.
trait Moving: Lerp + Clone + PartialEq {
    fn transition(&self) -> &Transition;
}

impl Moving for Style {
    fn transition(&self) -> &Transition {
        &self.transition
    }
}

impl Moving for Arc {
    fn transition(&self) -> &Transition {
        &self.transition
    }
}

/// The way from one style to another, which may be over already.
#[derive(Debug)]
struct Motion<T> {
    from: T,
    to: T,
    start: f64,
}

impl<T: Moving> Motion<T> {
    fn progress(&self, now: f64) -> f64 {
        let duration = self.to.transition().duration;
        if duration > 0.0 { (now - self.start) / duration } else { 1.0 }
    }

    /// Ends on exactly the new style.
    fn at(&self, now: f64) -> T {
        let progress = self.progress(now);
        if progress >= 1.0 {
            return self.to.clone();
        }
        self.from.lerp(&self.to, self.to.transition().curve.ease(progress))
    }

    /// Whether there is more to come. Not if only things that cannot be interpolated changed.
    fn is_active(&self, now: f64) -> bool {
        self.progress(now) < 1.0 && self.from.lerp(&self.to, 0.0) != self.to
    }
}

type Motions<T> = BTreeMap<Id, Motion<T>>;

/// Replaces `new`, where something should end up, with what to show at time `now`. Returns
/// whether there is more to come.
fn step<T: Moving>(id: &Id, new: &mut T, old: &mut Motions<T>, motions: &mut Motions<T>, now: f64) -> bool {
    let motion = match old.remove(id) {
        Some(motion) if motion.to == *new => motion,
        Some(motion) => Motion { from: motion.at(now), to: new.clone(), start: now },
        None => Motion { from: new.clone(), to: new.clone(), start: now },
    };
    *new = motion.at(now);
    let active = motion.is_active(now);
    motions.insert(id.clone(), motion);
    active
}

/// Shapes are apart from the rest because a shape and a child of a container can have the same id.
#[derive(Debug, Default)]
struct AllMotions {
    styles: Motions<Style>,
    arcs: Motions<Arc>,
}

/// The last style of everything on screen, and how it is getting there.
#[derive(Debug, Default)]
pub struct Animator {
    motions: AllMotions,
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

    fn visit(&mut self, node: &mut Node, old: &mut AllMotions, now: f64) {
        let motions = &mut self.motions;
        self.active |= step(&node.id, &mut node.style, &mut old.styles, &mut motions.styles, now);
        for shape in &mut node.draw {
            self.active |= step(&shape.id, &mut shape.arc, &mut old.arcs, &mut motions.arcs, now);
        }
        if let Content::Children(children) = &mut node.content {
            children.iter_mut().for_each(|child| self.visit(child, old, now));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{container, text};
    use crate::tree::{Shape, Step};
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
    fn shapes_move_apart_from_children() {
        let mut a = Animator::default();
        // The first child and the first shape have the same id.
        let mut show = |gap: f64, to: f64, now: f64| {
            let mut root = container(Style::default(), vec![text("x", style(gap, 1.0))]);
            let id = root.children()[0].id.clone();
            assert_eq!(id.steps[1], Step::Position(vec![1]));
            root.draw = vec![Shape { id, arc: Arc { to, ..Arc::inherited(&style(0.0, 1.0)) } }];
            a.apply(std::iter::once(&mut root), now);
            (root.children()[0].style.gap, root.draw[0].arc.to, a.is_active())
        };
        assert_eq!(show(0.0, 1.0, 0.0), (0.0, 1.0, false));
        assert_eq!(show(0.0, 0.0, 0.0), (0.0, 1.0, true));
        assert_eq!(show(0.0, 0.0, 0.5), (0.0, 0.5, true));
        // Back again, from where it is.
        assert_eq!(show(8.0, 1.0, 0.5), (0.0, 0.5, true));
        assert_eq!(show(8.0, 1.0, 1.0), (4.0, 0.75, true));
        assert_eq!(show(8.0, 1.0, 1.5), (8.0, 1.0, false));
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
