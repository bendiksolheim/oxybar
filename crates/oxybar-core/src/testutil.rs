//! Shared test fakes.

use crate::event::Waker;
use crate::geometry::Rect;
use crate::platform::{Battery, Display, Platform, TextMetrics, Volume, WindowChange};
use crate::style::{Font, Style};
use crate::tree::{Content, Handlers, Id, Node, Step};

fn node(style: Style, content: Content) -> Node {
    let id = Id::root(1, Step::Position(vec![1]));
    Node { id, style, on: Handlers::default(), tracked: false, panel: None, draw: Vec::new(), content }
}

pub fn text(string: &str, style: Style) -> Node {
    node(style, Content::Text(string.into()))
}

/// Moves something into a container: it was at position 1 on the display.
fn nest(node: &mut Node, position: usize) {
    node.id.steps[0] = Step::Position(vec![position]);
    node.id.steps.insert(0, Step::Position(vec![1]));
    if let Content::Children(children) = &mut node.content {
        children.iter_mut().for_each(|c| nest(c, position));
    }
}

/// Everything in it gets an id that fits its place.
pub fn container(style: Style, mut children: Vec<Node>) -> Node {
    children.iter_mut().enumerate().for_each(|(i, c)| nest(c, i + 1));
    node(style, Content::Children(children))
}

/// Every character is 10px wide; ascent 10, descent 4.
pub fn metrics(text: &str) -> TextMetrics {
    TextMetrics { width: 10.0 * text.chars().count() as f64, ascent: 10.0, descent: 4.0 }
}

pub fn display(id: u32, arrangement: usize, x: f64) -> Display {
    Display {
        id,
        arrangement,
        frame: Rect::new(x, 0.0, 1000.0, 800.0),
        scale: 2.0,
        notch_width: 0.0,
        menu_bar_height: 24.0,
        menu_bar_visible: false,
        is_main: arrangement == 1,
        is_active: arrangement == 1,
        space: 1,
        fullscreen: false,
    }
}

#[derive(Default)]
pub struct FakePlatform {
    pub displays: Vec<Display>,
    pub applied: Vec<Vec<WindowChange>>,
    pub front_app: Option<String>,
    pub battery: Option<Battery>,
    pub volume: Option<Volume>,
    pub audio_apps: Vec<String>,
}

impl FakePlatform {
    pub fn new() -> Self {
        FakePlatform { displays: vec![display(1, 1, 0.0)], ..FakePlatform::default() }
    }

    pub fn take(&mut self) -> Vec<WindowChange> {
        std::mem::take(&mut self.applied).into_iter().flatten().collect()
    }
}

impl Platform for FakePlatform {
    fn displays(&mut self) -> Vec<Display> {
        self.displays.clone()
    }
    fn front_app(&mut self) -> Option<String> {
        self.front_app.clone()
    }
    fn battery(&mut self) -> Option<Battery> {
        self.battery
    }
    fn volume(&mut self) -> Option<Volume> {
        self.volume.clone()
    }
    fn audio_apps(&mut self) -> Vec<String> {
        self.audio_apps.clone()
    }
    fn measure_text(&mut self, text: &str, _font: &Font) -> TextMetrics {
        metrics(text)
    }
    fn apply(&mut self, changes: Vec<WindowChange>) {
        self.applied.push(changes);
    }
}

/// A waker that does nothing; tests pump the loop themselves.
pub fn waker() -> Waker {
    std::sync::Arc::new(|| {})
}

/// Runs `f` and returns what it logged on this thread.
pub fn logs(filter: Option<&str>, f: impl FnOnce()) -> String {
    use tracing_subscriber::fmt::MakeWriter;
    // tracing caches whether anyone wants a log call when it is first reached, possibly by another
    // test's thread that has no subscriber. A global one that wants everything (and discards it)
    // keeps that answer from being "no". Only the first call sets it.
    let _ = tracing::subscriber::set_global_default(tracing_subscriber::registry());
    // The subscriber's writer must be 'static; leaking a few bytes in a test is the simplest way.
    let out: &'static std::sync::Mutex<Vec<u8>> = Box::leak(Box::default());
    let subscriber = crate::logging::subscriber(filter, false, move || out.make_writer());
    tracing::subscriber::with_default(subscriber, f);
    String::from_utf8(out.lock().unwrap().clone()).unwrap()
}
