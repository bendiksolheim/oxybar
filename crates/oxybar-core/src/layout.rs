//! Places a window and everything in it on a display. Taffy does the calculations, as CSS flexbox;
//! this translates our styles to it and the result back.

use taffy::prelude::{
    AlignItems, FlexDirection, FromLength, FromPercent, JustifyContent, LengthPercentage, LengthPercentageAuto, NodeId,
    Size, TaffyAuto, TaffyMaxContent, TaffyTree, auto, length, percent,
};

use crate::geometry::{Point, Rect};
use crate::platform::{Display, TextMetrics};
use crate::style::{AlignX, AlignY, Direction, Edge, Edges, Font, Length, Level, Limit, Style, Window};
use crate::tree::{Content, Node};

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
    /// Text too wide for what is around it is cut off here.
    pub clip: Rect,
}

/// Where a node is. All rects are global.
#[derive(Debug, Clone, PartialEq)]
pub struct Placed<'a> {
    pub node: &'a Node,
    pub rect: Rect,
    /// For texts.
    pub text: Option<TextLayout>,
    pub children: Vec<Placed<'a>>,
}

/// A node on its way through Taffy.
struct Measured<'a> {
    node: &'a Node,
    taffy: NodeId,
    text: Option<TextMetrics>,
    children: Vec<Measured<'a>>,
}

const INFALLIBLE: &str = "Taffy only fails for nodes it doesn't have";

fn dimension<T: FromLength + FromPercent + TaffyAuto>(l: Length) -> T {
    match l {
        Length::Points(n) => length(n as f32),
        Length::Percent(p) => percent(p as f32),
        Length::Fit | Length::Fill => auto(),
    }
}

fn points(n: f64) -> LengthPercentage {
    length(n as f32)
}

fn margin(n: f64) -> LengthPercentageAuto {
    length(n as f32)
}

fn sides<T>(e: Edges, f: fn(f64) -> T) -> taffy::geometry::Rect<T> {
    taffy::geometry::Rect { left: f(e.left), right: f(e.right), top: f(e.top), bottom: f(e.bottom) }
}

fn style(s: &Style, around: Direction) -> taffy::Style {
    let x = match s.align_x {
        AlignX::Left => (JustifyContent::START, AlignItems::START),
        AlignX::Center => (JustifyContent::CENTER, AlignItems::CENTER),
        AlignX::Right => (JustifyContent::END, AlignItems::END),
    };
    let y = match s.align_y {
        AlignY::Top => (JustifyContent::START, AlignItems::START),
        AlignY::Center => (JustifyContent::CENTER, AlignItems::CENTER),
        AlignY::Bottom => (JustifyContent::END, AlignItems::END),
    };
    let (direction, justify, align) = match s.direction {
        Direction::Row => (FlexDirection::Row, x.0, y.1),
        Direction::Column => (FlexDirection::Column, y.0, x.1),
    };
    // Along the way its siblings go, filling is growing. Across it, it is stretching.
    let (along, across) = match around {
        Direction::Row => (s.width, s.height),
        Direction::Column => (s.height, s.width),
    };
    let grows = along == Length::Fill;
    let Limit(min_width) = s.min_width;
    let Limit(max_width) = s.max_width;
    taffy::Style {
        flex_direction: direction,
        justify_content: justify,
        align_items: align,
        align_self: (across == Length::Fill).then_some(AlignItems::STRETCH),
        size: Size { width: dimension(s.width), height: dimension(s.height) },
        min_size: Size { width: dimension(min_width), height: auto() },
        max_size: Size { width: dimension(max_width), height: auto() },
        padding: sides(s.padding, points),
        margin: sides(s.margin, margin),
        gap: Size { width: points(s.gap), height: points(s.gap) },
        flex_grow: if grows { 1.0 } else { 0.0 },
        flex_basis: if grows { length(0.0) } else { auto() },
        flex_shrink: 0.0,
        ..taffy::Style::default()
    }
}

