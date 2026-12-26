//! Pure layout: turns the model plus display information into frames.
//!
//! Each region of the bar (left, right, center, and either side of the notch) is a row of items
//! and groups, and a group is a box around a row of its own. All rects are top-left origin. Item
//! rects are relative to their container (bar or popup); bar and popup frames are global.

use crate::geometry::{Point, Rect};
use crate::model::{Item, Model};
use crate::platform::{Display, TextMetrics};
use crate::style::{Background, BarPosition, Font, GroupStyle, Level, Position, WidgetStyle};
use crate::view::{Content, Text, View};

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

/// A widget's own box, or a container inside it.
#[derive(Debug, Clone, PartialEq)]
pub struct BoxLayout {
    /// Where it reacts to the mouse: as wide as the box, and the full height of the bar.
    pub frame: Rect,
    pub background: Option<Rect>,
    /// One per piece of content in the view. `None` takes no room.
    pub content: Vec<Option<ContentLayout>>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ContentLayout {
    Text(TextLayout),
    Container(BoxLayout),
}

impl BoxLayout {
    /// Everything the box draws, so its layer can be sized to fit.
    pub fn bounds(&self) -> Rect {
        let own = self.background.iter().fold(self.frame, |acc, r| acc.union(r));
        self.content.iter().flatten().fold(own, |acc, content| match content {
            ContentLayout::Text(text) => text.background.iter().fold(acc, |acc, r| acc.union(r)),
            ContentLayout::Container(container) => acc.union(&container.bounds()),
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ItemLayout {
    pub name: String,
    pub root: BoxLayout,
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

/// A widget's or container's view with something to show, and the widths of its parts.
struct MeasuredBox<'a> {
    view: &'a View,
    parts: Vec<Option<Part<'a>>>,
    /// Width of all content and the gaps between.
    content: f64,
    length: f64,
}

impl MeasuredBox<'_> {
    /// The room it takes up in a row.
    fn span(&self) -> f64 {
        self.view.style.margin.total() + self.length
    }
}

/// A piece of content that takes up room.
enum Part<'a> {
    Text(&'a Text, f64, TextMetrics),
    Container(MeasuredBox<'a>),
}

impl Part<'_> {
    fn span(&self) -> f64 {
        match self {
            Part::Text(_, width, _) => *width,
            Part::Container(m) => m.span(),
        }
    }
}

/// An item with something to show.
struct Measured<'a> {
    item: &'a Item,
    root: MeasuredBox<'a>,
}

fn measure_text<'a>(text: &'a Text, m: &mut dyn TextMeasurer) -> Option<Part<'a>> {
    let style = &text.style;
    if text.string.is_empty() && style.width.is_none() {
        return None;
    }
    let metrics = m.measure(&text.string, &style.font);
    Some(Part::Text(text, style.padding.total() + style.width.unwrap_or(metrics.width), metrics))
}

/// `None` if the box takes no room: it has neither content nor a fixed width.
fn measure_box<'a>(view: &'a View, m: &mut dyn TextMeasurer) -> Option<MeasuredBox<'a>> {
    let measure = |content: &'a Content| match content {
        Content::Text(text) => measure_text(text, m),
        Content::Container(container) => measure_box(&container.view, m).map(Part::Container),
    };
    let parts: Vec<_> = view.content.iter().map(measure).collect();
    let widths: Vec<f64> = parts.iter().flatten().map(Part::span).collect();
    if widths.is_empty() && view.style.width.is_none() {
        return None;
    }
    let content = widths.iter().sum::<f64>() + view.style.gap * widths.len().saturating_sub(1) as f64;
    let length = view.style.width.unwrap_or(view.style.padding.total() + content);
    Some(MeasuredBox { view, parts, content, length })
}

/// `None` if the item takes no room, also because it is hidden.
fn measure<'a>(item: &'a Item, m: &mut dyn TextMeasurer) -> Option<Measured<'a>> {
    let root = measure_box(item.view.as_ref()?, m)?;
    Some(Measured { item, root })
}

/// A horizontal band that boxes are centred in.
#[derive(Clone, Copy)]
struct Row {
    center: f64,
    height: f64,
}

