//! Property animation: tweens between [`Value`]s along easing curves.
//!
//! A new tween on a property that is already animating is chained: it starts where the last
//! one ends, both in value and in time, like SketchyBar.

use std::f64::consts::FRAC_PI_2;

use crate::model::Target;
use crate::string_enum;
use crate::value::Value;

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

#[derive(Debug, Clone, PartialEq)]
pub struct Tween {
    pub target: Target,
    pub path: String,
    pub from: Value,
    pub to: Value,
    pub curve: Curve,
    pub start: f64,
    pub duration: f64,
}

impl Tween {
    fn end(&self) -> f64 {
        self.start + self.duration
    }
}

#[derive(Debug, Default)]
pub struct Animator {
    tweens: Vec<Tween>,
}

impl Animator {
    pub fn is_active(&self) -> bool {
        !self.tweens.is_empty()
    }

    /// The value the property will have when its animations finish, if it is animating.
    pub fn final_value(&self, target: &Target, path: &str) -> Option<&Value> {
        self.last(target, path).map(|t| &t.to)
    }

    fn last(&self, target: &Target, path: &str) -> Option<&Tween> {
        self.tweens.iter().rev().find(|t| &t.target == target && t.path == path)
    }

    /// Queues a tween from `current` to `to`, chained after any running tween on the same property.
    pub fn add(
        &mut self,
        target: Target,
        path: &str,
        current: Value,
        to: Value,
        (curve, duration): (Curve, f64),
        now: f64,
    ) {
        let (from, start) = match self.last(&target, path) {
            Some(prev) => (prev.to.clone(), prev.end().max(now)),
            None => (current, now),
        };
        self.tweens.push(Tween { target, path: path.to_owned(), from, to, curve, start, duration });
    }

    /// Stops animating a property (for example because it was set directly).
    pub fn cancel(&mut self, target: &Target, path: &str) {
        self.tweens.retain(|t| !(&t.target == target && t.path == path));
    }

    pub fn cancel_target(&mut self, target: &Target) {
        self.tweens.retain(|t| &t.target != target);
    }

    /// Values to apply at time `now`. Finished tweens are removed after emitting their end value.
    pub fn step(&mut self, now: f64) -> Vec<(Target, String, Value)> {
        let mut out = Vec::new();
        let mut finished = Vec::new();
        for (i, t) in self.tweens.iter().enumerate() {
            if now < t.start {
                continue;
            }
            let progress = if t.duration > 0.0 { (now - t.start) / t.duration } else { 1.0 };
            out.push((t.target.clone(), t.path.clone(), t.from.lerp(&t.to, t.curve.ease(progress))));
            if progress >= 1.0 {
                finished.push(i);
            }
        }
        for i in finished.into_iter().rev() {
            self.tweens.remove(i);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::value::{Color, Leaf};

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
        assert_eq!(Curve::from_value(&Curve::Linear, &[], &Value::from("tanh")), Ok(Curve::Tanh));
        assert_eq!(Curve::Exp.to_value(), Value::from("exp"));
    }

    #[test]
    fn tweens_interpolate_and_finish() {
        let mut a = Animator::default();
        let t = Target::Item("a".into());
        a.add(t.clone(), "width", Value::from(0.0), Value::from(100.0), (Curve::Linear, 1.0), 10.0);
        assert!(a.is_active());
        assert_eq!(a.final_value(&t, "width"), Some(&Value::from(100.0)));
        assert_eq!(a.step(10.5), vec![(t.clone(), "width".into(), Value::from(50.0))]);
        assert_eq!(a.step(11.5), vec![(t.clone(), "width".into(), Value::from(100.0))]);
        assert!(!a.is_active());
        assert_eq!(a.final_value(&t, "width"), None);
    }

    #[test]
    fn chained_tweens_wait_for_each_other() {
        let mut a = Animator::default();
        let t = Target::Bar;
        a.add(t.clone(), "color", Value::Color(Color(0)), Value::Color(Color(0xff000000)), (Curve::Linear, 1.0), 0.0);
        a.add(t.clone(), "color", Value::Nil, Value::Color(Color(0)), (Curve::Linear, 1.0), 0.5);
        let at = |a: &mut Animator, now| a.step(now).into_iter().map(|(_, _, v)| v).collect::<Vec<_>>();
        assert_eq!(at(&mut a, 0.5), vec![Value::Color(Color(0x80000000))]);
        assert_eq!(at(&mut a, 1.0), vec![Value::Color(Color(0xff000000)), Value::Color(Color(0xff000000))]);
        assert_eq!(at(&mut a, 1.5), vec![Value::Color(Color(0x80000000))]);
        assert_eq!(at(&mut a, 2.0), vec![Value::Color(Color(0))]);
        assert!(!a.is_active());
    }

    #[test]
    fn zero_duration_and_cancel() {
        let mut a = Animator::default();
        let t = Target::Default;
        a.add(t.clone(), "x", Value::from(0.0), Value::from(1.0), (Curve::Linear, 0.0), 0.0);
        assert_eq!(a.step(0.0), vec![(t.clone(), "x".into(), Value::from(1.0))]);
        a.add(t.clone(), "x", Value::from(0.0), Value::from(1.0), (Curve::Linear, 1.0), 0.0);
        a.add(t.clone(), "y", Value::from(0.0), Value::from(1.0), (Curve::Linear, 1.0), 0.0);
        a.cancel(&t, "x");
        assert_eq!(a.step(0.5).len(), 1);
        a.cancel_target(&t);
        assert!(!a.is_active());
    }
}