/// Adds a node and what is in it. Texts have a known size, rounded up so nothing is cut off.
fn measure<'a>(node: &'a Node, around: Direction, tree: &mut TaffyTree<()>, m: &mut dyn TextMeasurer) -> Measured<'a> {
    let mut style = style(&node.style, around);
    if let Content::Text(string) = &node.content {
        let metrics = m.measure(string, &node.style.font);
        let p = node.style.padding;
        if node.style.width == Length::Fit {
            style.size.width = length((metrics.width.ceil() + p.left + p.right) as f32);
        }
        if node.style.height == Length::Fit {
            style.size.height = length(((metrics.ascent + metrics.descent).ceil() + p.top + p.bottom) as f32);
        }
        let taffy = tree.new_leaf(style).expect(INFALLIBLE);
        return Measured { node, taffy, text: Some(metrics), children: Vec::new() };
    }
    let children: Vec<_> = node
        .children()
        .iter()
        .filter(|c| c.panel.is_none())
        .map(|c| measure(c, node.style.direction, tree, m))
        .collect();
    let ids: Vec<NodeId> = children.iter().map(|c| c.taffy).collect();
    let taffy = tree.new_with_children(style, &ids).expect(INFALLIBLE);
    Measured { node, taffy, text: None, children }
}

/// Where a text sits in its box, given the horizontal range that is visible.
fn place_text(s: &Style, rect: Rect, metrics: &TextMetrics, visible: (f64, f64)) -> TextLayout {
    let p = s.padding;
    let inner = Rect::new(
        rect.x + p.left,
        rect.y + p.top,
        (rect.width - p.left - p.right).max(0.0),
        (rect.height - p.top - p.bottom).max(0.0),
    );
    let height = metrics.ascent + metrics.descent;
    // Text that doesn't fit starts at the left, so its beginning can be read.
    let room = (inner.width - metrics.width).max(0.0);
    let x = match s.align_x {
        AlignX::Left => inner.x,
        AlignX::Center => inner.x + room / 2.0,
        AlignX::Right => inner.x + room,
    };
    let y = match s.align_y {
        AlignY::Top => inner.y,
        AlignY::Center => inner.y + (inner.height - height) / 2.0,
        AlignY::Bottom => inner.max_y() - height,
    };
    let (left, right) = (inner.x.max(visible.0), inner.max_x().min(visible.1));
    TextLayout { origin: Point::new(x, y + metrics.ascent), clip: Rect::new(left, y, (right - left).max(0.0), height) }
}

fn collect<'a>(m: Measured<'a>, tree: &TaffyTree<()>, origin: Point, visible: (f64, f64)) -> Placed<'a> {
    let l = tree.layout(m.taffy).expect(INFALLIBLE);
    let x = origin.x + f64::from(l.location.x);
    let y = origin.y + f64::from(l.location.y);
    let rect = Rect::new(x, y, f64::from(l.size.width), f64::from(l.size.height));
    let text = m.text.map(|metrics| place_text(&m.node.style, rect, &metrics, visible));
    let visible = (visible.0.max(rect.x), visible.1.min(rect.max_x()));
    let children = m.children.into_iter().map(|c| collect(c, tree, Point::new(x, y), visible)).collect();
    Placed { node: m.node, rect, text, children }
}

/// Lays out a window. The display is like a container around it, with the window at one edge and
/// in the middle of it, and without the room that the macOS menu bar takes.
pub fn place<'a>(root: &'a Node, window: &Window, d: &Display, m: &mut dyn TextMeasurer) -> Placed<'a> {
    let menu_bar = if d.menu_bar_visible && window.level != Level::Above { d.menu_bar_height } else { 0.0 };
    let (direction, align_x, align_y) = match window.edge {
        Edge::Top => (Direction::Column, AlignX::Center, AlignY::Top),
        Edge::Bottom => (Direction::Column, AlignX::Center, AlignY::Bottom),
        Edge::Left => (Direction::Row, AlignX::Left, AlignY::Center),
        Edge::Right => (Direction::Row, AlignX::Right, AlignY::Center),
    };
    let screen = Style {
        width: Length::Points(d.frame.width),
        height: Length::Points(d.frame.height),
        padding: Edges { top: menu_bar, ..Edges::default() },
        direction,
        align_x,
        align_y,
        ..Style::default()
    };
    let mut tree = TaffyTree::new();
    // Rounding is left to the scene, which knows what is drawn.
    tree.disable_rounding();
    let measured = measure(root, direction, &mut tree, m);
    let around = tree.new_with_children(style(&screen, Direction::Row), &[measured.taffy]).expect(INFALLIBLE);
    tree.compute_layout(around, Size::MAX_CONTENT).expect(INFALLIBLE);
    collect(measured, &tree, Point::new(d.frame.x, d.frame.y), (d.frame.x, d.frame.max_x()))
}