impl Row {
    fn new(y: f64, height: f64) -> Row {
        Row { center: y + height / 2.0, height }
    }

    /// The band of a box in this one, which it fills unless it has a height of its own.
    fn inner(self, height: Option<f64>, y_offset: f64) -> Row {
        Row { center: self.center + y_offset, height: height.unwrap_or(self.height) }
    }

    fn rect(self, x: f64, width: f64) -> Rect {
        Rect::new(x, self.center - self.height / 2.0, width, self.height)
    }

    fn background(self, bg: &Background, x: f64, width: f64) -> Option<Rect> {
        bg.is_visible().then(|| self.rect(x, width))
    }
}

fn layout_text(text: &Text, x: f64, width: f64, metrics: &TextMetrics, row: Row) -> TextLayout {
    let style = &text.style;
    let text_w = width - style.padding.total();
    let row = row.inner(style.height, style.y_offset);
    let height = metrics.ascent + metrics.descent;
    let inner = style.align.offset(text_w, metrics.width);
    let clip = Rect::new(x + style.padding.left, row.center - height / 2.0, text_w, height);
    TextLayout {
        origin: Point::new(clip.x + inner, row.center + (metrics.ascent - metrics.descent) / 2.0),
        clip,
        background: row.background(&style.background, x, width),
    }
}

/// `x` is where the box starts, inside its margin. `row` is the band of what is around it, and
/// `full` that of the whole bar or popup row.
fn layout_box(m: &MeasuredBox, x: f64, full: Row, row: Row) -> BoxLayout {
    let s: &WidgetStyle = &m.view.style;
    let row = row.inner(s.height, s.y_offset);
    let mut cursor = x + s.padding.left + s.align.offset(m.length - s.padding.total(), m.content);
    let place = |part: &Option<Part>| {
        let part = part.as_ref()?;
        let layout = match part {
            Part::Text(text, width, metrics) => ContentLayout::Text(layout_text(text, cursor, *width, metrics, row)),
            Part::Container(m) => ContentLayout::Container(layout_box(m, cursor + m.view.style.margin.left, full, row)),
        };
        cursor += part.span() + s.gap;
        Some(layout)
    };
    BoxLayout {
        frame: full.rect(x, m.length),
        background: row.background(&s.background, x, m.length),
        content: m.parts.iter().map(place).collect(),
    }
}

/// Places an item whose margin starts at `x`.
fn layout_item(m: &Measured, x: f64, full: Row, row: Row) -> ItemLayout {
    let root = layout_box(&m.root, x + m.root.view.style.margin.left, full, row);
    ItemLayout { name: m.item.name.clone(), root }
}

/// Something in a row that takes up room.
enum Node<'a> {
    Item(Measured<'a>),
    Group { name: &'a str, style: &'a GroupStyle, children: Vec<Node<'a>>, length: f64 },
}

impl Node<'_> {
    /// The room it takes up in a row.
    fn span(&self) -> f64 {
        match self {
            Node::Item(m) => m.root.span(),
            Node::Group { style, length, .. } => style.margin.total() + length,
        }
    }
}

fn row_length(nodes: &[Node], gap: f64) -> f64 {
    nodes.iter().map(Node::span).sum::<f64>() + gap * nodes.len().saturating_sub(1) as f64
}

/// Puts items into their groups, `depth` levels in. Groups with nothing to show are left out.
fn nest<'a>(model: &'a Model, items: Vec<Measured<'a>>, depth: usize) -> Vec<Node<'a>> {
    let mut nodes = Vec::new();
    let mut items = items.into_iter().peekable();
    while let Some(first) = items.next() {
        let Some(&index) = first.item.groups.get(depth) else {
            nodes.push(Node::Item(first));
            continue;
        };
        let mut members = vec![first];
        while let Some(m) = items.next_if(|m| m.item.groups.get(depth) == Some(&index)) {
            members.push(m);
        }
        let group = &model.groups[index];
        let children = nest(model, members, depth + 1);
        let length = group.style.padding.total() + row_length(&children, group.style.gap);
        nodes.push(Node::Group { name: &group.name, style: &group.style, children, length });
    }
    nodes
}

