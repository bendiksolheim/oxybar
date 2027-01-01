//! OxyBar's platform-independent core: the view tree, layout, Lua runtime, IPC and event loop.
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
pub mod panels;
pub mod platform;
pub mod process;
pub mod scene;
pub mod style;
pub mod timers;
pub mod tree;
pub mod value;

#[cfg(test)]
mod testutil;
