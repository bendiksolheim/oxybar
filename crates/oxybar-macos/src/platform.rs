//! [`Platform`] implemented on SkyLight windows.

use std::collections::HashMap;

use objc2_app_kit::NSWorkspace;
use objc2_foundation::MainThreadMarker;
use oxybar_core::platform::{Battery, Display, Platform, TextMetrics, Volume, WindowChange};
use oxybar_core::style::Font;
use oxybar_core::tree::Id;

use crate::audio_apps::Processes;
use crate::draw::{self, Fonts};
use crate::sys::*;
use crate::volume::Output;
use crate::window::{self, Window};

pub struct MacPlatform {
    pub cid: Cid,
    mtm: MainThreadMarker,
    sticky_space: Option<u64>,
    windows: HashMap<Id, Window>,
    fonts: Fonts,
    output: Output,
    audio: Processes,
}

impl MacPlatform {
    pub fn new(mtm: MainThreadMarker) -> Result<MacPlatform, String> {
        let cid = unsafe { SLSMainConnectionID() };
        if cid == 0 {
            return Err("cannot connect to the WindowServer (is this a GUI session?)".into());
        }
        Ok(MacPlatform {
            cid,
            mtm,
            sticky_space: None,
            windows: HashMap::new(),
            fonts: Fonts::default(),
            output: Output::default(),
            audio: Processes::default(),
        })
    }

    pub fn close_all(&mut self) {
        for (_, w) in self.windows.drain() {
            w.close(self.cid);
        }
    }
}

impl Platform for MacPlatform {
    fn displays(&mut self) -> Vec<Display> {
        crate::displays::query(self.cid, self.mtm)
    }

    fn front_app(&mut self) -> Option<String> {
        let app = NSWorkspace::sharedWorkspace().frontmostApplication()?;
        app.localizedName().map(|s| s.to_string())
    }

    fn battery(&mut self) -> Option<Battery> {
        crate::battery::query()
    }

    fn volume(&mut self) -> Option<Volume> {
        self.output.query()
    }

    fn audio_apps(&mut self) -> Vec<String> {
        self.audio.query()
    }

    fn measure_text(&mut self, text: &str, font: &Font) -> TextMetrics {
        draw::measure(&mut self.fonts, text, font)
    }

    fn apply(&mut self, changes: Vec<WindowChange>) {
        let cid = self.cid;
        window::without_animation(|| {
            for change in changes {
                match change {
                    WindowChange::Close { key } => {
                        if let Some(w) = self.windows.remove(&key) {
                            w.close(cid);
                        }
                    }
                    WindowChange::Update { key, props, layers, tracking } => {
                        if props.as_ref().is_some_and(|p| p.sticky) && self.sticky_space.is_none() {
                            self.sticky_space = Some(window::create_sticky_space(cid));
                        }
                        let scale = props.as_ref().map_or(2.0, |p| p.scale);
                        let w = self.windows.entry(key).or_insert_with(|| Window::open(cid, scale));
                        if let Some(props) = props {
                            w.configure(cid, props, self.sticky_space);
                        }
                        w.update_layers(layers, &mut self.fonts);
                        if let Some(rects) = tracking {
                            w.set_tracking(cid, &rects);
                        }
                    }
                }
            }
        });
        for w in self.windows.values() {
            w.flush(cid);
        }
    }
}