/// Collects the layouts of everything on a bar.
struct Placer {
    full: Row,
    items: Vec<ItemLayout>,
    groups: Vec<GroupLayout>,
}

impl Placer {
    fn place(&mut self, nodes: &[Node], mut x: f64, gap: f64, row: Row) {
        for node in nodes {
            match node {
                Node::Item(m) => self.items.push(layout_item(m, x, self.full, row)),
                Node::Group { name, style, children, length } => {
                    let x = x + style.margin.left;
                    let row = row.inner(style.height, style.y_offset);
                    if let Some(rect) = row.background(&style.background, x, *length) {
                        self.groups.push(GroupLayout { name: (*name).to_owned(), rect });
                    }
                    self.place(children, x + style.padding.left, style.gap, row);
                }
            }
            x += node.span() + gap;
        }
    }
}

pub fn bar_frame(model: &Model, d: &Display) -> Rect {
    let bar = &model.bar;
    let style = &bar.style;
    let x = d.frame.x + style.margin.left;
    let width = d.frame.width - style.margin.total();
    let y = match bar.position {
        BarPosition::Top => {
            let below_menu = d.menu_bar_visible && bar.level != Level::Above;
            d.frame.y + style.y_offset + if below_menu { d.menu_bar_height } else { 0.0 }
        }
        BarPosition::Bottom => d.frame.max_y() - style.height - style.y_offset,
    };
    Rect::new(x, y, width, style.height)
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

    let on_display = |i: &&Item| i.display.matches(d.arrangement, d.is_main, d.is_active);
    let mut placer = Placer { full: Row::new(0.0, h), items: Vec::new(), groups: Vec::new() };
    // Where each region starts, given how wide its row is.
    let regions: [(Position, &dyn Fn(f64) -> f64); 5] = [
        (Position::Left, &|_| bar.style.padding.left),
        (Position::Center, &|width| (frame.width - width) / 2.0),
        (Position::Right, &|width| frame.width - bar.style.padding.right - width),
        (Position::CenterLeft, &|width| (frame.width - notch) / 2.0 - width),
        (Position::CenterRight, &|_| (frame.width + notch) / 2.0),
    ];
    for (position, start) in &regions {
        let items = model.items.iter().filter(on_display).filter(|i| i.position == *position);
        let nodes = nest(model, items.filter_map(|i| measure(i, m)).collect(), 0);
        let gap = bar.style.gap;
        placer.place(&nodes, start(row_length(&nodes, gap)), gap, placer.full);
    }
    let Placer { items, groups, .. } = placer;

    let popups = items
        .iter()
        .filter_map(|host| {
            let item = model.item(&host.name)?;
            item.popup.open.then(|| layout_popup(model, item, host, frame, m))
        })
        .collect();

    BarLayout { display: d.id, frame, visible: !d.fullscreen || bar.show_in_fullscreen, items, groups, popups }
}

