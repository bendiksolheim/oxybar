//! How panels open and close: they fade, and slide out from the window they belong to.
//!
//! Only whole windows move and fade, so nothing is laid out or drawn again. A panel that the view no
//! longer returns stays on screen until it has closed, as it last looked.

use crate::scene::WindowScene;
use crate::style::{Edge, Transition};
use crate::tree::Id;
use crate::value::Lerp;

/// How far a panel slides.
const SLIDE: f64 = 8.0;

/// What a panel's window needs to open and close.
#[derive(Debug, Clone, PartialEq)]
pub struct Opening {
    pub transition: Transition,
    /// Where it slides out from: the side of the panel that its window is at.
    pub edge: Edge,
}

/// A panel on its way to being open or closed, which it may have reached. Open is 1 and closed is 0.
#[derive(Debug)]
struct Shown {
    /// As it is when open.
    scene: WindowScene,
    opening: Opening,
    from: f64,
    to: f64,
    start: f64,
}

impl Shown {
    fn is_done(&self, now: f64) -> bool {
        now - self.start >= self.opening.transition.duration
    }

    fn at(&self, now: f64) -> f64 {
        if self.is_done(now) {
            return self.to;
        }
        let Transition { duration, curve } = &self.opening.transition;
        self.from.lerp(&self.to, curve.ease((now - self.start) / duration))
    }

    /// What it looks like at `now`. Where the mouse can hit it doesn't move.
    fn scene(&self, now: f64) -> WindowScene {
        let mut scene = self.scene.clone();
        let (open, scale) = (self.at(now), scene.props.scale);
        // Whole pixels, or it would be blurry on the way.
        let slide = (SLIDE * (1.0 - open) * scale).round() / scale;
        let (dx, dy) = match self.opening.edge {
            Edge::Top => (0.0, -slide),
            Edge::Bottom => (0.0, slide),
            Edge::Left => (-slide, 0.0),
            Edge::Right => (slide, 0.0),
        };
        scene.props.frame = scene.props.frame.offset(dx, dy);
        scene.props.alpha = open;
        scene
    }
}

/// The panels on screen.
#[derive(Debug, Default)]
pub struct Panels {
    shown: Vec<Shown>,
    active: bool,
}

impl Panels {
    pub fn is_active(&self) -> bool {
        self.active
    }

    /// Takes the windows that should be on screen, and returns those to show at `now`.
    pub fn apply(&mut self, scenes: Vec<WindowScene>, has_display: &dyn Fn(&Id) -> bool, now: f64) -> Vec<WindowScene> {
        let mut old = std::mem::take(&mut self.shown);
        let mut out = Vec::new();
        for scene in scenes {
            let Some(opening) = scene.panel.clone() else {
                out.push(scene);
                continue;
            };
            let before = old.iter().position(|s| s.scene.key == scene.key).map(|i| old.remove(i));
            let (from, start) = match &before {
                Some(s) if s.to == 1.0 => (s.from, s.start),
                Some(s) => (s.at(now), now),
                None => (0.0, now),
            };
            self.shown.push(Shown { scene, opening, from, to: 1.0, start });
        }
        for mut closing in old {
            if closing.to == 1.0 {
                (closing.from, closing.to, closing.start) = (closing.at(now), 0.0, now);
                // The mouse goes through it from now on.
                closing.scene.hits.clear();
            }
            if !closing.is_done(now) && has_display(&closing.scene.key) {
                self.shown.push(closing);
            }
        }
        self.active = self.shown.iter().any(|s| !s.is_done(now));
        out.extend(self.shown.iter().map(|s| s.scene(now)));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::anim::Curve;
    use crate::geometry::{Point, Rect};
    use crate::platform::WindowProps;
    use crate::scene::Hit;
    use crate::tree::{Handlers, Step};

    fn panel(edge: Edge, duration: f64) -> WindowScene {
        let key = Id::root(1, Step::Key("panel".into()));
        let frame = Rect::new(100.0, 100.0, 50.0, 50.0);
        WindowScene {
            key: key.clone(),
            props: WindowProps {
                frame,
                level: 25,
                blur_radius: 0.0,
                alpha: 1.0,
                visible: true,
                sticky: true,
                scale: 2.0,
            },
            layers: Vec::new(),
            tracking: Vec::new(),
            hits: vec![Hit { id: key, rect: frame, origin: Point::new(100.0, 100.0), on: Handlers::default() }],
            panel: Some(Opening { transition: Transition { duration, curve: Curve::Linear }, edge }),
        }
    }

    /// How open it is and where, if it is there.
    fn show(panels: &mut Panels, scenes: &[WindowScene], now: f64) -> Option<(f64, f64, f64)> {
        let shown = panels.apply(scenes.to_vec(), &|_| true, now);
        shown.first().map(|s| (s.props.alpha, s.props.frame.x, s.props.frame.y))
    }

    #[test]
    fn opens_closes_and_turns_around() {
        let (mut p, open) = (Panels::default(), [panel(Edge::Top, 1.0)]);
        assert_eq!(show(&mut p, &open, 0.0), Some((0.0, 100.0, 92.0)));
        assert_eq!(show(&mut p, &open, 0.5), Some((0.5, 100.0, 96.0)));
        assert!(p.is_active());
        // It starts closing from where it is, and opening again too.
        assert_eq!(show(&mut p, &[], 0.5), Some((0.5, 100.0, 96.0)));
        assert!(p.apply(vec![], &|_| true, 1.0)[0].hits.is_empty());
        assert_eq!(show(&mut p, &open, 1.0), Some((0.25, 100.0, 94.0)));
        assert_eq!(show(&mut p, &open, 2.0), Some((1.0, 100.0, 100.0)));
        assert!(!p.is_active());
        show(&mut p, &[], 3.0);
        assert!(p.is_active());
        assert_eq!(show(&mut p, &[], 4.0), None);
        assert!(!p.is_active());
    }

    #[test]
    fn slides_out_from_its_edge() {
        let at = |edge| show(&mut Panels::default(), &[panel(edge, 1.0)], 0.0).unwrap();
        assert_eq!(at(Edge::Bottom), (0.0, 100.0, 108.0));
        assert_eq!(at(Edge::Left), (0.0, 92.0, 100.0));
        assert_eq!(at(Edge::Right), (0.0, 108.0, 100.0));
    }

    #[test]
    fn is_immediate_without_a_duration_or_display() {
        let mut p = Panels::default();
        assert_eq!(show(&mut p, &[panel(Edge::Top, 0.0)], 0.0), Some((1.0, 100.0, 100.0)));
        assert!(!p.is_active());
        assert_eq!(show(&mut p, &[], 0.0), None);

        show(&mut p, &[panel(Edge::Top, 1.0)], 0.0);
        assert!(p.apply(vec![], &|_| false, 0.5).is_empty());
    }
}
