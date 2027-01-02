//! The boundary between the testable core and the operating system.
//!
//! `oxybar-macos` implements [`Platform`]; tests use a fake. Everything crossing this
//! boundary is plain data, so the platform side needs no logic of its own.

use crate::geometry::{Point, Rect};
use crate::style::{Cap, Font};
use crate::tree::Id;
use crate::value::Color;

#[derive(Debug, Clone, PartialEq)]
pub struct Display {
    pub id: u32,
    /// 1-based position in the display arrangement.
    pub arrangement: usize,
    /// Global frame, top-left origin.
    pub frame: Rect,
    pub scale: f64,
    /// Width of the camera housing; `0` if the display has no notch.
    pub notch_width: f64,
    pub menu_bar_height: f64,
    /// True if the native menu bar permanently takes up space (autohide is off).
    pub menu_bar_visible: bool,
    pub is_main: bool,
    pub is_active: bool,
    /// Mission Control index of the space currently shown on this display.
    pub space: u32,
    pub fullscreen: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Battery {
    /// In the same unit as `max_capacity`.
    pub capacity: f64,
    pub max_capacity: f64,
    pub charging: bool,
    /// Running on a power adapter, which a full battery does without charging.
    pub plugged_in: bool,
}

impl Battery {
    /// How full it is, as a whole number.
    pub fn percent(&self) -> f64 {
        (100.0 * self.capacity / self.max_capacity.max(1.0)).round()
    }
}

/// The volume of the default output device.
#[derive(Debug, Clone, PartialEq)]
pub struct Volume {
    /// The device's name.
    pub device: String,
    /// From 0 to 1, or `None` if the device has no volume control.
    pub level: Option<f32>,
    pub muted: bool,
}

impl Volume {
    /// The level as a whole number.
    pub fn percent(&self) -> Option<f64> {
        self.level.map(|level| (100.0 * f64::from(level)).round())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct TextMetrics {
    pub width: f64,
    pub ascent: f64,
    pub descent: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum DrawOp {
    /// A rounded rectangle, filled and/or stroked.
    Rect { rect: Rect, radius: f64, fill: Color, border: Color, border_width: f64 },
    /// A stroke of `width` along a part of a circle, clockwise. The angles are in radians from the
    /// right, and `end` is after `start` by at most a whole turn.
    Arc { center: Point, radius: f64, start: f64, end: f64, width: f64, color: Color, cap: Cap },
    /// A single line of text. `origin` is the start of the baseline; drawing is clipped to `clip`.
    Text { origin: Point, clip: Rect, text: String, font: Font, color: Color },
}

#[derive(Debug, Clone, PartialEq)]
pub struct WindowProps {
    /// Global frame, top-left origin.
    pub frame: Rect,
    pub level: i32,
    pub blur_radius: f64,
    /// From 0 to 1, for everything in the window.
    pub alpha: f64,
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
        key: Id,
        z: usize,
        frame: Rect,
        ops: Option<Vec<DrawOp>>,
    },
    Remove {
        key: Id,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum WindowChange {
    /// Create the window if needed, then apply whatever changed.
    Update {
        key: Id,
        props: Option<WindowProps>,
        layers: Vec<LayerChange>,
        /// Hover tracking rects in window-local coordinates, when they changed.
        tracking: Option<Vec<Rect>>,
    },
    Close {
        key: Id,
    },
}

pub trait Platform {
    fn displays(&mut self) -> Vec<Display>;
    /// The name of the frontmost application.
    fn front_app(&mut self) -> Option<String>;
    /// The built-in battery, if there is one.
    fn battery(&mut self) -> Option<Battery>;
    /// The volume, if there is an output device.
    fn volume(&mut self) -> Option<Volume>;
    /// The names of the apps that are outputting sound, in any order and possibly repeated.
    fn audio_apps(&mut self) -> Vec<String>;
    fn measure_text(&mut self, text: &str, font: &Font) -> TextMetrics;
    /// Applies one batch of changes atomically.
    fn apply(&mut self, changes: Vec<WindowChange>);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn battery_percentage() {
        let battery = |capacity, max_capacity| Battery { capacity, max_capacity, charging: false, plugged_in: false };
        assert_eq!(battery(87.0, 100.0).percent(), 87.0);
        assert_eq!(battery(2000.0, 3000.0).percent(), 67.0);
        assert_eq!(battery(0.0, 0.0).percent(), 0.0);
    }
}
