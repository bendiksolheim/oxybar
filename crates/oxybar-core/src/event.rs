//! Events flowing into the core's event loop, and the thread-safe sender used to post them.

use std::sync::Arc;
use std::sync::mpsc::Sender;

use crate::geometry::Point;
use crate::ipc::{Request, Response};

/// Wakes the platform's run loop so it calls [`crate::app::App::pump`].
pub type Waker = Arc<dyn Fn() + Send + Sync>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseKind {
    Clicked,
    Entered,
    Exited,
    Scrolled,
}

impl MouseKind {
    pub const ALL: [MouseKind; 4] = [MouseKind::Clicked, MouseKind::Entered, MouseKind::Exited, MouseKind::Scrolled];

    /// The event that widgets get.
    pub fn event(self) -> &'static str {
        match self {
            MouseKind::Clicked => "mouse_clicked",
            MouseKind::Entered => "mouse_entered",
            MouseKind::Exited => "mouse_exited",
            MouseKind::Scrolled => "mouse_scrolled",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Right,
    Other,
}

impl MouseButton {
    pub fn name(self) -> &'static str {
        match self {
            MouseButton::Left => "left",
            MouseButton::Right => "right",
            MouseButton::Other => "other",
        }
    }
}

/// CoreGraphics modifier flag bits, in the order they are reported.
const MODIFIERS: [(u64, &str); 4] = [(0x20000, "shift"), (0x40000, "ctrl"), (0x80000, "alt"), (0x100000, "cmd")];

/// Turns CoreGraphics event flags into `"shift,cmd"` style names.
pub fn modifier_names(flags: u64) -> String {
    MODIFIERS.iter().filter(|(bit, _)| flags & bit != 0).map(|(_, n)| *n).collect::<Vec<_>>().join(",")
}

#[derive(Debug, Clone, PartialEq)]
pub struct MouseEvent {
    pub kind: MouseKind,
    /// Global location, top-left origin.
    pub location: Point,
    pub button: MouseButton,
    /// CoreGraphics event flags.
    pub flags: u64,
    pub delta: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum PlatformEvent {
    DisplaysChanged,
    SpaceChanged,
    FrontAppChanged(String),
    /// Something about the power sources changed, maybe not the battery.
    PowerChanged,
    SystemWillSleep,
    SystemWoke,
    MenuBarChanged,
    Mouse(MouseEvent),
    /// A distributed notification arrived.
    Notification(String),
}

#[derive(Debug)]
pub enum Event {
    Platform(PlatformEvent),
    Ipc { request: Request, reply: Sender<Response> },
    ProcessDone { id: u64, status: i32, stdout: String },
}

/// A cloneable, thread-safe handle for posting events to the event loop.
#[derive(Clone)]
pub struct EventSender {
    tx: Sender<Event>,
    waker: Waker,
}

impl EventSender {
    pub fn new(tx: Sender<Event>, waker: Waker) -> Self {
        EventSender { tx, waker }
    }

    /// Posts an event and wakes the loop. Returns false if the loop has shut down.
    pub fn send(&self, event: Event) -> bool {
        let ok = self.tx.send(event).is_ok();
        (self.waker)();
        ok
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc;

    #[test]
    fn modifiers_and_buttons() {
        assert_eq!(modifier_names(0), "");
        assert_eq!(modifier_names(0x20000 | 0x100000), "shift,cmd");
        assert_eq!(modifier_names(0x40000 | 0x80000), "ctrl,alt");
        assert_eq!(
            [MouseButton::Left, MouseButton::Right, MouseButton::Other].map(MouseButton::name),
            ["left", "right", "other"]
        );
    }

    #[test]
    fn sender_wakes_the_loop() {
        let wakes = Arc::new(AtomicUsize::new(0));
        let counter = wakes.clone();
        let (tx, rx) = mpsc::channel();
        let sender = EventSender::new(
            tx,
            Arc::new(move || {
                counter.fetch_add(1, Ordering::SeqCst);
            }),
        );
        assert!(sender.clone().send(Event::Platform(PlatformEvent::SpaceChanged)));
        assert!(matches!(rx.recv().unwrap(), Event::Platform(PlatformEvent::SpaceChanged)));
        drop(rx);
        assert!(!sender.send(Event::Platform(PlatformEvent::SystemWoke)));
        assert_eq!(wakes.load(Ordering::SeqCst), 2);
    }
}
