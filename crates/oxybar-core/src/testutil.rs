//! Shared test fakes.

use crate::event::Waker;
use crate::geometry::Rect;
use crate::model::Item;
use crate::platform::{Battery, Display, Platform, TextMetrics, WindowChange};
use crate::style::{Font, Position, TextStyle, WidgetStyle};
use crate::value::Color;
use crate::view::{Container, Content, Id, Text, View};

fn texts(strings: &[&str]) -> Vec<Content> {
    let style = TextStyle::inherit(&Font::default(), Color::WHITE);
    strings.iter().map(|s| Content::Text(Text { string: (*s).into(), style: style.clone() })).collect()
}

/// An item showing plain texts.
pub fn item(name: &str, position: Position, strings: &[&str]) -> Item {
    let view = View { content: texts(strings), ..View::default() };
    Item { name: name.into(), position, view: Some(view), ..Item::default() }
}

/// A container with plain texts and no key.
pub fn container(style: WidgetStyle, strings: &[&str]) -> Container {
    Container { id: Id::default(), view: View { style, content: texts(strings) } }
}

/// The style of a piece of content that is a text.
pub fn text_style(content: &mut Content) -> &mut TextStyle {
    let Content::Text(text) = content else { panic!("expected a text") };
    &mut text.style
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
        notch_height: 0.0,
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
