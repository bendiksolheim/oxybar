//! Transitions: moving a widget from what it shows now to its new view along an easing curve.
//!
//! A new view during a transition starts from what is on screen at that moment, so an
//! interrupted transition changes direction smoothly.

use std::collections::BTreeMap;
use std::f64::consts::FRAC_PI_2;

use crate::string_enum;
use crate::value::Lerp;
use crate::view::View;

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

#[derive(Debug)]
struct Tween {
    from: View,
    to: View,
    start: f64,
}

/// The running transitions, by widget name.
#[derive(Debug, Default)]
pub struct Animator {
    tweens: BTreeMap<String, Tween>,
}

impl Animator {
    pub fn is_active(&self) -> bool {
        !self.tweens.is_empty()
    }

    /// Moves a widget showing `shown` towards `next`. Returns what to show right away.
    pub fn show(&mut self, name: &str, shown: Option<&View>, next: Option<View>, now: f64) -> Option<View> {
        if self.tweens.get(name).is_some_and(|t| Some(&t.to) == next.as_ref()) {
            return shown.cloned();
        }
        self.tweens.remove(name);
        if let (Some(from), Some(to)) = (shown, &next)
            && to.style.transition.duration > 0.0
        {
            let first = from.lerp(to, 0.0);
            // Equal when only things that cannot be interpolated differ.
            if first != *to {
                self.tweens.insert(name.to_owned(), Tween { from: from.clone(), to: to.clone(), start: now });
                return Some(first);
            }
        }
        next
    }

    /// The views to show at time `now`. Finished transitions end on exactly their new view.
    pub fn step(&mut self, now: f64) -> Vec<(String, View)> {
        let mut out = Vec::new();
        self.tweens.retain(|name, t| {
            let transition = &t.to.style.transition;
            let progress = (now - t.start) / transition.duration;
            let done = progress >= 1.0;
            let view = if done { t.to.clone() } else { t.from.lerp(&t.to, transition.curve.ease(progress)) };
            out.push((name.clone(), view));
            !done
        });
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::style::Transition;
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

    /// A view with the given gap, reached in `duration` seconds.
    fn view(gap: f64, duration: f64) -> View {
        let mut v = View::default();
        v.style.gap = gap;
        v.style.transition = Transition { duration, curve: Curve::Linear };
        v
    }

    fn gaps(a: &mut Animator, now: f64) -> Vec<f64> {
        a.step(now).into_iter().map(|(_, v)| v.style.gap).collect()
    }

    #[test]
    fn moves_and_finishes() {
        let mut a = Animator::default();
        assert_eq!(a.show("a", Some(&view(0.0, 0.0)), Some(view(100.0, 1.0)), 10.0), Some(view(0.0, 1.0)));
        assert!(a.is_active());
        assert_eq!(gaps(&mut a, 10.5), [50.0]);
        assert_eq!(a.step(11.5), [("a".to_owned(), view(100.0, 1.0))]);
        assert!(!a.is_active());
    }

    #[test]
    fn redirects_from_what_is_shown() {
        let mut a = Animator::default();
        a.show("a", Some(&view(0.0, 0.0)), Some(view(100.0, 1.0)), 0.0);
        let half = a.step(0.5).remove(0).1;
        // Rendering the same view again leaves the transition alone.
        assert_eq!(a.show("a", Some(&half), Some(view(100.0, 1.0)), 0.5), Some(half.clone()));
        assert_eq!(gaps(&mut a, 0.75), [75.0]);
        // Going back starts from the middle.
        assert_eq!(a.show("a", Some(&half), Some(view(0.0, 1.0)), 1.0), Some(half));
        assert_eq!(gaps(&mut a, 1.5), [25.0]);
    }

    #[test]
    fn immediate_changes() {
        let mut a = Animator::default();
        // The first view, hiding, no duration, and nothing to interpolate.
        assert_eq!(a.show("a", None, Some(view(1.0, 1.0)), 0.0), Some(view(1.0, 1.0)));
        assert_eq!(a.show("a", Some(&view(1.0, 1.0)), None, 0.0), None);
        assert_eq!(a.show("a", Some(&view(1.0, 1.0)), Some(view(2.0, 0.0)), 0.0), Some(view(2.0, 0.0)));
        assert_eq!(a.show("a", Some(&view(1.0, 0.0)), Some(view(1.0, 1.0)), 0.0), Some(view(1.0, 1.0)));
        assert!(!a.is_active());
        // Hiding stops a running transition.
        a.show("a", Some(&view(0.0, 0.0)), Some(view(100.0, 1.0)), 0.0);
        assert_eq!(a.show("a", Some(&view(0.0, 1.0)), None, 0.5), None);
        assert!(!a.is_active());
    }
}
