//! Turns layouts into windows, layers and draw operations, and diffs them against the
//! previous frame so the platform only redraws what changed.

use crate::geometry::{Point, Rect};
use crate::layout::Placed;
use crate::platform::{Display, DrawOp, LayerChange, WindowChange, WindowProps};
use crate::style::{Background, Window};
use crate::tree::{Content, Handlers, Id};

#[derive(Debug, Clone, PartialEq)]
pub struct Layer {
    pub key: Id,
    /// Window-local frame.
    pub frame: Rect,
    /// Layer-local draw operations.
    pub ops: Vec<DrawOp>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct WindowScene {
    pub key: Id,
    pub props: WindowProps,
    pub layers: Vec<Layer>,
    pub tracking: Vec<Rect>,
    /// The containers, top-most first.
    pub hits: Vec<Hit>,
}

/// A container the mouse can be over.
#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub id: Id,
    /// Global.
    pub rect: Rect,
    pub on: Handlers,
}

impl WindowScene {
    /// The container at a global point and those around it, from the inside out.
    pub fn hits_at(&self, p: Point) -> Vec<&Hit> {
        let Some(inner) = self.hits.iter().find(|h| h.rect.contains(p)) else { return Vec::new() };
        self.hits.iter().filter(|h| inner.id.is_within(&h.id)).collect()
    }
}

/// The whole points around a rect, since a layer in between them would be blurry.
fn snap(r: Rect) -> Rect {
    let (x, y) = (r.x.floor(), r.y.floor());
    Rect::new(x, y, r.max_x().ceil() - x, r.max_y().ceil() - y)
}

fn rect_op(rect: Rect, bg: &Background) -> DrawOp {
    DrawOp::Rect {
        rect,
        radius: bg.corner_radius.min(rect.width / 2.0).min(rect.height / 2.0).max(0.0),
        fill: bg.color,
        border: bg.border_color,
        border_width: bg.border_width,
    }
}

fn translate(op: DrawOp, dx: f64, dy: f64) -> DrawOp {
    match op {
        DrawOp::Rect { rect, radius, fill, border, border_width } => {
            DrawOp::Rect { rect: rect.offset(dx, dy), radius, fill, border, border_width }
        }
        DrawOp::Text { origin, clip, text, font, color } => DrawOp::Text {
            origin: Point::new(origin.x + dx, origin.y + dy),
            clip: clip.offset(dx, dy),
            text,
            font,
            color,
        },
    }
}

/// The layer of a container or text, if it draws anything itself.
fn layer(p: &Placed, window: Rect) -> Option<Layer> {
    let style = &p.node.style;
    let mut ops = Vec::new();
    let mut bounds = p.rect;
    if style.background.is_visible() {
        ops.push(rect_op(p.rect, &style.background));
    }
    if let (Content::Text(string), Some(text)) = (&p.node.content, &p.text) {
        bounds = bounds.union(&text.clip);
        ops.push(DrawOp::Text {
            origin: text.origin,
            clip: text.clip,
            text: string.clone(),
            font: style.font.clone(),
            color: style.color,
        });
    }
    if ops.is_empty() {
        return None;
    }
    let frame = snap(bounds);
    let ops = ops.into_iter().map(|op| translate(op, -frame.x, -frame.y)).collect();
    Some(Layer { key: p.node.id.clone(), frame: frame.offset(-window.x, -window.y), ops })
}

/// Adds everything in a container after the container, so it is drawn on top.
fn visit(p: &Placed, scene: &mut WindowScene) {
    let window = scene.props.frame;
    scene.layers.extend(layer(p, window));
    if let Content::Children(_) = p.node.content {
        scene.hits.push(Hit { id: p.node.id.clone(), rect: p.rect, on: p.node.on.clone() });
    }
    if p.node.tracked {
        scene.tracking.push(p.rect.offset(-window.x, -window.y));
    }
    p.children.iter().for_each(|child| visit(child, scene));
}

