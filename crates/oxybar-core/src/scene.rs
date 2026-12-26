//! Turns layouts into windows, layers and draw operations, and diffs them against the
//! previous frame so the platform only redraws what changed.

use std::collections::BTreeMap;

use crate::geometry::{Point, Rect};
use crate::layout::{BarLayout, BoxLayout, ContentLayout, ItemLayout, TextLayout};
use crate::model::{Item, Model};
use crate::platform::{DrawOp, LayerChange, WindowChange, WindowKey, WindowProps};
use crate::style::Background;
use crate::view::{Id, Text, View};

/// SketchyBar's popup level, and the level used when popups are not topmost.
pub const POPUP_LEVEL: i32 = 101;

#[derive(Debug, Clone, PartialEq)]
pub struct Layer {
    pub key: String,
    /// Window-local frame.
    pub frame: Rect,
    /// Layer-local draw operations.
    pub ops: Vec<DrawOp>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct WindowScene {
    pub key: WindowKey,
    pub props: WindowProps,
    pub layers: Vec<Layer>,
    pub tracking: Vec<Rect>,
    /// What reacts to the mouse, top-most first.
    pub hits: Vec<Hit>,
}

/// An area that reacts to the mouse: a widget, or a container in one. Rects are global.
#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub widget: String,
    /// The widget's own area.
    pub rect: Rect,
    /// The container and those around it, from the inside out. Empty for the widget itself.
    pub containers: Vec<(Id, Rect)>,
}

impl Hit {
    pub fn contains(&self, p: Point) -> bool {
        self.containers.first().map_or(self.rect, |c| c.1).contains(p)
    }

    /// The keys of the containers it is in.
    pub fn keys(&self) -> Vec<String> {
        self.containers.iter().filter_map(|(id, _)| id.own_key().cloned()).collect()
    }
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

fn text_ops(text: &Text, layout: &TextLayout, ops: &mut Vec<DrawOp>) {
    if let Some(bg) = layout.background {
        ops.push(rect_op(bg, &text.style.background));
    }
    ops.push(DrawOp::Text {
        origin: layout.origin,
        clip: layout.clip,
        text: text.string.clone(),
        font: text.style.font.clone(),
        color: text.style.color,
    });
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

/// Draws a widget or container, and then what is inside.
fn box_ops(view: &View, layout: &BoxLayout, ops: &mut Vec<DrawOp>) {
    if let Some(bg) = layout.background {
        ops.push(rect_op(bg, &view.style.background));
    }
    for (content, layout) in view.content.iter().zip(&layout.content) {
        match layout {
            Some(ContentLayout::Text(layout)) => text_ops(content.text(), layout, ops),
            Some(ContentLayout::Container(layout)) => box_ops(&content.container().view, layout, ops),
            None => {}
        }
    }
}

/// One layer per item, sized to everything the item draws.
fn item_layer(model: &Model, l: &ItemLayout) -> Layer {
    let mut ops = Vec::new();
    box_ops(view_of(model, l), &l.root, &mut ops);
    let frame = l.root.bounds();
    let ops = ops.into_iter().map(|op| translate(op, -frame.x, -frame.y)).collect();
    Layer { key: format!("item:{}", l.name), frame, ops }
}

fn background_layer(key: &str, size: Rect, bg: &Background) -> Layer {
    let local = Rect::new(0.0, 0.0, size.width, size.height);
    Layer { key: key.to_owned(), frame: local, ops: vec![rect_op(local, bg)] }
}

fn item_of<'a>(model: &'a Model, name: &str) -> &'a Item {
    model.item(name).expect("layouts are built from the same model")
}

fn view_of<'a>(model: &'a Model, l: &ItemLayout) -> &'a View {
    item_of(model, &l.name).view.as_ref().expect("only items with a view are laid out")
}

/// Adds a hit for each container in a view, those around it before the ones inside.
fn container_hits(view: &View, layout: &BoxLayout, around: &Hit, origin: Rect, out: &mut Vec<Hit>) {
    for (content, layout) in view.content.iter().zip(&layout.content) {
        let Some(ContentLayout::Container(layout)) = layout else { continue };
        let container = content.container();
        let mut hit = around.clone();
        hit.containers.insert(0, (container.id.clone(), layout.frame.offset(origin.x, origin.y)));
        out.push(hit.clone());
        container_hits(&container.view, layout, &hit, origin, out);
    }
}

