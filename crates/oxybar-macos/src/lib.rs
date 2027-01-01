//! The macOS backend: private SkyLight windows, CoreGraphics drawing and OS event sources.
//!
//! This crate is excluded from the coverage requirement because it can only run inside a GUI
//! session. Keep it thin: anything that is not a direct OS call belongs in `oxybar-core`.

mod audio_apps;
mod battery;
mod coreaudio;
mod displays;
mod draw;
mod events;
mod platform;
mod run;
mod volume;
mod window;

pub mod sys;

pub use platform::MacPlatform;
pub use run::run;
