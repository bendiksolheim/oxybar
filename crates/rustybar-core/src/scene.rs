//! Turns layouts into windows, layers and draw operations, and diffs them against the
//! previous frame so the platform only redraws what changed.

use std::collections::BTreeMap;

use crate::geometry::Rect;
use crate::layout::{BarLayout, ItemLayout, TextLayout};
use crate::model::Model;
use crate::platform::{DrawOp, LayerChange, WindowChange, WindowKey, WindowProps};
use crate::style::{Background, ItemStyle, Text};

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
    /// Item rects in global coordinates, top-most first, for hit-testing.
    pub hits: Vec<(String, Rect)>,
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
        ops.push(rect_op(bg, &text.background));
    }
    ops.push(DrawOp::Text {
        origin: layout.origin,
        clip: layout.clip,
        text: text.string.clone(),
        font: text.font.clone(),
        color: text.color,
    });
}

fn translate(op: DrawOp, dx: f64, dy: f64) -> DrawOp {
    match op {
        DrawOp::Rect { rect, radius, fill, border, border_width } => {
            DrawOp::Rect { rect: rect.offset(dx, dy), radius, fill, border, border_width }
        }
        DrawOp::Text { origin, clip, text, font, color } => DrawOp::Text {
            origin: crate::geometry::Point::new(origin.x + dx, origin.y + dy),
            clip: clip.offset(dx, dy),
            text,
            font,
            color,
        },
    }
}

/// One layer per item, sized to everything the item draws.
fn item_layer(style: &ItemStyle, l: &ItemLayout) -> Layer {
    let mut ops = Vec::new();
    if let Some(bg) = l.background {
        ops.push(rect_op(bg, &style.background));
    }
    if let Some(icon) = &l.icon {
        text_ops(&style.icon, icon, &mut ops);
    }
    if let Some(label) = &l.label {
        text_ops(&style.label, label, &mut ops);
    }
    let frame = l.bounds();
    let ops = ops.into_iter().map(|op| translate(op, -frame.x, -frame.y)).collect();
    Layer { key: format!("item:{}", l.name), frame, ops }
}

fn background_layer(key: &str, size: Rect, bg: &Background) -> Layer {
    let local = Rect::new(0.0, 0.0, size.width, size.height);
    Layer { key: key.to_owned(), frame: local, ops: vec![rect_op(local, bg)] }
}

fn style_of<'a>(model: &'a Model, name: &str) -> &'a ItemStyle {
    // Layouts are built from the same model, so the item always exists.
    model.item(name).map_or(&model.defaults, |i| &i.style)
}

fn hits(items: &[ItemLayout], origin: Rect) -> Vec<(String, Rect)> {
    items.iter().rev().map(|i| (i.name.clone(), i.frame.offset(origin.x, origin.y))).collect()
}