/// What reacts to the mouse in a window at `origin`, top-most first.
fn hits(model: &Model, items: &[ItemLayout], origin: Rect) -> Vec<Hit> {
    let mut out = Vec::new();
    for i in items {
        let rect = i.root.frame.offset(origin.x, origin.y);
        let widget = Hit { widget: i.name.clone(), rect, containers: Vec::new() };
        out.push(widget.clone());
        container_hits(view_of(model, i), &i.root, &widget, origin, &mut out);
    }
    out.reverse();
    out
}

/// The areas where a window at `frame` must know that the mouse comes or goes: the window, its
/// items, and the containers whose views can ask about it.
fn tracking(frame: Rect, items: &[ItemLayout], hits: &[Hit]) -> Vec<Rect> {
    let keyed = |h: &Hit| h.containers.first().filter(|(id, _)| id.own_key().is_some()).map(|c| c.1);
    let mut out = vec![Rect::new(0.0, 0.0, frame.width, frame.height)];
    out.extend(items.iter().map(|i| i.root.frame));
    out.extend(hits.iter().rev().filter_map(keyed).map(|r| r.offset(-frame.x, -frame.y)));
    out
}

pub fn build(model: &Model, bars: &[BarLayout], scales: &BTreeMap<u32, f64>) -> Vec<WindowScene> {
    let bar = &model.bar;
    let mut scenes = Vec::new();
    for b in bars {
        let scale = scales.get(&b.display).copied().unwrap_or(2.0);
        let bg = &bar.style.background;
        let bar_bg = Background {
            color: bg.color,
            border_color: bg.border_color,
            border_width: bg.border_width,
            corner_radius: bg.corner_radius,
        };
        let mut layers = vec![background_layer("bar", b.frame, &bar_bg)];
        for g in &b.groups {
            let group = model.groups.iter().find(|m| m.name == g.name);
            let group = group.expect("layouts are built from the same model");
            let ops = vec![rect_op(Rect::new(0.0, 0.0, g.rect.width, g.rect.height), &group.style.background)];
            layers.push(Layer { key: format!("group:{}", g.name), frame: g.rect, ops });
        }
        layers.extend(b.items.iter().map(|i| item_layer(model, i)));
        let bar_hits = hits(model, &b.items, b.frame);
        scenes.push(WindowScene {
            key: WindowKey::Bar { display: b.display },
            props: WindowProps {
                frame: b.frame,
                level: bar.level.window_level(),
                blur_radius: bg.blur_radius,
                visible: b.visible,
                sticky: bar.sticky,
                scale,
            },
            layers,
            tracking: tracking(b.frame, &b.items, &bar_hits),
            hits: bar_hits,
        });

        for p in &b.popups {
            let popup = &item_of(model, &p.host).popup;
            let mut layers = vec![background_layer("popup", p.frame, &popup.background)];
            layers.extend(p.items.iter().map(|i| item_layer(model, i)));
            let popup_hits = hits(model, &p.items, p.frame);
            scenes.push(WindowScene {
                key: WindowKey::Popup { display: b.display, host: p.host.clone() },
                props: WindowProps {
                    frame: p.frame,
                    level: if popup.topmost { POPUP_LEVEL } else { bar.level.window_level() + 1 },
                    blur_radius: popup.blur_radius,
                    visible: b.visible,
                    sticky: bar.sticky,
                    scale,
                },
                layers,
                tracking: tracking(p.frame, &p.items, &popup_hits),
                hits: popup_hits,
            });
        }
    }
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
    use crate::layout::layout;
    use crate::model::Group;
    use crate::style::{Edges, GroupStyle, Level, Position, WidgetStyle};
    use crate::testutil::{FakePlatform, container, display, item, text_style};
    use crate::value::Color;
    use crate::view::Content;

    fn scenes(m: &Model) -> Vec<WindowScene> {
        let bars = layout(m, &[display(1, 1, 0.0)], &mut FakePlatform::new());
        build(m, &bars, &BTreeMap::from([(1, 2.0)]))
    }

    fn solid() -> Background {
        Background { color: Color::WHITE, ..Background::default() }
    }

    fn view(m: &mut Model) -> &mut View {
        m.items[0].view.as_mut().unwrap()
    }

    fn base() -> Model {
        let mut m = Model::default();
        m.bar.style.height = 30.0;
        m.bar.style.background.corner_radius = 100.0;
        m.add(item("a", Position::Left, &["i", "", "ab"])).unwrap();
        let v = view(&mut m);
        text_style(&mut v.content[0]).background = solid();
        v.style.background = solid();
        v.style.margin = Edges { left: 10.0, right: 0.0 };
        m
    }

    #[test]
    fn builds_bar_layers() {
        let mut m = base();
        let style = GroupStyle { background: solid(), ..GroupStyle::default() };
        m.groups.push(Group { name: "g".into(), style });
        m.items[0].groups = vec![0];
        let s = scenes(&m);
        assert_eq!(s.len(), 1);
        let w = &s[0];
        assert_eq!(w.key, WindowKey::Bar { display: 1 });
        assert_eq!(w.props.level, -20);
        assert_eq!(w.props.scale, 2.0);
        let keys: Vec<_> = w.layers.iter().map(|l| l.key.as_str()).collect();
        assert_eq!(keys, ["bar", "group:g", "item:a"]);
        // Corner radius is clamped to half the smaller side.
        assert!(matches!(w.layers[0].ops[0], DrawOp::Rect { radius: 15.0, .. }));
        let item = &w.layers[2];
        assert_eq!(item.frame, Rect::new(10.0, 0.0, 30.0, 30.0));
        // The widget's background, the first text's background, and two texts: the empty one is skipped.
        assert_eq!(item.ops.len(), 4);
        assert!(matches!(&item.ops[3], DrawOp::Text { origin, text, .. } if text == "ab" && origin.x == 10.0));
        assert_eq!(w.tracking, vec![Rect::new(0.0, 0.0, 1000.0, 30.0), Rect::new(10.0, 0.0, 30.0, 30.0)]);
        let hit = Hit { widget: "a".into(), rect: Rect::new(10.0, 0.0, 30.0, 30.0), containers: vec![] };
        assert_eq!(w.hits, [hit]);
    }

    #[test]
    fn containers_draw_and_react_inside_their_widget() {
        let mut m = base();
        let mut outer = container(WidgetStyle { background: solid(), ..WidgetStyle::default() }, &["o"]);
        outer.id = Id::default().child(Some(&"outer".to_owned()), 0);
        let mut inner = container(WidgetStyle::default(), &["in"]);
        inner.id = outer.id.child(None, 1);
        let (outer_id, inner_id) = (outer.id.clone(), inner.id.clone());
        outer.view.content.push(Content::Container(inner));
        view(&mut m).content = vec![Content::Container(outer)];
        // A second display, so global and local coordinates differ.
        let bars = layout(&m, &[display(1, 1, 1000.0)], &mut FakePlatform::new());
        let w = &build(&m, &bars, &BTreeMap::new())[0];
        // Backgrounds of the widget and the container, then the texts.
        let texts = |op: &DrawOp| if let DrawOp::Text { text, .. } = op { text.clone() } else { "rect".into() };
        assert_eq!(w.layers[1].ops.iter().map(texts).collect::<Vec<_>>(), ["rect", "rect", "o", "in"]);

        let widget = Rect::new(1010.0, 0.0, 30.0, 30.0);
        let inner = (inner_id, Rect::new(1020.0, 0.0, 20.0, 30.0));
        let outer = (outer_id, widget);
        let hit = |containers: &[&(Id, Rect)]| {
            let containers = containers.iter().map(|c| (*c).clone()).collect();
            Hit { widget: "a".into(), rect: widget, containers }
        };
        assert_eq!(w.hits, [hit(&[&inner, &outer]), hit(&[&outer]), hit(&[])]);
        assert_eq!(w.hits.iter().map(Hit::keys).collect::<Vec<_>>(), [vec!["outer"], vec!["outer"], vec![]]);
        let over = |x: f64| w.hits.iter().position(|h| h.contains(Point::new(x, 5.0)));
        assert_eq!([over(1025.0), over(1015.0), over(1050.0)], [Some(0), Some(1), None]);
        // The container without a key can't be asked about, so the window doesn't track it.
        let local = Rect::new(10.0, 0.0, 30.0, 30.0);
        assert_eq!(w.tracking, [Rect::new(0.0, 0.0, 1000.0, 30.0), local, local]);
    }

    #[test]
    fn builds_popup_windows() {
        let mut m = base();
        m.add(item("child", Position::Popup("a".into()), &["c"])).unwrap();
        m.items[0].popup.open = true;
        m.items[0].popup.blur_radius = 20.0;
        let s = scenes(&m);
        let p = &s[1];
        assert_eq!(p.key, WindowKey::Popup { display: 1, host: "a".into() });
        assert_eq!(p.props.level, POPUP_LEVEL);
        assert_eq!(p.props.blur_radius, 20.0);
        assert_eq!(p.props.frame, Rect::new(10.0, 30.0, 10.0, 30.0));
        assert_eq!(p.layers.iter().map(|l| l.key.as_str()).collect::<Vec<_>>(), ["popup", "item:child"]);
        assert_eq!(p.hits[0].rect, Rect::new(10.0, 30.0, 10.0, 30.0));
        m.items[0].popup.topmost = false;
        assert_eq!(scenes(&m)[1].props.level, -19);
    }

    #[test]
    fn missing_scale_defaults_to_two() {
        let m = base();
        let bars = layout(&m, &[display(5, 1, 0.0)], &mut FakePlatform::new());
        assert_eq!(build(&m, &bars, &BTreeMap::new())[0].props.scale, 2.0);
    }

    #[test]
    fn diff_from_nothing_creates_everything() {
        let s = scenes(&base());
        let changes = diff(&[], &s);
        let WindowChange::Update { props, layers, tracking, .. } = &changes[0] else { panic!() };
        assert!(props.is_some() && tracking.is_some());
        assert_eq!(layers.len(), 2);
        assert!(layers.iter().all(|l| matches!(l, LayerChange::Upsert { ops: Some(_), .. })));
        assert!(diff(&s, &s).is_empty());
        assert_eq!(diff(&s, &[]), vec![WindowChange::Close { key: WindowKey::Bar { display: 1 } }]);
    }

    #[test]
    fn diff_sends_only_changes() {
        let mut m = base();
        let old = scenes(&m);
        // Changing only a colour redraws the item but keeps window props and tracking.
        text_style(&mut view(&mut m).content[2]).color = Color(0xff00ff00);
        let new = scenes(&m);
        let changes = diff(&old, &new);
        assert_eq!(changes.len(), 1);
        let WindowChange::Update { props, layers, tracking, .. } = &changes[0] else { panic!() };
        assert!(props.is_none() && tracking.is_none());
        assert!(matches!(&layers[..], [LayerChange::Upsert { key, ops: Some(_), z: 1, .. }] if key == "item:a"));

        // Moving the item changes its frame and tracking but not its drawing.
        view(&mut m).style.margin.left = 20.0;
        let moved = scenes(&m);
        let WindowChange::Update { layers, tracking, .. } = &diff(&new, &moved)[0] else { panic!() };
        assert!(tracking.is_some());
        assert!(matches!(&layers[..], [LayerChange::Upsert { ops: None, .. }]));

        // Hiding the item removes its layer.
        m.items[0].view = None;
        let gone = scenes(&m);
        let WindowChange::Update { layers, .. } = &diff(&moved, &gone)[0] else { panic!() };
        assert_eq!(layers, &vec![LayerChange::Remove { key: "item:a".into() }]);

        // Changing the bar's level updates the window props only.
        m.bar.level = Level::Above;
        let WindowChange::Update { props, layers, .. } = &diff(&gone, &scenes(&m))[0] else { panic!() };
        assert!(props.is_some() && layers.is_empty());
    }
}