pub fn build(root: &Placed, window: &Window, d: &Display) -> WindowScene {
    let frame = snap(root.rect);
    let mut scene = WindowScene {
        key: root.node.id.clone(),
        props: WindowProps {
            frame,
            level: window.level.window_level(),
            blur_radius: window.blur_radius,
            visible: !d.fullscreen || window.show_in_fullscreen,
            sticky: window.sticky,
            scale: d.scale,
        },
        layers: Vec::new(),
        // The window itself, to know when the mouse leaves it.
        tracking: vec![Rect::new(0.0, 0.0, frame.width, frame.height)],
        hits: Vec::new(),
    };
    visit(root, &mut scene);
    scene.hits.reverse();
    scene
}

/// Computes the changes that turn `old` into `new`.
pub fn diff(old: &[WindowScene], new: &[WindowScene]) -> Vec<WindowChange> {
    let mut changes: Vec<WindowChange> = old
        .iter()
        .filter(|o| !new.iter().any(|n| n.key == o.key))
        .map(|o| WindowChange::Close { key: o.key.clone() })
        .collect();

    for n in new {
        let prev = old.iter().find(|o| o.key == n.key);
        let props = match prev {
            Some(p) if p.props == n.props => None,
            _ => Some(n.props.clone()),
        };
        let prev_layers = prev.map_or(&[][..], |p| &p.layers[..]);
        let mut layers: Vec<LayerChange> = prev_layers
            .iter()
            .filter(|o| !n.layers.iter().any(|l| l.key == o.key))
            .map(|o| LayerChange::Remove { key: o.key.clone() })
            .collect();
        for (z, l) in n.layers.iter().enumerate() {
            let before = prev_layers.iter().position(|o| o.key == l.key);
            let same_ops = before.is_some_and(|i| prev_layers[i].ops == l.ops);
            let same_place = before.is_some_and(|i| prev_layers[i].frame == l.frame && i == z);
            if !(same_ops && same_place) {
                layers.push(LayerChange::Upsert {
                    key: l.key.clone(),
                    z,
                    frame: l.frame,
                    ops: (!same_ops).then(|| l.ops.clone()),
                });
            }
        }
        let tracking = match prev {
            Some(p) if p.tracking == n.tracking => None,
            _ => Some(n.tracking.clone()),
        };
        if props.is_some() || !layers.is_empty() || tracking.is_some() {
            changes.push(WindowChange::Update { key: n.key.clone(), props, layers, tracking });
        }
    }
    changes
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::place;
    use crate::style::{Edges, Length, Level, Style};
    use crate::testutil::{FakePlatform, container, display, text};
    use crate::tree::Node;
    use crate::value::Color;

    fn scene(root: &Node, window: &Window) -> Vec<WindowScene> {
        let d = display(1, 1, 1000.0);
        vec![build(&place(root, window, &d, &mut FakePlatform::new()), window, &d)]
    }

    fn solid() -> Background {
        Background { color: Color::WHITE, corner_radius: 100.0, ..Background::default() }
    }

    /// A bar with a box, which has two texts.
    fn bar(left: f64, color: Color) -> Node {
        let margin = Edges { left, ..Edges::default() };
        let style = Style { margin, background: solid(), ..Style::default() };
        let inner =
            container(style, vec![text("ab", Style::default()), text("c", Style { color, ..Style::default() })]);
        container(Style { width: Length::Fill, height: Length::Points(30.0), ..Style::default() }, vec![inner])
    }

    #[test]
    fn everything_that_draws_has_a_layer() {
        let mut bar = bar(10.0, Color::WHITE);
        bar.tracked = true;
        let s = &scene(&bar, &Window::default())[0];
        assert_eq!(s.props.frame, Rect::new(1000.0, 0.0, 1000.0, 30.0));
        assert_eq!((s.props.level, s.props.scale, s.props.visible), (-20, 2.0, true));
        // The bar has no background, so it has no layer.
        let inner = &bar.children()[0];
        let keys: Vec<_> = s.layers.iter().map(|l| &l.key).collect();
        assert_eq!(keys, [&inner.id, &inner.children()[0].id, &inner.children()[1].id]);
        assert_eq!(s.layers[0].frame, Rect::new(10.0, 8.0, 30.0, 14.0));
        // Corner radius is clamped to half the smaller side.
        assert!(matches!(s.layers[0].ops[..], [DrawOp::Rect { radius: 7.0, .. }]));
        let DrawOp::Text { origin, clip, .. } = &s.layers[2].ops[0] else { panic!() };
        assert_eq!((*origin, *clip), (Point::new(0.0, 10.0), Rect::new(0.0, 0.0, 10.0, 14.0)));
        let window = Rect::new(0.0, 0.0, 1000.0, 30.0);
        assert_eq!(s.tracking, [window, window]);
    }

    #[test]
    fn layers_are_on_whole_points() {
        let s = &scene(&bar(10.5, Color::WHITE), &Window::default())[0];
        assert_eq!(s.layers[0].frame, Rect::new(10.0, 8.0, 31.0, 14.0));
        assert!(matches!(s.layers[0].ops[0], DrawOp::Rect { rect, .. } if rect.x == 0.5));
    }

    #[test]
    fn hits_go_from_the_inside_out() {
        let bar = bar(10.0, Color::WHITE);
        let s = &scene(&bar, &Window::default())[0];
        let ids = |x, y| s.hits_at(Point::new(x, y)).iter().map(|h| h.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(1015.0, 15.0), [bar.children()[0].id.clone(), bar.id.clone()]);
        assert_eq!(ids(1015.0, 2.0), std::slice::from_ref(&bar.id));
        assert!(ids(15.0, 15.0).is_empty());
    }

    #[test]
    fn diff_from_nothing_creates_everything() {
        let bar = bar(10.0, Color::WHITE);
        let s = scene(&bar, &Window::default());
        let changes = diff(&[], &s);
        let WindowChange::Update { props, layers, tracking, .. } = &changes[0] else { panic!() };
        assert!(props.is_some() && tracking.is_some());
        assert_eq!(layers.len(), 3);
        assert!(diff(&s, &s).is_empty());
        assert_eq!(diff(&s, &[]), vec![WindowChange::Close { key: bar.id.clone() }]);
    }

    #[test]
    fn diff_sends_only_changes() {
        let window = Window::default();
        let old = scene(&bar(10.0, Color::WHITE), &window);
        // Only the text whose colour changed is drawn again.
        let new = scene(&bar(10.0, Color(0xff00ff00)), &window);
        let changes = diff(&old, &new);
        let WindowChange::Update { props, layers, tracking, .. } = &changes[0] else { panic!() };
        assert!(props.is_none() && tracking.is_none());
        assert!(matches!(&layers[..], [LayerChange::Upsert { ops: Some(_), z: 2, .. }]));

        // Moving things draws nothing.
        let moved = scene(&bar(20.0, Color(0xff00ff00)), &window);
        let WindowChange::Update { layers, .. } = &diff(&new, &moved)[0] else { panic!() };
        assert_eq!(layers.len(), 3);
        assert!(layers.iter().all(|l| matches!(l, LayerChange::Upsert { ops: None, .. })));

        // What is gone has its layer removed.
        let empty = container(Style { width: Length::Fill, height: Length::Points(30.0), ..Style::default() }, vec![]);
        let WindowChange::Update { layers, .. } = &diff(&moved, &scene(&empty, &window))[0] else { panic!() };
        assert!(layers.len() == 3 && layers.iter().all(|l| matches!(l, LayerChange::Remove { .. })));

        let above = Window { level: Level::Above, ..window };
        let changes = diff(&moved, &scene(&bar(20.0, Color(0xff00ff00)), &above));
        let WindowChange::Update { props, layers, .. } = &changes[0] else { panic!() };
        assert!(props.is_some() && layers.is_empty());
    }
}
