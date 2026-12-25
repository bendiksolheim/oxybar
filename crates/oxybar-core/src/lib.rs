//! OxyBar's platform-independent core: the model, layout, Lua runtime, IPC and event loop.
//! Everything here is covered by tests; macOS specifics live in `oxybar-macos`.

pub mod anim;
pub mod app;
pub mod cli;
pub mod config;
pub mod event;
pub mod geometry;
pub mod ipc;
pub mod layout;
pub mod logging;
pub mod lua;
pub mod model;
pub mod platform;
pub mod process;
pub mod scene;
pub mod style;
pub mod timers;
pub mod value;
pub mod view;
pub mod world;

#[cfg(test)]
mod testutil;