fn layout_popup(
    model: &Model,
    host: &Item,
    host_layout: &ItemLayout,
    bar: Rect,
    m: &mut dyn TextMeasurer,
) -> PopupLayout {
    let p = &host.popup;
    let row_h = if p.height > 0.0 { p.height } else { bar.height };
    let position = Position::Popup(host.name.clone());
    let children: Vec<Measured> =
        model.items.iter().filter(|i| i.position == position).filter_map(|i| measure(i, m)).collect();

    let mut items = Vec::with_capacity(children.len());
    let (mut cursor, mut width, mut height) = (0.0_f64, 0.0_f64, 0.0_f64);
    for child in &children {
        if p.horizontal {
            let row = Row::new(0.0, row_h);
            items.push(layout_item(child, cursor, row, row));
            cursor += child.root.span();
            width = cursor;
            height = row_h;
        } else {
            let row = Row::new(cursor, row_h);
            items.push(layout_item(child, 0.0, row, row));
            cursor += row_h;
            width = width.max(child.root.span());
            height = cursor;
        }
    }

    let x = bar.x + host_layout.root.frame.x + (host_layout.root.frame.width - width) * align_factor(p.align);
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
    use crate::model::Group;
    use crate::style::{Align, DisplaySel, Edges};
    use crate::testutil::{FakePlatform, container, display, item, text_style};
    use crate::value::Color;

    fn model(items: Vec<Item>) -> Model {
        let mut m = Model::default();
        m.bar.style.height = 30.0;
        for i in items {
            m.add(i).unwrap();
        }
        m
    }

    /// An item with one text and the given left and right margins.
    fn spaced(name: &str, position: Position, text: &str, left: f64, right: f64) -> Item {
        let mut i = item(name, position, &[text]);
        i.view.as_mut().unwrap().style.margin = Edges { left, right };
        i
    }

    fn run(m: &Model) -> Vec<BarLayout> {
        layout(m, &[display(1, 1, 0.0)], &mut FakePlatform::new())
    }

    fn frames(bar: &BarLayout) -> Vec<(String, f64, f64)> {
        bar.items.iter().map(|i| (i.name.clone(), i.root.frame.x, i.root.frame.width)).collect()
    }

    fn solid() -> Background {
        Background { color: Color::WHITE, ..Background::default() }
    }

    fn text(content: &ContentLayout) -> &TextLayout {
        let ContentLayout::Text(text) = content else { panic!() };
        text
    }

    fn inner(content: &Option<ContentLayout>) -> &BoxLayout {
        let Some(ContentLayout::Container(container)) = content else { panic!() };
        container
    }

    #[test]
    fn regions_are_rows() {
        let mut m = model(vec![
            spaced("l1", Position::Left, "ab", 5.0, 0.0),
            spaced("l2", Position::Left, "abc", 0.0, 3.0),
            spaced("r1", Position::Right, "a", 0.0, 4.0),
            spaced("r2", Position::Right, "ab", 0.0, 0.0),
            spaced("c1", Position::Center, "abcd", 0.0, 0.0),
            spaced("c2", Position::Center, "ab", 10.0, 0.0),
            spaced("q1", Position::CenterLeft, "a", 0.0, 0.0),
            spaced("e1", Position::CenterRight, "a", 0.0, 0.0),
        ]);
        m.bar.style.padding = Edges { left: 10.0, right: 10.0 };
        let bars = run(&m);
        let f = frames(&bars[0]);
        assert_eq!(f[0], ("l1".into(), 15.0, 20.0));
        assert_eq!(f[1], ("l2".into(), 35.0, 30.0));
        // Right-hand items read left to right too, ending at the padding.
        assert_eq!(f[4], ("r1".into(), 956.0, 10.0));
        assert_eq!(f[5], ("r2".into(), 970.0, 20.0));
        // centre group is 40 + 10 + 20 = 70 wide.
        assert_eq!(f[2], ("c1".into(), 465.0, 40.0));
        assert_eq!(f[3], ("c2".into(), 515.0, 20.0));
        // no notch on this display: q grows left from the middle, e grows right.
        assert_eq!(f[6], ("q1".into(), 490.0, 10.0));
        assert_eq!(f[7], ("e1".into(), 500.0, 10.0));

        // A gap adds to the margins between items, but not at the ends.
        m.bar.style.gap = 4.0;
        let f = frames(&run(&m)[0]);
        let xs: Vec<_> = f.iter().map(|i| i.1).collect();
        assert_eq!(xs, [15.0, 39.0, 463.0, 517.0, 952.0, 970.0, 490.0, 500.0]);
    }

    #[test]
    fn notch_splits_the_centre() {
        let m = model(vec![item("q1", Position::CenterLeft, &["a"]), item("e1", Position::CenterRight, &["a"])]);
        let mut d = display(1, 1, 0.0);
        d.notch_height = 32.0;
        let bars = layout(&m, &[d], &mut FakePlatform::new());
        let f = frames(&bars[0]);
        assert_eq!(f[0].1, 390.0);
        assert_eq!(f[1].1, 600.0);
    }

    #[test]
    fn padding_and_gaps_size_the_item() {
        let mut a = item("a", Position::Left, &["x", "", "yy", "z"]);
        let style = &mut a.view.as_mut().unwrap().style;
        style.gap = 5.0;
        style.padding = Edges { left: 6.0, right: 4.0 };
        style.background = solid();
        let bars = run(&model(vec![a]));
        let a = &bars[0].items[0].root;
        // 6 + 10 + 5 + 20 + 5 + 10 + 4: the empty text takes neither room nor a gap.
        assert_eq!(a.frame, Rect::new(0.0, 0.0, 60.0, 30.0));
        assert_eq!(a.background, Some(a.frame));
        let xs: Vec<_> = a.content.iter().map(|t| t.as_ref().map(|t| text(t).origin.x)).collect();
        assert_eq!(xs, [Some(6.0), None, Some(21.0), Some(46.0)]);
    }

    #[test]
    fn item_contents_and_backgrounds() {
        let mut a = item("a", Position::Right, &["I", "LL"]);
        let view = a.view.as_mut().unwrap();
        view.style.width = Some(100.0);
        view.style.align = Align::Right;
        view.style.y_offset = -1.0;
        view.style.background = solid();
        text_style(&mut view.content[0]).padding = Edges { left: 2.0, right: 3.0 };
        text_style(&mut view.content[0]).background = solid();
        text_style(&mut view.content[0]).height = Some(20.0);
        text_style(&mut view.content[1]).y_offset = 1.0;
        text_style(&mut view.content[1]).width = Some(40.0);
        text_style(&mut view.content[1]).align = Align::Center;
        let bars = run(&model(vec![a]));
        let a = &bars[0].items[0].root;
        // icon 2+10+3 = 15, label 40 → content 55 right-aligned in 100.
        assert_eq!(a.frame, Rect::new(1000.0 - 100.0, 0.0, 100.0, 30.0));
        let icon = text(a.content[0].as_ref().unwrap());
        assert_eq!(icon.clip, Rect::new(947.0, 7.0, 10.0, 14.0));
        assert_eq!(icon.origin, Point::new(947.0, 17.0));
        assert_eq!(icon.background, Some(Rect::new(945.0, 4.0, 15.0, 20.0)));
        let label = text(a.content[1].as_ref().unwrap());
        assert_eq!(label.clip, Rect::new(960.0, 8.0, 40.0, 14.0));
        assert_eq!(label.origin, Point::new(970.0, 18.0));
        assert_eq!(label.background, None);
        // The box moves with its content, but the mouse still finds the item at the bar's edge.
        assert_eq!(a.background, Some(Rect::new(900.0, -1.0, 100.0, 30.0)));
        assert_eq!(a.bounds(), Rect::new(900.0, -1.0, 100.0, 31.0));
    }

    #[test]
    fn containers_are_boxes_inside_a_widget() {
        let mut a = item("a", Position::Left, &["x", "y"]);
        let view = a.view.as_mut().unwrap();
        view.style = WidgetStyle { gap: 5.0, padding: Edges { left: 2.0, right: 2.0 }, ..WidgetStyle::default() };
        view.style.height = Some(20.0);
        let style = WidgetStyle {
            margin: Edges { left: 1.0, right: 3.0 },
            padding: Edges { left: 4.0, right: 4.0 },
            gap: 2.0,
            y_offset: 6.0,
            background: solid(),
            ..WidgetStyle::default()
        };
        let deep = container(WidgetStyle { width: Some(50.0), align: Align::Right, ..WidgetStyle::default() }, &["zz"]);
        let mut outer = container(style, &["b"]);
        outer.view.content.push(Content::Container(deep));
        let empty = container(WidgetStyle { margin: Edges { left: 9.0, right: 9.0 }, ..WidgetStyle::default() }, &[""]);
        view.content.splice(1..1, [outer, empty].map(Content::Container));

        let a = &run(&model(vec![a]))[0].items[0].root;
        // 2 + 10 + 5 + (1 + 70 + 3) + 5 + 10 + 2: the empty container takes neither room nor a gap.
        assert_eq!(a.frame, Rect::new(0.0, 0.0, 108.0, 30.0));
        assert_eq!(a.content[2], None);
        assert_eq!(text(a.content[3].as_ref().unwrap()).origin.x, 96.0);
        // The box is as high as the widget and moves, but reacts to the mouse over the whole bar.
        let outer = inner(&a.content[1]);
        assert_eq!(outer.frame, Rect::new(18.0, 0.0, 70.0, 30.0));
        assert_eq!(outer.background, Some(Rect::new(18.0, 11.0, 70.0, 20.0)));
        assert_eq!(text(outer.content[0].as_ref().unwrap()).origin, Point::new(22.0, 24.0));
        let deep = inner(&outer.content[1]);
        assert_eq!(deep.frame, Rect::new(34.0, 0.0, 50.0, 30.0));
        assert_eq!(text(deep.content[0].as_ref().unwrap()).origin.x, 64.0);
        // The widget's layer has room for the container that sticks out below.
        assert_eq!(a.bounds(), Rect::new(0.0, 0.0, 108.0, 31.0));
    }

    #[test]
    fn items_with_nothing_to_show_take_no_room() {
        let mut spacer = item("spacer", Position::Left, &[]);
        spacer.view.as_mut().unwrap().style.width = Some(7.0);
        let m = model(vec![
            Item { name: "hidden".into(), position: Position::Left, ..Item::default() },
            spaced("empty", Position::Left, "", 9.0, 9.0),
            Item { display: DisplaySel::Index(2), ..item("elsewhere", Position::Left, &["x"]) },
            spacer,
            item("a", Position::Left, &["x"]),
        ]);
        assert_eq!(frames(&run(&m)[0]), [("spacer".into(), 0.0, 7.0), ("a".into(), 7.0, 10.0)]);
    }

    #[test]
    fn bar_frames_and_visibility() {
        let mut m = model(vec![]);
        m.bar.style.margin = Edges { left: 10.0, right: 20.0 };
        m.bar.style.y_offset = 5.0;
        let mut d = display(7, 1, 100.0);
        d.menu_bar_visible = true;
        assert_eq!(bar_frame(&m, &d), Rect::new(110.0, 29.0, 970.0, 30.0));
        m.bar.level = Level::Above;
        assert_eq!(bar_frame(&m, &d).y, 5.0);
        m.bar.position = BarPosition::Bottom;
        assert_eq!(bar_frame(&m, &d).y, 800.0 - 30.0 - 5.0);

        d.fullscreen = true;
        let bars = layout(&m, &[d.clone(), display(8, 2, 1000.0)], &mut FakePlatform::new());
        assert_eq!(bars.iter().map(|b| (b.display, b.visible)).collect::<Vec<_>>(), [(7, false), (8, true)]);
        m.bar.show_in_fullscreen = true;
        m.bar.display = DisplaySel::Main;
        let bars = layout(&m, &[d, display(8, 2, 1000.0)], &mut FakePlatform::new());
        assert_eq!(bars.len(), 1);
        assert!(bars[0].visible);
    }

    #[test]
    fn groups_are_boxes_around_their_items() {
        let inside = |groups: &[usize], i: Item| Item { groups: groups.to_vec(), ..i };
        let mut a = item("a", Position::Left, &["aa"]);
        a.view.as_mut().unwrap().style.background = solid();
        let mut b = spaced("b", Position::Left, "bbb", 5.0, 0.0);
        b.view.as_mut().unwrap().style.background = solid();
        b.view.as_mut().unwrap().style.height = Some(10.0);
        let mut m = model(vec![
            inside(&[0], a),
            Item { name: "hidden".into(), position: Position::Left, groups: vec![0], ..Item::default() },
            inside(&[0, 1], b),
            Item { name: "alone".into(), position: Position::Left, groups: vec![2], ..Item::default() },
            item("after", Position::Left, &["x"]),
        ]);
        let edges = |left, right| Edges { left, right };
        let outer = GroupStyle {
            height: Some(20.0),
            padding: edges(3.0, 4.0),
            margin: edges(10.0, 1.0),
            gap: 2.0,
            y_offset: 1.0,
            background: solid(),
            ..GroupStyle::default()
        };
        let inner = GroupStyle { padding: edges(1.0, 1.0), background: solid(), ..GroupStyle::default() };
        let unseen = GroupStyle { padding: edges(50.0, 50.0), background: solid(), ..GroupStyle::default() };
        m.groups = [outer, inner, unseen].map(|style| Group { name: String::new(), style }).into();
        for (i, g) in m.groups.iter_mut().enumerate() {
            g.name = format!("g{i}");
        }
        m.bar.style.gap = 7.0;
        let bar = &run(&m)[0];
        // Hidden items get no gap, and a group with nothing to show takes no room.
        assert_eq!(frames(bar), [("a".into(), 13.0, 20.0), ("b".into(), 41.0, 30.0), ("after".into(), 84.0, 10.0)]);
        let groups: Vec<_> = bar.groups.iter().map(|g| (g.name.as_str(), g.rect)).collect();
        // The group's own height and offset apply to everything inside.
        assert_eq!(groups, [("g0", Rect::new(10.0, 6.0, 66.0, 20.0)), ("g1", Rect::new(35.0, 6.0, 37.0, 20.0))]);
        assert_eq!(bar.items[0].root.background, Some(Rect::new(13.0, 6.0, 20.0, 20.0)));
        assert_eq!(bar.items[1].root.background, Some(Rect::new(41.0, 11.0, 30.0, 10.0)));
        assert_eq!(bar.items[0].root.frame.height, 30.0);
        m.groups[1].style.background = Background::default();
        assert_eq!(run(&m)[0].groups.len(), 1);
    }

    fn popup(host: &str) -> Position {
        Position::Popup(host.into())
    }

    #[test]
    fn vertical_popup_below_host() {
        let mut m = model(vec![
            spaced("host", Position::Left, "host", 100.0, 0.0),
            spaced("p1", popup("host"), "one", 4.0, 0.0),
            spaced("p2", popup("host"), "second", 0.0, 0.0),
            Item { name: "p3".into(), position: popup("host"), ..Item::default() },
        ]);
        assert!(run(&m)[0].popups.is_empty());
        m.items[0].popup.y_offset = 2.0;
        m.items[0].popup.open = true;
        m.items[0].popup.height = 20.0;
        let bars = run(&m);
        let p = &bars[0].popups[0];
        assert_eq!(p.host, "host");
        assert_eq!(p.frame, Rect::new(100.0, 32.0, 60.0, 40.0));
        assert_eq!(
            p.items.iter().map(|i| i.root.frame).collect::<Vec<_>>(),
            [Rect::new(4.0, 0.0, 30.0, 20.0), Rect::new(0.0, 20.0, 60.0, 20.0)]
        );
        m.items[0].popup.align = Align::Right;
        assert_eq!(run(&m)[0].popups[0].frame.x, 80.0);
        m.items[0].popup.align = Align::Center;
        assert_eq!(run(&m)[0].popups[0].frame.x, 90.0);
    }

    #[test]
    fn horizontal_popup_above_bottom_bar() {
        let mut m = model(vec![
            item("host", Position::Left, &["h"]),
            spaced("p1", popup("host"), "ab", 4.0, 0.0),
            item("p2", popup("host"), &["c"]),
        ]);
        m.items[0].popup.open = true;
        m.items[0].popup.horizontal = true;
        m.items[0].popup.y_offset = 3.0;
        m.bar.position = BarPosition::Bottom;
        let bars = run(&m);
        let p = &bars[0].popups[0];
        assert_eq!(p.frame, Rect::new(0.0, 770.0 - 30.0 - 3.0, 34.0, 30.0));
        assert_eq!(p.items.iter().map(|i| i.root.frame.x).collect::<Vec<_>>(), [4.0, 24.0]);
    }

    #[test]
    fn popup_with_no_children_is_empty() {
        let mut m = model(vec![item("host", Position::Right, &["h"])]);
        m.items[0].popup.open = true;
        let bars = run(&m);
        assert_eq!(bars[0].popups[0].frame.width, 0.0);
        assert!(bars[0].popups[0].items.is_empty());
    }
}
