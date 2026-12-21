//! Pure layout: turns the model plus display information into frames.
//!
//! Bar items are placed with five independent cursors (left, right, center, and either side of
//! the notch) exactly like SketchyBar. All rects are top-left origin. Item rects are relative
//! to their container (bar or popup); bar and popup frames are global.

use crate::geometry::{Point, Rect};
use crate::model::{Item, ItemKind, Model};
use crate::platform::{Display, TextMetrics};
use crate::style::{Background, BarPosition, Font, ItemStyle, Position, Text};

pub trait TextMeasurer {
    fn measure(&mut self, text: &str, font: &Font) -> TextMetrics;
}

impl<P: crate::platform::Platform + ?Sized> TextMeasurer for P {
    fn measure(&mut self, text: &str, font: &Font) -> TextMetrics {
        self.measure_text(text, font)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct TextLayout {
    /// Start of the baseline.
    pub origin: Point,
    /// The box the text is clipped to.
    pub clip: Rect,
    pub background: Option<Rect>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ItemLayout {
    pub name: String,
    /// The item's own box: full row height, item length wide.
    pub frame: Rect,
    pub background: Option<Rect>,
    pub icon: Option<TextLayout>,
    pub label: Option<TextLayout>,
}

impl ItemLayout {
    /// Everything the item draws, so its layer can be sized to fit.
    pub fn bounds(&self) -> Rect {
        let texts = [&self.icon, &self.label].into_iter().flatten();
        let rects = self.background.iter().chain(texts.flat_map(|t| t.background.iter()));
        rects.fold(self.frame, |acc, r| acc.union(r))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct GroupLayout {
    pub name: String,
    pub rect: Rect,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PopupLayout {
    pub host: String,
    pub frame: Rect,
    pub items: Vec<ItemLayout>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BarLayout {
    pub display: u32,
    pub frame: Rect,
    pub visible: bool,
    pub items: Vec<ItemLayout>,
    pub groups: Vec<GroupLayout>,
    pub popups: Vec<PopupLayout>,
}

/// Measured widths of an item's parts.
struct Measured {
    icon: Option<(f64, TextMetrics)>,
    label: Option<(f64, TextMetrics)>,
    content: f64,
    length: f64,
}

fn measure_text(text: &Text, m: &mut dyn TextMeasurer) -> Option<(f64, TextMetrics)> {
    if !text.drawing || (text.string.is_empty() && text.width.is_none()) {
        return None;
    }
    let metrics = m.measure(&text.string, &text.font);
    let width = text.width.unwrap_or(metrics.width);
    Some((text.padding_left + width + text.padding_right, metrics))
}

fn measure(style: &ItemStyle, m: &mut dyn TextMeasurer) -> Measured {
    let icon = measure_text(&style.icon, m);
    let label = measure_text(&style.label, m);
    let content = icon.map_or(0.0, |i| i.0) + label.map_or(0.0, |l| l.0);
    Measured { icon, label, content, length: style.width.unwrap_or(content) }
}

/// Vertical extent of a background centred on `center_y` in a row of `row_height`.
fn background_rect(bg: &Background, x: f64, width: f64, center_y: f64, row_height: f64) -> Option<Rect> {
    bg.drawing.then(|| {
        let h = if bg.height > 0.0 { bg.height } else { row_height };
        Rect::new(x, center_y - h / 2.0 + bg.y_offset, width, h)
    })
}

fn layout_text(text: &Text, x: f64, (width, metrics): (f64, TextMetrics), center_y: f64, row_h: f64) -> TextLayout {
    let text_w = width - text.padding_left - text.padding_right;
    let cy = center_y + text.y_offset;
    let height = metrics.ascent + metrics.descent;
    let inner = text.align.offset(text_w, metrics.width);
    let clip = Rect::new(x + text.padding_left, cy - height / 2.0, text_w, height);
    TextLayout {
        origin: Point::new(clip.x + inner, cy + (metrics.ascent - metrics.descent) / 2.0),
        clip,
        background: background_rect(&text.background, x, width, cy, row_h),
    }
}

fn layout_item(item: &Item, measured: &Measured, x: f64, y: f64, row_h: f64) -> ItemLayout {
    let s = &item.style;
    let center_y = y + row_h / 2.0 + s.y_offset;
    let start = x + s.align.offset(measured.length, measured.content);
    let icon = measured.icon.map(|i| layout_text(&s.icon, start, i, center_y, row_h));
    let label_x = start + measured.icon.map_or(0.0, |i| i.0);
    let label = measured.label.map(|l| layout_text(&s.label, label_x, l, center_y, row_h));
    ItemLayout {
        name: item.name.clone(),
        frame: Rect::new(x, y, measured.length, row_h),
        background: background_rect(&s.background, x, measured.length, center_y, row_h),
        icon,
        label,
    }
}

pub fn bar_frame(model: &Model, d: &Display) -> Rect {
    let bar = &model.bar;
    let x = d.frame.x + bar.margin;
    let width = d.frame.width - 2.0 * bar.margin;
    let y = match bar.position {
        BarPosition::Top => {
            let below_menu = d.menu_bar_visible && bar.topmost != crate::style::Topmost::On;
            d.frame.y + bar.y_offset + if below_menu { d.menu_bar_height } else { 0.0 }
        }
        BarPosition::Bottom => d.frame.max_y() - bar.height - bar.y_offset,
    };
    Rect::new(x, y, width, bar.height)
}

fn shown_on(style: &ItemStyle, d: &Display) -> bool {
    style.drawing && style.display.matches(d.arrangement, d.is_main, d.is_active)
}

pub fn layout(model: &Model, displays: &[Display], m: &mut dyn TextMeasurer) -> Vec<BarLayout> {
    displays
        .iter()
        .filter(|d| model.bar.display.matches(d.arrangement, d.is_main, d.is_active))
        .map(|d| layout_bar(model, d, m))
        .collect()
}

fn layout_bar(model: &Model, d: &Display, m: &mut dyn TextMeasurer) -> BarLayout {
    let frame = bar_frame(model, d);
    let bar = &model.bar;
    let h = frame.height;
    let notch = if d.notch_height > 0.0 { bar.notch_width } else { 0.0 };

    let placed: Vec<(&Item, Measured)> = model
        .items
        .iter()
        .filter(|i| i.kind == ItemKind::Item && shown_on(&i.style, d))
        .filter(|i| !matches!(i.style.position, Position::Popup(_)))
        .map(|i| (i, measure(&i.style, m)))
        .collect();

    let span = |p: &ItemStyle, len: f64| p.padding_left + len + p.padding_right;
    let center_total: f64 = placed
        .iter()
        .filter(|(i, _)| i.style.position == Position::Center)
        .map(|(i, me)| span(&i.style, me.length))
        .sum();

    let mut left = bar.padding_left;
    let mut right = frame.width - bar.padding_right;
    let mut center = (frame.width - center_total) / 2.0;
    let mut center_right = (frame.width + notch) / 2.0;
    let mut center_left = (frame.width - notch) / 2.0;

    let items: Vec<ItemLayout> = placed
        .iter()
        .map(|(item, me)| {
            let s = &item.style;
            let x = match &s.position {
                Position::Left | Position::Center | Position::CenterRight | Position::Popup(_) => {
                    let cursor = match s.position {
                        Position::Left => &mut left,
                        Position::Center => &mut center,
                        _ => &mut center_right,
                    };
                    let x = *cursor + s.padding_left;
                    *cursor += span(s, me.length);
                    x
                }
                Position::Right | Position::CenterLeft => {
                    let cursor = if s.position == Position::Right { &mut right } else { &mut center_left };
                    *cursor -= span(s, me.length);
                    *cursor + s.padding_left
                }
            };
            layout_item(item, me, x, 0.0, h)
        })
        .collect();

    let groups = model
        .items
        .iter()
        .filter(|i| shown_on(&i.style, d))
        .filter_map(|i| match &i.kind {
            ItemKind::Group { members } => layout_group(i, members, &items, h),
            ItemKind::Item => None,
        })
        .collect();

    let popups = items
        .iter()
        .filter_map(|host| {
            let item = model.item(&host.name)?;
            item.style.popup.drawing.then(|| layout_popup(model, item, host, frame, m))
        })
        .collect();

    BarLayout {
        display: d.id,
        frame,
        visible: !bar.hidden && (!d.fullscreen || bar.show_in_fullscreen),
        items,
        groups,
        popups,
    }
}

fn layout_group(item: &Item, members: &[String], items: &[ItemLayout], h: f64) -> Option<GroupLayout> {
    let rects: Vec<Rect> = items.iter().filter(|l| members.contains(&l.name)).map(|l| l.frame).collect();
    let span = rects.iter().skip(1).fold(*rects.first()?, |acc, r| acc.union(r));
    let center_y = h / 2.0 + item.style.y_offset;
    let mut bg = item.style.background.clone();
    bg.drawing = true;
    let rect = background_rect(&bg, span.x, span.width, center_y, h)?;
    Some(GroupLayout { name: item.name.clone(), rect })
}

fn layout_popup(
    model: &Model,
    host: &Item,
    host_layout: &ItemLayout,
    bar: Rect,
    m: &mut dyn TextMeasurer,
) -> PopupLayout {
    let p = &host.style.popup;
    let row_h = if p.height > 0.0 { p.height } else { bar.height };
    let children: Vec<(&Item, Measured)> = model
        .items
        .iter()
        .filter(|i| i.style.drawing && i.style.position == Position::Popup(host.name.clone()))
        .map(|i| (i, measure(&i.style, m)))
        .collect();

    let mut items = Vec::with_capacity(children.len());
    let (mut cursor, mut width, mut height) = (0.0_f64, 0.0_f64, 0.0_f64);
    for (item, me) in &children {
        let s = &item.style;
        let span = s.padding_left + me.length + s.padding_right;
        if p.horizontal {
            items.push(layout_item(item, me, cursor + s.padding_left, 0.0, row_h));
            cursor += span;
            width = cursor;
            height = row_h;
        } else {
            items.push(layout_item(item, me, s.padding_left, cursor, row_h));
            cursor += row_h;
            width = width.max(span);
            height = cursor;
        }
    }

    let x = bar.x + host_layout.frame.x + (host_layout.frame.width - width) * align_factor(p.align);
    let y = match model.bar.position {
        BarPosition::Top => bar.max_y() + p.y_offset,
        BarPosition::Bottom => bar.y - height - p.y_offset,
    };
    PopupLayout { host: host.name.clone(), frame: Rect::new(x, y, width, height), items }
}

/// Where a popup sits relative to its host: 0 = left edges aligned, 1 = right edges aligned.
fn align_factor(align: crate::style::Align) -> f64 {
    match align {
        crate::style::Align::Left => 0.0,
        crate::style::Align::Center => 0.5,
        crate::style::Align::Right => 1.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{ItemKind, Target};
    use crate::testutil::{FakePlatform, display};
    use crate::value::Value;

    fn model(items: &[(&str, &[(&str, Value)])]) -> Model {
        let mut m = Model::default();
        m.bar.height = 30.0;
        for (name, props) in items {
            m.add(name, ItemKind::Item).unwrap();
            for (k, v) in *props {
                if *k == "position" {
                    m.items.last_mut().unwrap().style.position = position(v);
                } else {
                    m.set(&Target::Item((*name).into()), k, v).unwrap();
                }
            }
        }
        m
    }

    /// Positions by their SketchyBar names; `rustybar.bar` sets them in real use.
    fn position(v: &Value) -> Position {
        let Value::Str(s) = v else { panic!("position must be a string") };
        match s.as_str() {
            "left" => Position::Left,
            "right" => Position::Right,
            "center" => Position::Center,
            "q" => Position::CenterLeft,
            "e" => Position::CenterRight,
            p => Position::Popup(p.strip_prefix("popup.").unwrap().to_owned()),
        }
    }

    fn run(m: &Model) -> Vec<BarLayout> {
        layout(m, &[display(1, 1, 0.0)], &mut FakePlatform::new())
    }

    fn frames(bar: &BarLayout) -> Vec<(String, f64, f64)> {
        bar.items.iter().map(|i| (i.name.clone(), i.frame.x, i.frame.width)).collect()
    }

    fn s(v: &str) -> Value {
        Value::from(v)
    }
    fn n(v: f64) -> Value {
        Value::from(v)
    }

    #[test]
    fn cursors_place_items_like_sketchybar() {
        let mut m = model(&[
            ("l1", &[("position", s("left")), ("label.string", s("ab")), ("padding_left", n(5.0))]),
            ("l2", &[("position", s("left")), ("label.string", s("abc")), ("padding_right", n(3.0))]),
            ("r1", &[("position", s("right")), ("label.string", s("a")), ("padding_right", n(4.0))]),
            ("r2", &[("position", s("right")), ("label.string", s("ab"))]),
            ("c1", &[("position", s("center")), ("label.string", s("abcd"))]),
            ("c2", &[("position", s("center")), ("label.string", s("ab")), ("padding_left", n(10.0))]),
            ("q1", &[("position", s("q")), ("label.string", s("a"))]),
            ("e1", &[("position", s("e")), ("label.string", s("a"))]),
        ]);
        m.bar.padding_left = 10.0;
        m.bar.padding_right = 10.0;
        let bars = run(&m);
        let f = frames(&bars[0]);
        assert_eq!(f[0], ("l1".into(), 15.0, 20.0));
        assert_eq!(f[1], ("l2".into(), 35.0, 30.0));
        assert_eq!(f[2], ("r1".into(), 976.0, 10.0));
        assert_eq!(f[3], ("r2".into(), 956.0, 20.0));
        // centre group is 40 + 10 + 20 = 70 wide.
        assert_eq!(f[4], ("c1".into(), 465.0, 40.0));
        assert_eq!(f[5], ("c2".into(), 515.0, 20.0));
        // no notch on this display: q grows left from the middle, e grows right.
        assert_eq!(f[6], ("q1".into(), 490.0, 10.0));
        assert_eq!(f[7], ("e1".into(), 500.0, 10.0));
    }

    #[test]
    fn notch_splits_the_centre() {
        let m = model(&[
            ("q1", &[("position", s("q")), ("label.string", s("a"))]),
            ("e1", &[("position", s("e")), ("label.string", s("a"))]),
        ]);
        let mut d = display(1, 1, 0.0);
        d.notch_height = 32.0;
        let bars = layout(&m, &[d], &mut FakePlatform::new());
        let f = frames(&bars[0]);
        assert_eq!(f[0].1, 390.0);
        assert_eq!(f[1].1, 600.0);
    }

    #[test]
    fn item_contents_and_backgrounds() {
        let m = model(&[(
            "a",
            &[
                ("icon.string", s("I")),
                ("icon.padding_left", n(2.0)),
                ("icon.padding_right", n(3.0)),
                ("icon.background.drawing", Value::from(true)),
                ("icon.background.height", n(20.0)),
                ("label.string", s("LL")),
                ("label.y_offset", n(1.0)),
                ("label.width", n(40.0)),
                ("label.align", s("center")),
                ("width", n(100.0)),
                ("align", s("right")),
                ("background.drawing", Value::from(true)),
                ("background.y_offset", n(2.0)),
                ("y_offset", n(-1.0)),
            ],
        )]);
        let bars = run(&m);
        let a = &bars[0].items[0];
        // icon 2+10+3 = 15, label 40 → content 55 right-aligned in 100.
        assert_eq!(a.frame, Rect::new(1000.0 - 100.0, 0.0, 100.0, 30.0));
        let icon = a.icon.as_ref().unwrap();
        assert_eq!(icon.clip, Rect::new(947.0, 7.0, 10.0, 14.0));
        assert_eq!(icon.origin, Point::new(947.0, 17.0));
        assert_eq!(icon.background, Some(Rect::new(945.0, 4.0, 15.0, 20.0)));
        let label = a.label.as_ref().unwrap();
        assert_eq!(label.clip, Rect::new(960.0, 8.0, 40.0, 14.0));
        assert_eq!(label.origin, Point::new(970.0, 18.0));
        assert_eq!(label.background, None);
        assert_eq!(a.background, Some(Rect::new(900.0, 1.0, 100.0, 30.0)));
        assert_eq!(a.bounds(), Rect::new(900.0, 0.0, 100.0, 31.0));
    }

    #[test]
    fn hidden_and_empty_texts_take_no_space() {
        let m = model(&[
            ("a", &[("icon.string", s("x")), ("icon.drawing", Value::from(false)), ("label.padding_left", n(9.0))]),
            ("b", &[("drawing", Value::from(false)), ("label.string", s("x"))]),
            ("c", &[("display", n(2.0)), ("label.string", s("x"))]),
        ]);
        let bars = run(&m);
        assert_eq!(frames(&bars[0]), vec![("a".into(), 1000.0, 0.0)]);
        assert!(bars[0].items[0].icon.is_none() && bars[0].items[0].label.is_none());
    }

    #[test]
    fn bar_frames_and_visibility() {
        let mut m = model(&[]);
        m.bar.margin = 10.0;
        m.bar.y_offset = 5.0;
        let mut d = display(7, 1, 100.0);
        d.menu_bar_visible = true;
        assert_eq!(bar_frame(&m, &d), Rect::new(110.0, 29.0, 980.0, 30.0));
        m.bar.topmost = crate::style::Topmost::On;
        assert_eq!(bar_frame(&m, &d).y, 5.0);
        m.bar.position = BarPosition::Bottom;
        assert_eq!(bar_frame(&m, &d).y, 800.0 - 30.0 - 5.0);

        d.fullscreen = true;
        let bars = layout(&m, &[d.clone(), display(8, 2, 1000.0)], &mut FakePlatform::new());
        assert_eq!(bars.iter().map(|b| (b.display, b.visible)).collect::<Vec<_>>(), [(7, false), (8, true)]);
        m.bar.show_in_fullscreen = true;
        m.bar.display = crate::style::DisplaySel::Main;
        let bars = layout(&m, &[d, display(8, 2, 1000.0)], &mut FakePlatform::new());
        assert_eq!(bars.len(), 1);
        assert!(bars[0].visible);
        m.bar.hidden = true;
        assert!(!run(&m)[0].visible);
    }

    #[test]
    fn groups_span_their_members() {
        let mut m = model(&[
            ("a", &[("position", s("left")), ("label.string", s("aa"))]),
            ("b", &[("position", s("left")), ("label.string", s("bbb")), ("padding_left", n(5.0))]),
        ]);
        m.add("g", ItemKind::Group { members: vec!["a".into(), "b".into()] }).unwrap();
        m.set(&Target::Item("g".into()), "background.height", &n(20.0)).unwrap();
        m.add("empty", ItemKind::Group { members: vec![] }).unwrap();
        m.add("one", ItemKind::Group { members: vec!["a".into()] }).unwrap();
        m.set(&Target::Item("one".into()), "drawing", &Value::from(false)).unwrap();
        let bars = run(&m);
        assert_eq!(bars[0].groups, vec![GroupLayout { name: "g".into(), rect: Rect::new(0.0, 5.0, 55.0, 20.0) }]);
        assert_eq!(bars[0].items.len(), 2);
    }

    #[test]
    fn vertical_popup_below_host() {
        let mut m = model(&[
            ("host", &[("position", s("left")), ("label.string", s("host")), ("padding_left", n(100.0))]),
            ("p1", &[("position", s("popup.host")), ("label.string", s("one")), ("padding_left", n(4.0))]),
            ("p2", &[("position", s("popup.host")), ("label.string", s("second"))]),
            ("p3", &[("position", s("popup.host")), ("label.string", s("x")), ("drawing", Value::from(false))]),
        ]);
        m.set(&Target::Item("host".into()), "popup.y_offset", &n(2.0)).unwrap();
        assert!(run(&m)[0].popups.is_empty());
        m.set(&Target::Item("host".into()), "popup.drawing", &Value::from(true)).unwrap();
        m.set(&Target::Item("host".into()), "popup.height", &n(20.0)).unwrap();
        let bars = run(&m);
        let p = &bars[0].popups[0];
        assert_eq!(p.host, "host");
        assert_eq!(p.frame, Rect::new(100.0, 32.0, 60.0, 40.0));
        assert_eq!(
            p.items.iter().map(|i| i.frame).collect::<Vec<_>>(),
            [Rect::new(4.0, 0.0, 30.0, 20.0), Rect::new(0.0, 20.0, 60.0, 20.0)]
        );
        m.set(&Target::Item("host".into()), "popup.align", &s("right")).unwrap();
        assert_eq!(run(&m)[0].popups[0].frame.x, 80.0);
        m.set(&Target::Item("host".into()), "popup.align", &s("center")).unwrap();
        assert_eq!(run(&m)[0].popups[0].frame.x, 90.0);
    }

    #[test]
    fn horizontal_popup_above_bottom_bar() {
        let mut m = model(&[
            ("host", &[("position", s("left")), ("label.string", s("h")), ("popup.drawing", Value::from(true))]),
            ("p1", &[("position", s("popup.host")), ("label.string", s("ab")), ("padding_left", n(4.0))]),
            ("p2", &[("position", s("popup.host")), ("label.string", s("c"))]),
        ]);
        m.set(&Target::Item("host".into()), "popup.horizontal", &Value::from(true)).unwrap();
        m.set(&Target::Item("host".into()), "popup.y_offset", &n(3.0)).unwrap();
        m.bar.position = BarPosition::Bottom;
        let bars = run(&m);
        let p = &bars[0].popups[0];
        assert_eq!(p.frame, Rect::new(0.0, 770.0 - 30.0 - 3.0, 34.0, 30.0));
        assert_eq!(p.items.iter().map(|i| i.frame.x).collect::<Vec<_>>(), [4.0, 24.0]);
    }

    #[test]
    fn popup_with_no_children_is_empty() {
        let m = model(&[("host", &[("label.string", s("h")), ("popup.drawing", Value::from(true))])]);
        let bars = run(&m);
        assert_eq!(bars[0].popups[0].frame.width, 0.0);
        assert!(bars[0].popups[0].items.is_empty());
    }
}
