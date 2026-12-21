//! The boundary between the testable core and the operating system.
//!
//! `rustybar-macos` implements [`Platform`]; tests use a fake. Everything crossing this
//! boundary is plain data, so the platform side needs no logic of its own.

use serde::Serialize;

use crate::geometry::Rect;
use crate::style::Font;
use crate::value::Color;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Display {
    pub id: u32,
    /// 1-based position in the display arrangement.
    pub arrangement: usize,
    /// Global frame, top-left origin.
    pub frame: Rect,
    pub scale: f64,
    /// Height of the camera housing; `0` if the display has no notch.
    pub notch_height: f64,
    pub menu_bar_height: f64,
    /// True if the native menu bar permanently takes up space (autohide is off).
    pub menu_bar_visible: bool,
    pub is_main: bool,
    pub is_active: bool,
    /// Mission Control index of the space currently shown on this display.
    pub space: u32,
    pub fullscreen: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct TextMetrics {
    pub width: f64,
    pub ascent: f64,
    pub descent: f64,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
pub enum WindowKey {
    Bar { display: u32 },
    Popup { display: u32, host: String },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub enum DrawOp {
    /// A rounded rectangle, filled and/or stroked.
    Rect { rect: Rect, radius: f64, fill: Color, border: Color, border_width: f64 },
    /// A single line of text. `origin` is the start of the baseline; drawing is clipped to `clip`.
    Text { origin: crate::geometry::Point, clip: Rect, text: String, font: Font, color: Color },
}

#[derive(Debug, Clone, PartialEq)]
pub struct WindowProps {
    /// Global frame, top-left origin.
    pub frame: Rect,
    pub level: i32,
    pub blur_radius: f64,
    /// Hidden windows stay open but are moved off-screen.
    pub visible: bool,
    /// Keep the window on every space.
    pub sticky: bool,
    pub scale: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum LayerChange {
    /// Create or update a layer. `ops` is `None` when the contents are unchanged.
    Upsert {
        key: String,
        z: usize,
        frame: Rect,
        ops: Option<Vec<DrawOp>>,
    },
    Remove {
        key: String,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum WindowChange {
    /// Create the window if needed, then apply whatever changed.
    Update {
        key: WindowKey,
        props: Option<WindowProps>,
        layers: Vec<LayerChange>,
        /// Hover tracking rects in window-local coordinates, when they changed.
        tracking: Option<Vec<Rect>>,
    },
    Close {
        key: WindowKey,
    },
}

pub trait Platform {
    fn displays(&mut self) -> Vec<Display>;
    fn measure_text(&mut self, text: &str, font: &Font) -> TextMetrics;
    /// Applies one batch of changes atomically.
    fn apply(&mut self, changes: Vec<WindowChange>);
}