impl Placed<'_> {
    fn shift(&mut self, dx: f64, dy: f64) {
        self.rect = self.rect.offset(dx, dy);
        if let Some(text) = &mut self.text {
            text.origin = Point::new(text.origin.x + dx, text.origin.y + dy);
            text.clip = text.clip.offset(dx, dy);
        }
        self.children.iter_mut().for_each(|c| c.shift(dx, dy));
    }
}

/// Lays out a panel next to a window that is at `edge`, centred on `anchor` as far as the screen
/// allows. Its margin is the distance to the window and to the edges of the screen.
pub fn place_panel<'a>(
    panel: &'a Node,
    anchor: Rect,
    window: Rect,
    edge: Edge,
    d: &Display,
    m: &mut dyn TextMeasurer,
) -> Placed<'a> {
    let mut placed = place(panel, &Window { level: Level::Above, ..Window::default() }, d, m);
    let (r, gap, screen) = (placed.rect, panel.style.margin, d.frame);
    let beside = |middle: f64, size: f64, from: f64, to: f64| (middle - size / 2.0).min(to - size).max(from).round();
    let x = beside(anchor.x + anchor.width / 2.0, r.width, screen.x + gap.left, screen.max_x() - gap.right);
    let y = beside(anchor.y + anchor.height / 2.0, r.height, screen.y + gap.top, screen.max_y() - gap.bottom);
    let (x, y) = match edge {
        Edge::Top => (x, window.max_y() + gap.top),
        Edge::Bottom => (x, window.y - gap.bottom - r.height),
        Edge::Left => (window.max_x() + gap.left, y),
        Edge::Right => (window.x - gap.right - r.width, y),
    };
    placed.shift(x - r.x, y - r.y);
    placed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{FakePlatform, container, display, text};

    const FILL: Length = Length::Fill;

    fn px(n: f64) -> Length {
        Length::Points(n)
    }

    fn sized(width: Length, height: Length) -> Style {
        Style { width, height, ..Style::default() }
    }

    fn plain(s: &str) -> Node {
        text(s, Style::default())
    }

    fn at<'a>(root: &'a Node, edge: Edge) -> Placed<'a> {
        place(root, &Window { edge, ..Window::default() }, &display(1, 1, 0.0), &mut FakePlatform::new())
    }

    /// The left edges and widths of the children.
    fn row(p: &Placed) -> Vec<(f64, f64)> {
        p.children.iter().map(|c| (c.rect.x, c.rect.width)).collect()
    }

    #[test]
    fn a_bar_with_two_halves_and_a_centre() {
        let side = |align_x, s| container(Style { align_x, ..sized(FILL, Length::Fit) }, vec![plain(s)]);
        let middle = container(Style::default(), vec![plain("12:00")]);
        let bar = container(sized(FILL, px(30.0)), vec![side(AlignX::Left, "ab"), middle, side(AlignX::Right, "c")]);
        let p = at(&bar, Edge::Top);
        assert_eq!(p.rect, Rect::new(0.0, 0.0, 1000.0, 30.0));
        assert_eq!(row(&p), [(0.0, 475.0), (475.0, 50.0), (525.0, 475.0)]);
        assert_eq!(row(&p.children[0]), [(0.0, 20.0)]);
        assert_eq!(row(&p.children[2]), [(990.0, 10.0)]);
        // Texts are 14 high, and centred.
        assert_eq!(p.children[1].children[0].rect, Rect::new(475.0, 8.0, 50.0, 14.0));
    }

    #[test]
    fn percentages_gaps_padding_and_margins() {
        let half = || container(sized(Length::Percent(0.5), px(10.0)), vec![]);
        let bar = container(sized(px(200.0), px(20.0)), vec![half(), half()]);
        assert_eq!(row(&at(&bar, Edge::Left)), [(0.0, 100.0), (100.0, 100.0)]);

        let edges = Edges { left: 1.0, right: 2.0, top: 3.0, bottom: 4.0 };
        let style = Style { gap: 5.0, padding: edges, margin: edges, ..Style::default() };
        let padded = text("a", Style { margin: edges, padding: edges, ..Style::default() });
        let p = container(style, vec![padded, plain("b")]);
        let p = at(&p, Edge::Left);
        assert_eq!(p.rect.x, 1.0);
        assert_eq!(row(&p), [(3.0, 13.0), (23.0, 10.0)]);
        assert_eq!((p.rect.width, p.rect.height), (34.0, 35.0));
        assert_eq!(p.children[0].text.as_ref().unwrap().clip.x, 4.0);
    }

    #[test]
    fn columns_and_edges() {
        let column = |width, height| {
            let style = Style { direction: Direction::Column, align_x: AlignX::Center, ..sized(width, height) };
            container(style, vec![container(sized(FILL, FILL), vec![]), plain("a"), plain("bc")])
        };
        let bar = column(px(40.0), FILL);
        let p = at(&bar, Edge::Right);
        assert_eq!(p.rect, Rect::new(960.0, 0.0, 40.0, 800.0));
        assert_eq!(p.children[0].rect, Rect::new(960.0, 0.0, 40.0, 772.0));
        assert_eq!(p.children[2].rect, Rect::new(970.0, 786.0, 20.0, 14.0));
        // A small window is in the middle of its edge.
        let small = container(sized(px(100.0), px(20.0)), vec![]);
        assert_eq!(at(&small, Edge::Bottom).rect, Rect::new(450.0, 780.0, 100.0, 20.0));
        assert_eq!(at(&small, Edge::Left).rect, Rect::new(0.0, 390.0, 100.0, 20.0));
    }

    #[test]
    fn the_menu_bar_takes_room() {
        let mut d = display(1, 1, 1000.0);
        d.menu_bar_visible = true;
        let bar = container(sized(FILL, px(20.0)), vec![]);
        let rect = |level| place(&bar, &Window { level, ..Window::default() }, &d, &mut FakePlatform::new()).rect;
        assert_eq!(rect(Level::Below), Rect::new(1000.0, 24.0, 1000.0, 20.0));
        assert_eq!(rect(Level::Above).y, 0.0);
    }

    #[test]
    fn long_text_pushes_or_is_cut_off() {
        let long = || plain("0123456789");
        // Without a limit a container is as wide as its content, even when it should fill.
        let bar = container(sized(px(50.0), px(20.0)), vec![container(sized(FILL, px(20.0)), vec![long()])]);
        assert_eq!(at(&bar, Edge::Left).children[0].rect.width, 100.0);

        let limited = Style { max_width: Limit(px(30.0)), ..Style::default() };
        let boxed = container(limited.clone(), vec![long()]);
        let p = at(&boxed, Edge::Left);
        assert_eq!(p.rect.width, 30.0);
        assert_eq!(p.children[0].text.as_ref().unwrap().clip, Rect::new(0.0, 393.0, 30.0, 14.0));
        let direct = text("0123456789", Style { align_x: AlignX::Right, ..limited });
        let bar = container(Style::default(), vec![direct]);
        let p = at(&bar, Edge::Left);
        let t = p.children[0].text.as_ref().unwrap();
        assert_eq!((t.origin.x, t.clip.width), (0.0, 30.0));
    }

    #[test]
    fn texts_are_aligned_in_their_box() {
        let origin = |align_x, align_y| {
            let bar =
                container(Style::default(), vec![text("ab", Style { align_x, align_y, ..sized(px(40.0), px(34.0)) })]);
            let p = at(&bar, Edge::Top);
            let o = p.children[0].text.as_ref().unwrap().origin;
            (o.x - p.rect.x, o.y)
        };
        assert_eq!(origin(AlignX::Left, AlignY::Top), (0.0, 10.0));
        assert_eq!(origin(AlignX::Center, AlignY::Center), (10.0, 20.0));
        assert_eq!(origin(AlignX::Right, AlignY::Bottom), (20.0, 30.0));
    }

    #[test]
    fn panels_stay_on_the_screen() {
        let margin = Edges { left: 8.0, right: 8.0, top: 6.0, bottom: 4.0 };
        let panel = container(Style { margin, ..sized(px(100.0), px(40.0)) }, vec![plain("ab")]);
        let x = |x: f64| {
            let (anchor, window) = (Rect::new(x, 5.0, 20.0, 20.0), Rect::new(0.0, 0.0, 1000.0, 30.0));
            let p = place_panel(&panel, anchor, window, Edge::Top, &display(1, 1, 0.0), &mut FakePlatform::new());
            // What is in it goes with it.
            let text = p.children[0].text.as_ref().unwrap();
            assert_eq!(
                (p.rect.y, p.children[0].rect.x, text.clip.x, text.origin.x),
                (36.0, p.rect.x, p.rect.x, p.rect.x)
            );
            p.rect.x
        };
        assert_eq!((x(500.0), x(10.0), x(970.0)), (460.0, 8.0, 892.0));
    }
}
