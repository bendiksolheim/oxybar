//! Shared test fakes.

use crate::event::Waker;
use crate::geometry::Rect;
use crate::platform::{Display, Platform, TextMetrics, WindowChange};
use crate::style::Font;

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
}

impl FakePlatform {
    pub fn new() -> Self {
        FakePlatform { displays: vec![display(1, 1, 0.0)], applied: vec![] }
    }

    pub fn take(&mut self) -> Vec<WindowChange> {
        std::mem::take(&mut self.applied).into_iter().flatten().collect()
    }
}

impl Platform for FakePlatform {
    fn displays(&mut self) -> Vec<Display> {
        self.displays.clone()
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