pub fn build(model: &Model, bars: &[BarLayout], scales: &BTreeMap<u32, f64>) -> Vec<WindowScene> {
    let bar = &model.bar;
    let mut scenes = Vec::new();
    for b in bars {
        let scale = scales.get(&b.display).copied().unwrap_or(2.0);
        let bar_bg = Background {
            drawing: true,
            color: bar.color,
            border_color: bar.border_color,
            border_width: bar.border_width,
            corner_radius: bar.corner_radius,
            height: 0.0,
            y_offset: 0.0,
        };
        let mut layers = vec![background_layer("bar", b.frame, &bar_bg)];
        layers.extend(b.brackets.iter().map(|br| Layer {
            key: format!("bracket:{}", br.name),
            frame: br.rect,
            ops: vec![rect_op(
                Rect::new(0.0, 0.0, br.rect.width, br.rect.height),
                &style_of(model, &br.name).background,
            )],
        }));
        layers.extend(b.items.iter().map(|i| item_layer(style_of(model, &i.name), i)));
        let mut tracking = vec![Rect::new(0.0, 0.0, b.frame.width, b.frame.height)];
        tracking.extend(b.items.iter().map(|i| i.frame));
        scenes.push(WindowScene {
            key: WindowKey::Bar { display: b.display },
            props: WindowProps {
                frame: b.frame,
                level: bar.topmost.level(),
                blur_radius: bar.blur_radius,
                visible: b.visible,
                sticky: bar.sticky,
                scale,
            },
            layers,
            tracking,
            hits: hits(&b.items, b.frame),
        });

        for p in &b.popups {
            let popup = &style_of(model, &p.host).popup;
            let mut layers = vec![background_layer("popup", p.frame, &popup.background)];
            layers.extend(p.items.iter().map(|i| item_layer(style_of(model, &i.name), i)));
            let mut tracking = vec![Rect::new(0.0, 0.0, p.frame.width, p.frame.height)];
            tracking.extend(p.items.iter().map(|i| i.frame));
            scenes.push(WindowScene {
                key: WindowKey::Popup { display: b.display, host: p.host.clone() },
                props: WindowProps {
                    frame: p.frame,
                    level: if popup.topmost { POPUP_LEVEL } else { bar.topmost.level() + 1 },
                    blur_radius: popup.blur_radius,
                    visible: b.visible,
                    sticky: bar.sticky,
                    scale,
                },
                layers,
                tracking,
                hits: hits(&p.items, p.frame),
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
    use crate::model::{ItemKind, Target};
    use crate::testutil::{FakePlatform, display};
    use crate::value::{Color, Value};

    fn scenes(m: &Model) -> Vec<WindowScene> {
        let bars = layout(m, &[display(1, 1, 0.0)], &mut FakePlatform::new());
        build(m, &bars, &BTreeMap::from([(1, 2.0)]))
    }

    fn base() -> Model {
        let mut m = Model::default();
        m.bar.height = 30.0;
        m.bar.corner_radius = 100.0;
        m.add("a", ItemKind::Item).unwrap();
        let a = Target::Item("a".into());
        m.set(&a, "position", &Value::from("left")).unwrap();
        m.set(&a, "icon.string", &Value::from("i")).unwrap();
        m.set(&a, "icon.background.drawing", &Value::from(true)).unwrap();
        m.set(&a, "label.string", &Value::from("ab")).unwrap();
        m.set(&a, "background.drawing", &Value::from(true)).unwrap();
        m.set(&a, "padding_left", &Value::from(10.0)).unwrap();
        m
    }

    #[test]
    fn builds_bar_layers() {
        let mut m = base();
        m.add("br", ItemKind::Bracket { members: vec!["a".into()] }).unwrap();
        let s = scenes(&m);
        assert_eq!(s.len(), 1);
        let w = &s[0];
        assert_eq!(w.key, WindowKey::Bar { display: 1 });
        assert_eq!(w.props.level, -20);
        assert_eq!(w.props.scale, 2.0);
        let keys: Vec<_> = w.layers.iter().map(|l| l.key.as_str()).collect();
        assert_eq!(keys, ["bar", "bracket:br", "item:a"]);
        // Corner radius is clamped to half the smaller side.
        assert!(matches!(w.layers[0].ops[0], DrawOp::Rect { radius: 15.0, .. }));
        let item = &w.layers[2];
        assert_eq!(item.frame, Rect::new(10.0, 0.0, 30.0, 30.0));
        assert_eq!(item.ops.len(), 4);
        assert!(matches!(&item.ops[3], DrawOp::Text { origin, text, .. } if text == "ab" && origin.x == 10.0));
        assert_eq!(w.tracking, vec![Rect::new(0.0, 0.0, 1000.0, 30.0), Rect::new(10.0, 0.0, 30.0, 30.0)]);
        assert_eq!(w.hits, vec![("a".to_owned(), Rect::new(10.0, 0.0, 30.0, 30.0))]);
    }

    #[test]
    fn builds_popup_windows() {
        let mut m = base();
        m.add("child", ItemKind::Item).unwrap();
        let c = Target::Item("child".into());
        m.set(&c, "position", &Value::from("popup.a")).unwrap();
        m.set(&c, "label.string", &Value::from("c")).unwrap();
        let a = Target::Item("a".into());
        m.set(&a, "popup.drawing", &Value::from(true)).unwrap();
        m.set(&a, "popup.blur_radius", &Value::from(20.0)).unwrap();
        let s = scenes(&m);
        let p = &s[1];
        assert_eq!(p.key, WindowKey::Popup { display: 1, host: "a".into() });
        assert_eq!(p.props.level, POPUP_LEVEL);
        assert_eq!(p.props.blur_radius, 20.0);
        assert_eq!(p.props.frame, Rect::new(10.0, 30.0, 10.0, 30.0));
        assert_eq!(p.layers.iter().map(|l| l.key.as_str()).collect::<Vec<_>>(), ["popup", "item:child"]);
        assert_eq!(p.hits[0].1, Rect::new(10.0, 30.0, 10.0, 30.0));
        m.set(&a, "popup.topmost", &Value::from(false)).unwrap();
        assert_eq!(scenes(&m)[1].props.level, -19);
    }

    #[test]
    fn icon_only_item() {
        let mut m = base();
        m.set(&Target::Item("a".into()), "label.drawing", &Value::from(false)).unwrap();
        assert_eq!(scenes(&m)[0].layers[1].ops.len(), 3);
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
        m.set(&Target::Item("a".into()), "label.color", &Value::Color(Color(0xff00ff00))).unwrap();
        let new = scenes(&m);
        let changes = diff(&old, &new);
        assert_eq!(changes.len(), 1);
        let WindowChange::Update { props, layers, tracking, .. } = &changes[0] else { panic!() };
        assert!(props.is_none() && tracking.is_none());
        assert!(matches!(&layers[..], [LayerChange::Upsert { key, ops: Some(_), z: 1, .. }] if key == "item:a"));

        // Moving the item changes its frame and tracking but not its drawing.
        m.set(&Target::Item("a".into()), "padding_left", &Value::from(20.0)).unwrap();
        let moved = scenes(&m);
        let WindowChange::Update { layers, tracking, .. } = &diff(&new, &moved)[0] else { panic!() };
        assert!(tracking.is_some());
        assert!(matches!(&layers[..], [LayerChange::Upsert { ops: None, .. }]));

        // Removing the item removes its layer.
        m.remove("a").unwrap();
        let gone = scenes(&m);
        let WindowChange::Update { layers, .. } = &diff(&moved, &gone)[0] else { panic!() };
        assert_eq!(layers, &vec![LayerChange::Remove { key: "item:a".into() }]);

        // Changing the bar's level updates the window props only.
        m.bar.topmost = crate::style::Topmost::On;
        let WindowChange::Update { props, layers, .. } = &diff(&gone, &scenes(&m))[0] else { panic!() };
        assert!(props.is_some() && layers.is_empty());
    }
}
