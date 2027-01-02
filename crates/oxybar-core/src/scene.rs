//! Turns layouts into windows, layers and draw operations, and diffs them against the
//! previous frame so the platform only redraws what changed.

use std::f64::consts::TAU;

use crate::geometry::{Point, Rect};
use crate::layout::{Placed, TextMeasurer, place_panel};
use crate::panels::Opening;
use crate::platform::{Display, DrawOp, LayerChange, WindowChange, WindowProps};
use crate::style::{Arc, Background, Edge, Level, Window};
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
    /// For panels.
    pub panel: Option<Opening>,
}

/// A container the mouse can be over.
#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub id: Id,
    /// Global.
    pub rect: Rect,
    /// The corner of the container, which the mouse position in events is relative to.
    pub origin: Point,
    pub on: Handlers,
}

impl WindowScene {
    /// The container at a global point and those around it, from the inside out.
    pub fn hits_at(&self, p: Point) -> Vec<&Hit> {
        let Some(inner) = self.hits.iter().find(|h| h.rect.contains(p)) else { return Vec::new() };
        let mut hits: Vec<&Hit> = self.hits.iter().filter(|h| inner.id.is_within(&h.id)).collect();
        // The way to a panel is behind the container that the panel belongs to.
        hits.sort_by_key(|h| std::cmp::Reverse(h.id.steps.len()));
        hits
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

/// The largest circle in the middle of `rect`, or the part of it that is there.
fn arc_op(rect: Rect, arc: &Arc) -> Option<DrawOp> {
    let outer = rect.width.min(rect.height) / 2.0;
    let width = arc.thickness.min(outer);
    let turn = (arc.to - arc.from).min(1.0);
    if width <= 0.0 || turn <= 0.0 || !arc.color.is_visible() {
        return None;
    }
    // Ours start at the top, and a draw operation's at the right.
    let start = (arc.from - 0.25) * TAU;
    Some(DrawOp::Arc {
        center: Point::new(rect.x + rect.width / 2.0, rect.y + rect.height / 2.0),
        radius: outer - width / 2.0,
        start,
        end: start + turn * TAU,
        width,
        color: arc.color,
        cap: arc.cap,
    })
}

fn translate(op: DrawOp, dx: f64, dy: f64) -> DrawOp {
    match op {
        DrawOp::Rect { rect, radius, fill, border, border_width } => {
            DrawOp::Rect { rect: rect.offset(dx, dy), radius, fill, border, border_width }
        }
        DrawOp::Arc { center, radius, start, end, width, color, cap } => {
            let center = Point::new(center.x + dx, center.y + dy);
            DrawOp::Arc { center, radius, start, end, width, color, cap }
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
    ops.extend(p.node.draw.iter().filter_map(|shape| arc_op(p.rect, &shape.arc)));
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
        scene.hits.push(Hit {
            id: p.node.id.clone(),
            rect: p.rect,
            origin: Point::new(p.rect.x, p.rect.y),
            on: p.node.on.clone(),
        });
    }
    if p.node.tracked {
        scene.tracking.push(p.rect.offset(-window.x, -window.y));
    }
    p.children.iter().for_each(|child| visit(child, scene));
}

fn window_scene(root: &Placed, props: WindowProps) -> WindowScene {
    let frame = props.frame;
    let mut scene = WindowScene {
        key: root.node.id.clone(),
        props,
        layers: Vec::new(),
        // The window itself, to know when the mouse leaves it.
        tracking: vec![Rect::new(0.0, 0.0, frame.width, frame.height)],
        hits: Vec::new(),
        panel: None,
    };
    visit(root, &mut scene);
    scene.hits.reverse();
    scene
}

/// What is next to a rect on the side away from `edge`, until the coordinate `to`.
fn beside(r: Rect, edge: Edge, to: f64) -> Rect {
    match edge {
        Edge::Top => Rect::new(r.x, r.max_y(), r.width, (to - r.max_y()).max(0.0)),
        Edge::Bottom => Rect::new(r.x, to, r.width, (r.y - to).max(0.0)),
        Edge::Left => Rect::new(r.max_x(), r.y, (to - r.max_x()).max(0.0), r.height),
        Edge::Right => Rect::new(to, r.y, (r.x - to).max(0.0), r.height),
    }
}

/// Adds the panels in `p`, which is in the window `scenes[window]`, as windows of their own.
fn add_panels(
    p: &Placed,
    window: usize,
    edge: Edge,
    d: &Display,
    m: &mut dyn TextMeasurer,
    scenes: &mut Vec<WindowScene>,
) {
    for node in p.node.children() {
        let Some(panel) = &node.panel else { continue };
        let around = scenes[window].props.clone();
        let placed = place_panel(node, p.rect, around.frame, edge, d, m);
        let border = match edge {
            Edge::Top => around.frame.max_y(),
            Edge::Bottom => around.frame.y,
            Edge::Left => around.frame.max_x(),
            Edge::Right => around.frame.x,
        };
        // The mouse can go from the container to the panel without leaving them. Outside the window,
        // the gap is a part of the panel's own window.
        let frame = snap(placed.rect.union(&beside(placed.rect, edge.opposite(), border)));
        let props =
            WindowProps { frame, level: Level::Above.window_level(), blur_radius: panel.blur_radius, ..around.clone() };
        let mut scene = window_scene(&placed, props);
        scene.panel = Some(Opening { transition: panel.transition.clone(), edge });
        let hit = scene.hits.last_mut().expect("a panel is a container");
        hit.rect = frame;
        // Inside the window, what is between the container and the border counts as the panel, unless
        // something else is there.
        let way = beside(p.rect, edge, border);
        let hit = Hit { rect: way, ..hit.clone() };
        let hits = &mut scenes[window].hits;
        let behind = hits.iter().position(|h| h.id != p.node.id && p.node.id.is_within(&h.id));
        hits.insert(behind.unwrap_or(hits.len()), hit);
        scenes[window].tracking.push(way.offset(-around.frame.x, -around.frame.y));
        scenes.push(scene);
        add_panels(&placed, scenes.len() - 1, edge, d, m, scenes);
    }
    p.children.iter().for_each(|c| add_panels(c, window, edge, d, m, scenes));
}

/// A window, followed by the panels in it.
pub fn build(root: &Placed, window: &Window, d: &Display, m: &mut dyn TextMeasurer) -> Vec<WindowScene> {
    let props = WindowProps {
        frame: snap(root.rect),
        level: window.level.window_level(),
        blur_radius: window.blur_radius,
        alpha: 1.0,
        visible: !d.fullscreen || window.show_in_fullscreen,
        sticky: window.sticky,
        scale: d.scale,
    };
    let mut scenes = vec![window_scene(root, props)];
    add_panels(root, 0, window.edge, d, m, &mut scenes);
    scenes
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
    use crate::style::{Cap, Direction, Edges, Length, Panel, Style};
    use crate::testutil::{FakePlatform, container, display, text};
    use crate::tree::{Node, Shape};
    use crate::value::Color;

    fn scene(root: &Node, window: &Window) -> Vec<WindowScene> {
        let d = display(1, 1, 1000.0);
        build(&place(root, window, &d, &mut FakePlatform::new()), window, &d, &mut FakePlatform::new())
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

    /// A box of 30 by 20 points with a text and arcs in it.
    fn ring(arcs: Vec<Arc>) -> WindowScene {
        let style = Style {
            width: Length::Points(30.0),
            height: Length::Points(20.0),
            padding: Edges { left: 7.0, ..Edges::default() },
            background: solid(),
            ..Style::default()
        };
        let mut root = container(style, vec![text("a", Style::default())]);
        root.draw = arcs.into_iter().map(|arc| Shape { id: root.id.clone(), arc }).collect();
        scene(&root, &Window::default()).remove(0)
    }

    fn arc(from: f64, to: f64, thickness: f64) -> Arc {
        Arc { from, to, thickness, ..Arc::inherited(&Style::default()) }
    }

    #[test]
    fn arcs_are_between_the_background_and_the_content() {
        let s = ring(vec![arc(0.0, 1.0, 4.0), Arc { cap: Cap::Round, ..arc(0.25, 0.5, 4.0) }]);
        assert_eq!(s.layers.len(), 2);
        assert!(matches!(s.layers[1].ops[..], [DrawOp::Text { .. }]));
        let [DrawOp::Rect { .. }, whole, quarter] = &s.layers[0].ops[..] else { panic!() };
        let expected = |start, end, cap| DrawOp::Arc {
            center: Point::new(15.0, 10.0),
            radius: 8.0,
            start,
            end,
            width: 4.0,
            color: Color::WHITE,
            cap,
        };
        // From the top and all the way round, and from the right to the bottom.
        assert_eq!(*whole, expected(-TAU / 4.0, TAU * 0.75, Cap::Butt));
        assert_eq!(*quarter, expected(0.0, TAU / 4.0, Cap::Round));
    }

    #[test]
    fn arcs_are_kept_within_bounds() {
        let drawn = |arc: Arc| match ring(vec![arc]).layers[0].ops[..] {
            [_, DrawOp::Arc { radius, start, end, width, .. }] => Some((radius, width, (end - start) / TAU)),
            _ => None,
        };
        assert_eq!(drawn(arc(0.0, 3.0, 2.0)), Some((9.0, 2.0, 1.0)));
        // As thick as the circle is large, it is a pie.
        assert_eq!(drawn(arc(0.0, 0.5, 50.0)), Some((5.0, 10.0, 0.5)));
        for nothing in [arc(0.0, 0.0, 2.0), arc(0.5, 0.2, 2.0), arc(0.0, 1.0, 0.0), arc(0.0, 1.0, -1.0)] {
            assert_eq!(drawn(nothing), None);
        }
        assert_eq!(drawn(Arc { color: Color::TRANSPARENT, ..arc(0.0, 1.0, 2.0) }), None);
    }

    #[test]
    fn a_new_arc_only_redraws_its_container() {
        let changes = diff(&[ring(vec![arc(0.0, 0.5, 2.0)])], &[ring(vec![arc(0.0, 0.6, 2.0)])]);
        let [WindowChange::Update { props: None, layers, tracking: None, .. }] = &changes[..] else { panic!() };
        assert!(matches!(&layers[..], [LayerChange::Upsert { ops: Some(_), z: 0, .. }]));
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

    /// A window at `edge` with two boxes, of which the first has a panel. Returns both windows.
    fn with_panel(edge: Edge, direction: Direction) -> Vec<WindowScene> {
        let sized = |width, height| Style {
            width: Length::Points(width),
            height: Length::Points(height),
            margin: Edges { left: 5.0, right: 5.0, top: 5.0, bottom: 5.0 },
            ..Style::default()
        };
        let mut panel = container(sized(60.0, 50.0), vec![]);
        panel.panel = Some(Panel { blur_radius: 3.0, ..Panel::default() });
        let boxes = vec![container(sized(20.0, 20.0), vec![panel]), container(sized(20.0, 20.0), vec![])];
        scene(&container(Style { direction, ..Style::default() }, boxes), &Window { edge, ..Window::default() })
    }

    #[test]
    fn panels_open_away_from_the_edge() {
        for (edge, direction, window, panel, way) in [
            // 5 points from the window to the panel, and from the box to the border of the window.
            (
                Edge::Top,
                Direction::Row,
                [1470.0, 0.0, 60.0, 30.0],
                [1455.0, 30.0, 60.0, 55.0],
                [1475.0, 25.0, 20.0, 5.0],
            ),
            (
                Edge::Bottom,
                Direction::Row,
                [1470.0, 770.0, 60.0, 30.0],
                [1455.0, 715.0, 60.0, 55.0],
                [1475.0, 770.0, 20.0, 5.0],
            ),
            (
                Edge::Left,
                Direction::Column,
                [1000.0, 370.0, 30.0, 60.0],
                [1030.0, 360.0, 65.0, 50.0],
                [1025.0, 375.0, 5.0, 20.0],
            ),
            (
                Edge::Right,
                Direction::Column,
                [1970.0, 370.0, 30.0, 60.0],
                [1905.0, 360.0, 65.0, 50.0],
                [1970.0, 375.0, 5.0, 20.0],
            ),
        ] {
            let rect = |[x, y, w, h]: [f64; 4]| Rect::new(x, y, w, h);
            let s = with_panel(edge, direction);
            assert_eq!((s[0].props.frame, s[1].props.frame), (rect(window), rect(panel)), "{edge:?}");
            assert_eq!((s[1].props.level, s[1].props.blur_radius), (25, 3.0));
            let hit = s[0].hits.iter().find(|h| h.id == s[1].key).unwrap();
            assert_eq!(hit.rect, rect(way), "{edge:?}");
            assert!(s[0].tracking.contains(&hit.rect.offset(-s[0].props.frame.x, -s[0].props.frame.y)));
            assert_eq!(s[1].panel.as_ref().unwrap().edge, edge);
        }
    }

    #[test]
    fn the_way_to_a_panel_hides_nothing() {
        // The second box is below the first, between it and the panel.
        let s = with_panel(Edge::Top, Direction::Column);
        let inner = |y| s[0].hits_at(Point::new(1500.0, y))[0].id.clone();
        let boxes = [inner(10.0), inner(40.0)];
        assert_ne!(boxes[0], boxes[1]);
        assert_eq!(boxes.each_ref().map(|b| b.steps.len()), [2, 2]);
        assert_eq!((inner(27.0), inner(57.0)), (s[1].key.clone(), s[1].key.clone()));
    }
}
