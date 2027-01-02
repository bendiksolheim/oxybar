//! The event loop's brain. The platform calls [`App::pump`] whenever it is woken, then sleeps
//! until the returned deadline or the next event.
//!
//! Events become messages, messages change the program's state, and the state becomes a view.
//! However much happened, the view runs once per pump and display.

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use crate::anim::Animator;
use crate::config::{Stamp, stamp};
use crate::event::{Event, EventSender, MouseEvent, MouseKind, PlatformEvent, Waker, modifier_names};
use crate::geometry::Point;
use crate::ipc::{Request, Response};
use crate::layout::place;
use crate::lua::{Command, Program, Subscription};
use crate::panels::Panels;
use crate::platform::{Battery, Display, Platform};
use crate::scene::{Hit, WindowScene, build, diff};
use crate::style::Style;
use crate::timers::Timers;
use crate::tree::{Id, Message, Node, Spec, Step};
use crate::value::{Value, table};

/// How often animations advance.
pub const FRAME_INTERVAL: f64 = 1.0 / 60.0;
/// How often the config directory is checked for edits.
pub const RELOAD_INTERVAL: f64 = 1.0;
/// Runs `oxybar.exec` commands.
const SHELL: &str = "/bin/sh";

/// A command that is not done.
struct Running {
    command: Command,
    /// A timer started it.
    timed: bool,
    /// The same command was started again later, so nobody gets this one's result.
    superseded: bool,
}

pub struct App<P: Platform> {
    pub platform: P,
    config: Option<PathBuf>,
    stamp: Stamp,
    last_check: f64,
    /// `None` until a config has loaded.
    program: Option<Program>,
    displays: Vec<Display>,
    /// What the view last returned for each display.
    views: HashMap<u32, Vec<(Step, Spec)>>,
    /// The state or displays changed since the view last ran.
    stale: bool,
    /// Something other than an animation changed since the last frame.
    dirty: bool,
    animator: Animator,
    panels: Panels,
    scenes: Vec<WindowScene>,
    /// Where the mouse last did something.
    mouse_at: Point,
    /// The containers under the mouse, from the inside out.
    hovered: Vec<Hit>,
    timers: Timers<Message>,
    /// What the program was last told about.
    battery: Option<Battery>,
    /// The data of the last `volume_changed`.
    volume: Option<Value>,
    /// The apps of the last `audio_apps_changed`.
    audio_apps: Option<BTreeSet<String>>,
    sender: EventSender,
    rx: Receiver<Event>,
    /// By process id.
    waiting: HashMap<u64, Running>,
    next_process: u64,
    /// Runs commands. Tests replace it when a config's commands should do nothing.
    shell: &'static str,
    quit: bool,
}

impl<P: Platform> App<P> {
    pub fn new(platform: P, config: Option<PathBuf>, waker: Waker) -> Self {
        let (tx, rx) = mpsc::channel();
        App {
            platform,
            config,
            stamp: Stamp::new(),
            last_check: 0.0,
            program: None,
            displays: Vec::new(),
            views: HashMap::new(),
            stale: false,
            dirty: false,
            animator: Animator::default(),
            panels: Panels::default(),
            scenes: Vec::new(),
            mouse_at: Point::default(),
            hovered: Vec::new(),
            timers: Timers::default(),
            battery: None,
            volume: None,
            audio_apps: None,
            sender: EventSender::new(tx, waker),
            rx,
            waiting: HashMap::new(),
            next_process: 1,
            shell: SHELL,
            quit: false,
        }
    }

    /// A handle other threads (IPC, processes, the platform) use to post events.
    pub fn sender(&self) -> EventSender {
        self.sender.clone()
    }

    pub fn should_quit(&self) -> bool {
        self.quit
    }

    /// Loads the config and draws the first frame.
    pub fn start(&mut self, now: f64) -> Option<f64> {
        self.last_check = now;
        let _ = self.reload(now);
        self.pump(now)
    }

    /// Loads the config and logs how it went, including how long it took.
    pub fn reload(&mut self, now: f64) -> Result<(), String> {
        let started = Instant::now();
        let result = self.load(now);
        let elapsed = started.elapsed();
        match &result {
            Ok(()) => tracing::info!(?elapsed, "config loaded"),
            Err(e) => tracing::error!(?elapsed, "{e}"),
        }
        result
    }

    /// Replaces the program with a fresh one from the config file. On error the old one stays.
    fn load(&mut self, now: f64) -> Result<(), String> {
        let Some(path) = self.config.clone() else {
            return Err("no config file found; there is nothing to show".to_owned());
        };
        self.stamp = stamp(&path);
        self.refresh_displays();
        let source = std::fs::read_to_string(&path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        let error = |e: mlua::Error| format!("config error: {e}");
        let program = Program::load(&source, &path.to_string_lossy(), path.parent()).map_err(error)?;
        // A view that fails from the start is a broken config too.
        self.displays.iter().try_for_each(|d| program.view(d).map(drop)).map_err(error)?;

        self.timers = Timers::default();
        for s in program.subscriptions() {
            if let Subscription::Every(seconds, message) = s {
                self.timers.add(now, *seconds, message.clone());
            }
        }
        self.program = Some(program);
        self.views.clear();
        self.stale = true;
        self.animator = Animator::default();
        self.hovered.clear();
        self.waiting.clear();
        // What is on screen until the next frame has messages the new program may not know.
        self.scenes.iter_mut().for_each(|s| s.hits.clear());
        self.dispatch("started", &table([]));
        // These are otherwise only sent on changes.
        self.dispatch_space();
        self.battery = self.platform.battery();
        self.dispatch_battery();
        self.volume = None;
        self.refresh_volume();
        self.audio_apps = None;
        self.refresh_audio_apps();
        if let Some(app) = self.platform.front_app() {
            self.platform_event(PlatformEvent::FrontAppChanged(app));
        }
        Ok(())
    }

    /// Handles pending events and timers, draws, and returns when to wake next.
    pub fn pump(&mut self, now: f64) -> Option<f64> {
        while let Ok(event) = self.rx.try_recv() {
            self.handle(event, now);
        }
        for message in self.timers.due(now) {
            self.handle_message(&message, &table([]), true);
        }
        self.check_config(now);
        if self.render(now) {
            // No event says that the mouse is no longer over a panel that closed by itself.
            self.hover();
            self.render(now);
        }

        let frame = (self.animator.is_active() || self.panels.is_active()).then_some(now + FRAME_INTERVAL);
        let reload = self.config.as_ref().map(|_| self.last_check + RELOAD_INTERVAL);
        [self.timers.next_deadline(), frame, reload].into_iter().flatten().min_by(f64::total_cmp)
    }

    fn check_config(&mut self, now: f64) {
        if now - self.last_check < RELOAD_INTERVAL {
            return;
        }
        self.last_check = now;
        let changed = self.config.as_deref().is_some_and(|p| stamp(p) != self.stamp);
        if changed {
            let _ = self.reload(now);
        }
    }

    fn handle(&mut self, event: Event, now: f64) {
        match event {
            Event::Ipc { request, reply } => {
                let response = self.request(request, now);
                let _ = reply.send(response);
            }
            Event::ProcessDone { id, status, stdout } => {
                match self.waiting.remove(&id).map(|r| (r.command.cmd, r.command.message, r.superseded)) {
                    Some((cmd, Some(_), true)) => tracing::debug!(%cmd, "result dropped for a newer one"),
                    Some((_, Some(message), false)) => {
                        let result = table([("output", Value::Str(stdout)), ("status", f64::from(status).into())]);
                        self.send(&message, &result);
                    }
                    // Nobody else will tell that it failed.
                    Some((cmd, None, _)) if status != 0 => {
                        tracing::warn!(status, cmd = cmd.to_string(), "command failed")
                    }
                    // It went well, or it was started before a reload.
                    _ => {}
                }
            }
            Event::Platform(e) => self.platform_event(e),
        }
    }

    fn send(&mut self, message: &Message, event: &Value) {
        self.handle_message(message, event, false);
    }

    /// Lets the program handle a message, and starts the commands it asks for. Errors are logged,
    /// so one bad handler can't stop the bar.
    ///
    /// If the message is from a timer (`timed`), commands that an earlier tick started and that are
    /// still running are left out, or slow ones would pile up. Those from clicks and other events
    /// always run: each click may count, and each event may mean there is something new to fetch.
    ///
    /// Only the result of the newest of several equal commands is sent. Commands can finish in any
    /// order, and an older result could otherwise replace a newer one.
    fn handle_message(&mut self, message: &Message, event: &Value, timed: bool) {
        let program = self.program.as_mut().expect("only programs have messages");
        let commands = match program.update(message, event) {
            Ok(commands) => commands,
            Err(e) => return tracing::error!("lua error in the handler for '{}': {e}", message.name),
        };
        self.stale = true;
        let earlier = self.next_process;
        for command in commands {
            let is_same = |(id, r): (&u64, &Running)| *id < earlier && r.timed && r.command == command;
            if timed && self.waiting.iter().any(is_same) {
                tracing::debug!(cmd = %command.cmd, "still running since an earlier tick");
                continue;
            }
            for running in self.waiting.values_mut().filter(|r| r.command == command) {
                running.superseded = true;
            }
            let id = self.next_process;
            self.next_process += 1;
            let timeout = Duration::from_secs_f64(command.timeout);
            crate::process::spawn(self.shell, id, &command.cmd, timeout, self.sender.clone());
            self.waiting.insert(id, Running { command, timed, superseded: false });
        }
    }

    /// Sends the messages of everyone who subscribes to an event.
    fn dispatch(&mut self, event: &str, data: &Value) {
        let subscribed = |s: &Subscription| match s {
            Subscription::On(name, message) if name == event => Some(message.clone()),
            _ => None,
        };
        let subscriptions = self.program.iter().flat_map(Program::subscriptions);
        let messages: Vec<Message> = subscriptions.filter_map(subscribed).collect();
        for message in messages {
            self.send(&message, data);
        }
    }

    fn platform_event(&mut self, event: PlatformEvent) {
        use PlatformEvent as E;
        if matches!(event, E::DisplaysChanged | E::SpaceChanged | E::MenuBarChanged | E::SystemWoke) {
            self.refresh_displays();
        }
        match event {
            E::DisplaysChanged => self.dispatch("displays_changed", &table([])),
            E::SpaceChanged => self.dispatch_space(),
            E::MenuBarChanged => {}
            E::FrontAppChanged(app) => self.dispatch("front_app_changed", &table([("app", Value::Str(app))])),
            E::PowerChanged => {
                // Also sent when only the time remaining changes.
                let battery = self.platform.battery();
                if battery != self.battery {
                    self.battery = battery;
                    self.dispatch_battery();
                }
            }
            E::VolumeChanged => self.refresh_volume(),
            E::AudioAppsChanged => self.refresh_audio_apps(),
            E::SystemWillSleep => self.dispatch("system_will_sleep", &table([])),
            E::SystemWoke => self.dispatch("system_woke", &table([])),
            // A distributed notification is an event under its own name.
            E::Notification(name) => self.dispatch(&name, &table([])),
            E::Mouse(m) => self.mouse(&m),
        }
    }

    fn refresh_displays(&mut self) {
        let displays = self.platform.displays();
        if displays != self.displays {
            self.displays = displays;
            self.stale = true;
        }
    }

    /// The space of the active display. Views get to know the space of each display.
    fn dispatch_space(&mut self) {
        let active = self.displays.iter().find(|d| d.is_active).map_or(0, |d| d.space);
        self.dispatch("space_changed", &table([("space", f64::from(active).into())]));
    }

    /// Nothing is sent on machines without a battery.
    fn dispatch_battery(&mut self) {
        let Some(battery) = self.battery else { return };
        let data = table([
            ("percent", battery.percent().into()),
            ("charging", battery.charging.into()),
            ("plugged_in", battery.plugged_in.into()),
        ]);
        self.dispatch("battery_changed", &data);
    }

    /// Sends the volume if it differs from what was last sent. The platform also reports changes too
    /// small to show. Nothing is sent without an output device.
    fn refresh_volume(&mut self) {
        let data = self.platform.volume().map(|volume| {
            table([
                ("percent", volume.percent().map_or(Value::Nil, Value::from)),
                ("muted", volume.muted.into()),
                ("device", Value::Str(volume.device)),
            ])
        });
        if data != self.volume {
            self.volume = data.clone();
            data.iter().for_each(|data| self.dispatch("volume_changed", data));
        }
    }

    /// Sends the apps that are outputting sound, sorted, if they differ from what was last sent. The
    /// platform reports each change several times.
    fn refresh_audio_apps(&mut self) {
        let apps = Some(BTreeSet::from_iter(self.platform.audio_apps()));
        if apps != self.audio_apps {
            self.audio_apps = apps.clone();
            let names = apps.into_iter().flatten().map(Value::Str);
            let list = (1..).map(|i| Value::from(f64::from(i))).zip(names).collect();
            self.dispatch("audio_apps_changed", &table([("apps", Value::Table(list))]));
        }
    }

    /// The containers at a global point, from the inside out.
    fn hits_at(&self, p: Point) -> Vec<Hit> {
        let visible = self.scenes.iter().rev().filter(|s| s.props.visible);
        let hits = visible.map(|s| s.hits_at(p)).find(|hits| !hits.is_empty());
        hits.into_iter().flatten().cloned().collect()
    }

    /// Adds the containers around a panel, which are in other windows. The mouse is over them too,
    /// but clicks stay in the panel.
    fn with_outer(&self, mut hits: Vec<Hit>) -> Vec<Hit> {
        let Some(inner) = hits.first().map(|h| h.id.clone()) else { return hits };
        for h in self.scenes.iter().flat_map(|s| &s.hits) {
            if inner.is_within(&h.id) && !hits.iter().any(|o| o.id == h.id) {
                hits.push(h.clone());
            }
        }
        hits.sort_by_key(|h| std::cmp::Reverse(h.id.steps.len()));
        hits
    }

    fn mouse(&mut self, m: &MouseEvent) {
        self.mouse_at = m.location;
        match m.kind {
            MouseKind::Entered | MouseKind::Exited => self.hover(),
            MouseKind::Clicked | MouseKind::Scrolled => {
                let hits = self.hits_at(m.location);
                let message = |h: &Hit| {
                    let on = if m.kind == MouseKind::Clicked { &h.on.click } else { &h.on.scroll };
                    on.clone().map(|message| (message, h.origin))
                };
                // Only the innermost container that wants it gets it.
                let Some((message, origin)) = hits.iter().find_map(message) else { return };
                let event = table([
                    ("button", m.button.name().into()),
                    ("modifiers", Value::Str(modifier_names(m.flags))),
                    ("x", (m.location.x - origin.x).into()),
                    ("y", (m.location.y - origin.y).into()),
                    ("delta", m.delta.into()),
                ]);
                self.send(&message, &event);
            }
        }
    }

    /// Finds what the mouse is over now, and sends the messages for what it entered and left.
    fn hover(&mut self) {
        let hits = self.with_outer(self.hits_at(self.mouse_at));
        let ids = |hits: &[Hit]| hits.iter().map(|h| h.id.clone()).collect::<Vec<Id>>();
        let (old, new) = (ids(&self.hovered), ids(&hits));
        if old == new {
            return;
        }
        let left = self.hovered.iter().filter(|h| !new.contains(&h.id)).filter_map(|h| h.on.exit.clone());
        let entered = hits.iter().rev().filter(|h| !old.contains(&h.id)).filter_map(|h| h.on.enter.clone());
        let messages: Vec<Message> = left.chain(entered).collect();
        self.hovered = hits;
        self.dirty = true;
        for message in messages {
            self.send(&message, &table([]));
        }
    }

    fn request(&mut self, request: Request, now: f64) -> Response {
        match request {
            Request::Trigger { event, env } => {
                let data = env.into_iter().map(|(k, v)| (Value::Str(k), Value::Str(v))).collect();
                self.dispatch(&event, &Value::Table(data));
                Response::ok()
            }
            Request::Reload => match self.reload(now) {
                Ok(()) => Response::ok(),
                Err(e) => Response::error(e),
            },
            Request::Exit => {
                self.quit = true;
                Response::ok()
            }
        }
    }

    /// Runs the view for each display. If it fails for one, what is on that screen stays.
    fn run_view(&mut self) {
        let Some(program) = &self.program else { return };
        self.views.retain(|id, _| self.displays.iter().any(|d| d.id == *id));
        for d in &self.displays {
            match program.view(d) {
                Ok(roots) => drop(self.views.insert(d.id, roots)),
                Err(e) => tracing::error!("lua error in 'view': {e}"),
            }
        }
        self.dirty = true;
    }

    /// Brings the screen up to date: the view if the state changed, then styles, transitions,
    /// layout and drawing if anything on screen did. Returns whether a panel the mouse was over closed.
    fn render(&mut self, now: f64) -> bool {
        if std::mem::take(&mut self.stale) {
            self.run_view();
        }
        if !std::mem::take(&mut self.dirty) && !self.animator.is_active() && !self.panels.is_active() {
            return false;
        }
        let is_hovered = |id: &Id| self.hovered.iter().any(|h| h.id == *id);
        let mut windows = Vec::new();
        for d in &self.displays {
            for (step, spec) in self.views.get(&d.id).into_iter().flatten() {
                let root = spec.resolve(Id::root(d.id, step.clone()), &Style::default(), &is_hovered);
                let window = spec.window.as_ref().expect("the outermost containers are windows");
                windows.push((root, window, d));
            }
        }
        self.animator.apply(windows.iter_mut().map(|(root, ..)| root as &mut Node), now);
        let platform = &mut self.platform;
        let mut scenes: Vec<WindowScene> = Vec::new();
        for (root, window, d) in &windows {
            let placed = place(root, window, d, platform);
            scenes.extend(build(&placed, window, d, platform));
        }
        let mouse_is_in = |s: &WindowScene| self.hovered.first().is_some_and(|h| h.id.is_within(&s.key));
        let is_gone = |s: &WindowScene| !scenes.iter().any(|new| new.key == s.key);
        let closed = self.scenes.iter().any(|s| s.panel.is_some() && is_gone(s) && mouse_is_in(s));
        let displays = &self.displays;
        let scenes = self.panels.apply(scenes, &|id| displays.iter().any(|d| d.id == id.display), now);
        let changes = diff(&self.scenes, &scenes);
        if !changes.is_empty() {
            self.platform.apply(changes);
        }
        self.scenes = scenes;
        // What the mouse is over may have new messages. What is gone keeps its last ones.
        for hit in self.scenes.iter().flat_map(|s| &s.hits) {
            self.hovered.iter_mut().filter(|h| h.id == hit.id).for_each(|h| h.clone_from(hit));
        }
        closed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    use crate::event::MouseButton;
    use crate::platform::{DrawOp, LayerChange, Volume, WindowChange};
    use crate::testutil::{FakePlatform, display, logs, waker};
    use crate::value::Color;

    struct Fixture {
        dir: PathBuf,
        app: App<FakePlatform>,
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn fixture(name: &str, config: &str) -> Fixture {
        let dir = std::env::temp_dir().join(format!("rb-app-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("init.lua");
        std::fs::write(&path, config).unwrap();
        Fixture { app: App::new(FakePlatform::new(), Some(path), waker()), dir }
    }

    /// A program whose view is a bar with `content`, 30 high.
    fn program(fields: &str, content: &str) -> String {
        format!(
            "local rb = require('oxybar')
            return rb.program {{
                {fields},
                view = function(state, display)
                    return rb.container {{ window = {{}}, style = {{ width = 'fill', height = 30 }}, {content} }}
                end,
            }}"
        )
    }

    /// A program that shows each event it gets as a text: its message, and the data in order.
    fn recorder(subscriptions: &str) -> String {
        let fields = format!(
            "state = {{}},
            subscriptions = {{ {subscriptions} }},
            update = {{ got = function(state, name, event)
                local parts = {{}}
                for k, v in pairs(event) do table.insert(parts, k .. '=' .. tostring(v):gsub('\\n', '')) end
                table.sort(parts)
                table.insert(state, name .. ' ' .. table.concat(parts, ' '))
                return state
            end }}"
        );
        program(&fields, "state")
    }

    /// The texts on screen in the first window.
    fn texts(app: &App<FakePlatform>) -> Vec<String> {
        let ops = app.scenes.first().into_iter().flat_map(|s| &s.layers).flat_map(|l| &l.ops);
        ops.filter_map(|op| if let DrawOp::Text { text, .. } = op { Some(text.trim().to_owned()) } else { None })
            .collect()
    }

    /// How many layers were drawn, moved or removed since last time.
    fn layers(app: &mut App<FakePlatform>) -> (usize, usize) {
        let mut count = (0, 0);
        for change in app.platform.take() {
            let WindowChange::Update { layers, .. } = change else { continue };
            for layer in layers {
                let drawn = matches!(layer, LayerChange::Upsert { ops: Some(_), .. });
                *(if drawn { &mut count.0 } else { &mut count.1 }) += 1;
            }
        }
        count
    }

    fn ipc(app: &mut App<FakePlatform>, request: Request) -> Response {
        let (reply, rx) = mpsc::channel();
        app.sender().send(Event::Ipc { request, reply });
        app.pump(0.0);
        rx.recv().unwrap()
    }

    fn trigger(app: &mut App<FakePlatform>, event: &str) {
        let env = BTreeMap::from([("K".into(), "v".into())]);
        assert_eq!(ipc(app, Request::Trigger { event: event.into(), env }), Response::ok());
    }

    fn platform(app: &mut App<FakePlatform>, e: PlatformEvent) {
        app.sender().send(Event::Platform(e));
        app.pump(0.0);
    }

    fn mouse(app: &mut App<FakePlatform>, kind: MouseKind, x: f64) {
        let (location, button) = (Point::new(x, 15.0), MouseButton::Left);
        platform(app, PlatformEvent::Mouse(MouseEvent { kind, location, button, flags: 0x100000, delta: 2.0 }));
    }

    #[test]
    fn starts_without_a_config() {
        let mut app = App::new(FakePlatform::new(), None, waker());
        assert_eq!(app.start(0.0), None);
        platform(&mut app, PlatformEvent::DisplaysChanged);
        mouse(&mut app, MouseKind::Clicked, 1.0);
        assert!(app.platform.take().is_empty() && !app.should_quit());
        assert_eq!(app.reload(0.0), Err("no config file found; there is nothing to show".into()));
    }

    #[test]
    fn draws_only_what_changed() {
        let config = program(
            "state = 1, subscriptions = { rb.every(5, 'tick') }, update = { tick = function(n) return n + 1 end }",
            "'label', state",
        );
        let mut f = fixture("draw", &config);
        assert_eq!(f.app.start(0.0), Some(1.0));
        assert_eq!(texts(&f.app), ["label", "1"]);
        assert_eq!(layers(&mut f.app), (2, 0));
        assert_eq!(f.app.pump(4.5), Some(5.0));
        assert_eq!(layers(&mut f.app), (0, 0));
        f.app.pump(5.0);
        assert_eq!(texts(&f.app), ["label", "2"]);
        assert_eq!(layers(&mut f.app), (1, 0));
    }

    #[test]
    fn platform_events_become_messages() {
        let names = ["started", "space_changed", "front_app_changed", "battery_changed", "displays_changed"];
        let more = ["system_will_sleep", "system_woke", "AppleThemeChanged", "custom"];
        let on = |name: &&str| format!("rb.on('{name}', {{ 'got', '{name}' }})");
        let subscriptions = names.iter().chain(&more).map(on).collect::<Vec<_>>().join(", ");
        let mut f = fixture("events", &recorder(&subscriptions));
        let full = Battery { capacity: 50.0, max_capacity: 50.0, charging: false, plugged_in: true };
        f.app.platform.battery = Some(full);
        f.app.platform.front_app = Some("Finder".into());
        f.app.start(0.0);
        let initial = [
            "started",
            "space_changed space=1",
            "battery_changed charging=false percent=100 plugged_in=true",
            "front_app_changed app=Finder",
        ];
        assert_eq!(texts(&f.app), initial);
        f.app.platform.displays[0].is_active = false;
        for e in [
            PlatformEvent::SpaceChanged,
            PlatformEvent::DisplaysChanged,
            PlatformEvent::MenuBarChanged,
            PlatformEvent::PowerChanged,
            PlatformEvent::SystemWillSleep,
            PlatformEvent::SystemWoke,
            PlatformEvent::Notification("AppleThemeChanged".into()),
            PlatformEvent::Notification("Unrelated".into()),
        ] {
            platform(&mut f.app, e);
        }
        trigger(&mut f.app, "custom");
        f.app.platform.battery = Some(Battery { charging: true, ..full });
        platform(&mut f.app, PlatformEvent::PowerChanged);
        assert_eq!(
            texts(&f.app)[4..],
            [
                "space_changed space=0",
                "displays_changed",
                "system_will_sleep",
                "system_woke",
                "AppleThemeChanged",
                "custom K=v",
                "battery_changed charging=true percent=100 plugged_in=true",
            ]
        );
    }

    #[test]
    fn volume_is_sent_when_it_changes() {
        let mut f = fixture("volume", &recorder("rb.on('volume_changed', { 'got', 'volume' })"));
        let speakers = Volume { device: "Speakers".into(), level: Some(0.25), muted: false };
        let monitor = Volume { device: "Monitor".into(), level: None, muted: false };
        f.app.platform.volume = Some(speakers.clone());
        f.app.start(0.0);
        for volume in [
            Some(speakers.clone()),
            // Still 25 %.
            Some(Volume { level: Some(0.251), ..speakers.clone() }),
            Some(Volume { level: Some(0.3), ..speakers.clone() }),
            Some(Volume { muted: true, ..speakers }),
            Some(monitor.clone()),
            None,
            Some(monitor),
        ] {
            f.app.platform.volume = volume;
            platform(&mut f.app, PlatformEvent::VolumeChanged);
        }
        let sent = [
            "volume device=Speakers muted=false percent=25",
            "volume device=Speakers muted=false percent=30",
            "volume device=Speakers muted=true percent=25",
            "volume device=Monitor muted=false",
            "volume device=Monitor muted=false",
        ];
        assert_eq!(texts(&f.app), sent);
        // A new program hasn't been told anything.
        f.app.reload(0.0).unwrap();
        f.app.pump(0.0);
        assert_eq!(texts(&f.app), sent[4..]);
    }

    #[test]
    fn audio_apps_are_sent_when_they_change() {
        let fields = "state = {},
            subscriptions = { rb.on('audio_apps_changed', 'got') },
            update = { got = function(state, event)
                table.insert(state, #event.apps .. ':' .. table.concat(event.apps, ','))
                return state
            end }";
        let mut f = fixture("audio_apps", &program(fields, "state"));
        f.app.start(0.0);
        for apps in [&["Slack", "Music", "Slack"][..], &["Music", "Slack"], &["Music"], &[]] {
            f.app.platform.audio_apps = apps.iter().map(ToString::to_string).collect();
            platform(&mut f.app, PlatformEvent::AudioAppsChanged);
        }
        assert_eq!(texts(&f.app), ["0:", "2:Music,Slack", "1:Music", "0:"]);
        // A new program hasn't been told anything.
        f.app.reload(0.0).unwrap();
        f.app.pump(0.0);
        assert_eq!(texts(&f.app), ["0:"]);
    }

    #[test]
    fn commands_send_their_result() {
        let fields = "state = 'waiting',
            subscriptions = { rb.on('started', 'run') },
            update = {
                run = function(s) return s, { rb.exec('true'), rb.exec('echo out; exit 2', 'done') } end,
                done = function(_, result) return result.output .. result.status end,
            }";
        let mut f = fixture("commands", &program(fields, "state"));
        f.app.start(0.0);
        assert_eq!(texts(&f.app), ["waiting"]);
        let deadline = Instant::now() + Duration::from_secs(5);
        while texts(&f.app) == ["waiting"] && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
            f.app.pump(0.5);
        }
        assert_eq!(texts(&f.app), ["out\n2"]);
    }

    #[test]
    fn failed_commands_are_logged_if_nobody_gets_the_result() {
        let fields = "state = 0,
            subscriptions = { rb.on('started', 'run') },
            update = {
                run = function(s) return s, { rb.exec('exit 0'), rb.exec('exit 3'), rb.exec('exit 4', 'done') } end,
                done = function(s) return s end,
            }";
        let mut f = fixture("failed", &program(fields, ""));
        f.app.start(0.0);
        let out = logs(None, || {
            let deadline = Instant::now() + Duration::from_secs(5);
            while !f.app.waiting.is_empty() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(10));
                f.app.pump(0.5);
            }
        });
        assert!(out.contains(" WARN oxybar_core::app: command failed status=3 cmd=\"exit 3\""), "{out}");
        assert_eq!(out.lines().count(), 1, "{out}");
    }

    #[test]
    fn slow_commands_from_timers_do_not_pile_up() {
        let fields = "state = 0,
            subscriptions = { rb.every(1, 'run'), rb.on('event', 'run') },
            update = {
                run = function(n) return n + 1, { rb.exec('sleep 2'), rb.exec('sleep 2') } end,
            }";
        let mut f = fixture("slow", &program(fields, "state"));
        f.app.start(0.0);
        f.app.pump(1.0);
        assert_eq!((f.app.waiting.len(), texts(&f.app)), (2, vec!["1".to_owned()]));
        // The handler runs again, but not its commands.
        f.app.pump(2.0);
        assert_eq!((f.app.waiting.len(), texts(&f.app)), (2, vec!["2".to_owned()]));
        // Those from an event always run, and don't hold back the timer's.
        trigger(&mut f.app, "event");
        assert_eq!(f.app.waiting.len(), 4);
        f.app.waiting.retain(|_, r| !r.timed);
        f.app.pump(3.0);
        assert_eq!(f.app.waiting.len(), 4);
    }

    #[test]
    fn only_the_newest_of_equal_commands_sends_its_result() {
        let fields = "state = '',
            subscriptions = { rb.on('event', 'run') },
            update = {
                run = function(s) return s, { rb.exec('sleep 5', 'same'), rb.exec('sleep 5', { 'other', s }) } end,
                same = function(s, result) return s .. result.output end,
                other = function(s, _, result) return s .. result.output end,
            }";
        let mut f = fixture("newest", &program(fields, "state"));
        f.app.start(0.0);
        // Ids go up in the order the commands start. The results are made up, to control their order.
        let first = f.app.next_process;
        trigger(&mut f.app, "event");
        let done = |app: &mut App<_>, id, out: &str| {
            app.sender().send(Event::ProcessDone { id, status: 0, stdout: out.into() });
            app.pump(0.0);
        };
        // Other data makes it another command.
        done(&mut f.app, first + 1, "a");
        trigger(&mut f.app, "event");
        trigger(&mut f.app, "event");
        // The newest is done first, and the older ones are still ignored after that.
        done(&mut f.app, first + 4, "b");
        done(&mut f.app, first, "x");
        done(&mut f.app, first + 2, "x");
        assert_eq!(texts(&f.app), ["ab"]);
        // Nothing is left to supersede, so the next one counts again.
        trigger(&mut f.app, "event");
        done(&mut f.app, first + 6, "c");
        assert_eq!(texts(&f.app), ["abc"]);
    }

    #[test]
    fn failing_handlers_and_views_change_nothing() {
        let fields = "state = 1,
            subscriptions = { rb.on('bad', 'bad'), rb.on('hide', 'hide') },
            update = { bad = function() end, hide = function() return 2 end }";
        let mut f = fixture("failing", &program(fields, "state == 1 and 'fine' or error('oops')"));
        f.app.start(0.0);
        let out = logs(None, || trigger(&mut f.app, "bad"));
        assert!(out.contains("lua error in the handler for 'bad': ") && out.contains("returned no state"), "{out}");
        let out = logs(None, || trigger(&mut f.app, "hide"));
        assert!(out.contains("lua error in 'view': ") && out.contains("oops"), "{out}");
        assert_eq!(texts(&f.app), ["fine"]);
    }

    #[test]
    fn each_display_has_its_own_view() {
        let mut f = fixture("displays", &program("state = 0", "display.space, display.is_main and 'main'"));
        f.app.platform.displays.push(display(2, 2, 1000.0));
        f.app.platform.displays[1].space = 4;
        f.app.start(0.0);
        assert_eq!(f.app.scenes.len(), 2);
        assert_eq!(f.app.scenes.iter().map(|s| s.layers.len()).collect::<Vec<_>>(), [2, 1]);
        assert_eq!(f.app.scenes[1].props.frame.x, 1000.0);
        f.app.platform.take();
        f.app.platform.displays.pop();
        platform(&mut f.app, PlatformEvent::DisplaysChanged);
        assert!(matches!(f.app.platform.take()[..], [WindowChange::Close { .. }]));
    }

    #[test]
    fn mouse_events_go_to_the_innermost_that_wants_them() {
        let config = recorder("").replace(
            ", state }",
            ", rb.container {
                on_click = { 'got', 'outer' }, on_scroll = { 'got', 'scrolled' },
                on_enter = { 'got', 'entered' }, on_exit = { 'got', 'left' },
                style = { width = 100, height = 'fill' },
                rb.container { on_click = { 'got', 'inner' }, style = { width = 50, height = 'fill' } },
            }, state }",
        );
        let mut f = fixture("mouse", &config);
        f.app.start(0.0);
        for (kind, x) in [
            (MouseKind::Clicked, 60.0),
            (MouseKind::Clicked, 10.0),
            (MouseKind::Scrolled, 10.0),
            (MouseKind::Clicked, 900.0),
            (MouseKind::Entered, 10.0),
            (MouseKind::Entered, 10.0),
            (MouseKind::Entered, 60.0),
            (MouseKind::Exited, 5000.0),
        ] {
            mouse(&mut f.app, kind, x);
        }
        let event = |x| format!("button=left delta=2 modifiers=cmd x={x} y=15");
        assert_eq!(
            texts(&f.app),
            [
                format!("outer {}", event(60)),
                format!("inner {}", event(10)),
                format!("scrolled {}", event(10)),
                "entered".into(),
                "left".into(),
            ]
        );
        // Hidden windows get nothing.
        f.app.platform.displays[0].fullscreen = true;
        platform(&mut f.app, PlatformEvent::SpaceChanged);
        mouse(&mut f.app, MouseKind::Clicked, 10.0);
        assert_eq!(texts(&f.app).len(), 5);
    }

    /// A bar with a widget that opens a panel, which has a button that opens another one.
    fn with_panels(name: &str) -> Fixture {
        let fields = "state = { depth = 0, log = '' }, update = {
            depth = function(s, depth) s.depth = depth; s.log = s.log .. depth; return s end,
            clicked = function(s, what, e) s.log = s.log .. what .. e.x .. ',' .. e.y; return s end }";
        let content = "state.log, rb.container {
            on_enter = { 'depth', 1 }, on_exit = { 'depth', 0 }, on_click = { 'clicked', 'widget' },
            style = { width = 50, height = 20 },
            state.depth > 0 and rb.container {
                panel = { transition = { duration = 1, curve = 'linear' } },
                style = { width = 50, height = 40, align_y = 'top', margin = { top = 10 } },
                rb.container {
                    on_click = { 'depth', 2 }, style = { width = 50, height = 20 },
                    state.depth > 1 and rb.container {
                        panel = {}, on_click = { 'depth', 0 }, style = { width = 50, height = 30 },
                    },
                },
            },
        }";
        let mut f = fixture(name, &program(fields, content));
        f.app.start(0.0);
        f
    }

    /// Does something with the mouse at `y`, in the middle of the widget. Returns how many windows
    /// there are, and the log.
    fn at(f: &mut Fixture, kind: MouseKind, y: f64, now: f64) -> (usize, String) {
        let x = f.app.scenes[0].hits.iter().map(|h| h.origin.x).fold(0.0, f64::max) + 25.0;
        f.app.mouse(&MouseEvent { kind, location: Point::new(x, y), button: MouseButton::Left, flags: 0, delta: 0.0 });
        f.app.pump(now);
        (f.app.scenes.len(), texts(&f.app).concat())
    }

    #[test]
    fn a_panel_is_a_part_of_its_widget() {
        let mut f = with_panels("panel");
        assert_eq!(at(&mut f, MouseKind::Entered, 15.0, 0.0), (2, "1".into()));
        assert_eq!(f.app.pump(0.5), Some(0.5 + FRAME_INTERVAL));
        assert_eq!(f.app.scenes[1].props.alpha, 0.5);
        f.app.pump(1.0);
        // Under the widget, in the gap and in the panel.
        for y in [27.0, 35.0, 75.0] {
            assert_eq!(at(&mut f, MouseKind::Entered, y, 1.0), (2, "1".into()), "{y}");
        }
        // Clicks don't reach the widget from the panel, only from under it.
        assert_eq!(at(&mut f, MouseKind::Clicked, 75.0, 1.0).1, "1");
        assert_eq!(at(&mut f, MouseKind::Clicked, 15.0, 1.0).1, "1widget25,10");
        // It is there until it has closed, but the mouse can't get back into it.
        assert_eq!(at(&mut f, MouseKind::Exited, 500.0, 1.0), (2, "1widget25,100".into()));
        assert_eq!(at(&mut f, MouseKind::Entered, 75.0, 1.5), (2, "1widget25,100".into()));
        f.app.pump(2.0);
        assert_eq!(f.app.scenes.len(), 1);
    }

    #[test]
    fn panels_can_have_panels() {
        let mut f = with_panels("nested");
        at(&mut f, MouseKind::Entered, 15.0, 0.0);
        assert_eq!(at(&mut f, MouseKind::Clicked, 45.0, 1.0), (3, "12".into()));
        assert_eq!(f.app.scenes[2].props.frame.y, 80.0);
        assert_eq!(at(&mut f, MouseKind::Entered, 95.0, 1.0), (3, "12".into()));
        assert_eq!(f.app.hovered.len(), 5);
        // Closing it all from the inside also takes the mouse out of the widget.
        let (_, log) = at(&mut f, MouseKind::Clicked, 95.0, 1.0);
        assert_eq!(log, "1200");
        assert!(f.app.hovered.is_empty());
    }

    #[test]
    fn exit_messages_come_from_the_current_view() {
        let fields = "state = 'out',
            update = { enter = function() return 'in' end, exit = function(_, was) return 'was ' .. was end }";
        let content = "rb.container {
            on_enter = 'enter', on_exit = state == 'in' and { 'exit', state } or nil,
            style = { width = 50, height = 'fill' }, state,
        }";
        let mut f = fixture("exit", &program(fields, content));
        f.app.start(0.0);
        mouse(&mut f.app, MouseKind::Entered, 10.0);
        assert_eq!(texts(&f.app), ["in"]);
        mouse(&mut f.app, MouseKind::Exited, 500.0);
        assert_eq!(texts(&f.app), ["was in"]);
    }

    #[test]
    fn old_messages_never_reach_a_reloaded_program() {
        let config = |name: &str| {
            let update = format!("state = 0, update = {{ {name} = function(n) return n + 1 end }}");
            program(
                &update,
                &format!("rb.container {{ on_click = '{name}', style = {{ width = 50, height = 'fill' }}, state }}"),
            )
        };
        let mut f = fixture("stale", &config("before"));
        f.app.start(0.0);
        std::fs::write(f.dir.join("init.lua"), config("after")).unwrap();
        // Both are waiting when the loop wakes up.
        let (reply, _rx) = mpsc::channel();
        f.app.sender().send(Event::Ipc { request: Request::Reload, reply });
        mouse(&mut f.app, MouseKind::Clicked, 10.0);
        assert_eq!(texts(&f.app), ["0"]);
        mouse(&mut f.app, MouseKind::Clicked, 10.0);
        assert_eq!(texts(&f.app), ["1"]);
    }

    #[test]
    fn hovering_animates_without_running_the_view() {
        let config = program(
            "state = 0",
            "rb.log('view'), rb.container { 'x', style = {
                color = '#000000', transition = { duration = 1, curve = 'linear' }, hover = { color = '#ffffff' },
            } }",
        );
        let mut f = fixture("hover", &config);
        f.app.start(0.0);
        let color = |f: &Fixture| {
            let DrawOp::Text { color, .. } = f.app.scenes[0].layers[0].ops[0] else { panic!() };
            color
        };
        let out = logs(None, || {
            mouse(&mut f.app, MouseKind::Entered, 5.0);
            assert_eq!(color(&f), Color(0xff000000));
            assert_eq!(f.app.pump(0.5), Some(0.5 + FRAME_INTERVAL));
            assert_eq!(color(&f), Color(0xff808080));
            f.app.pump(1.5);
            assert_eq!(color(&f), Color::WHITE);
            assert!(!f.app.animator.is_active());
        });
        assert!(!out.contains("view"), "{out}");
    }

    #[test]
    fn hot_reload_and_bad_configs() {
        let bar = |text: &str| program("state = 0", &format!("'{text}'"));
        let mut f = fixture("reload", &bar("a"));
        let path = f.dir.join("init.lua");
        let out = logs(None, || assert!(f.app.start(0.0).is_some()));
        assert!(out.contains(" INFO oxybar_core::app: config loaded elapsed="), "{out}");
        let write = |source: &str| {
            std::thread::sleep(Duration::from_millis(20));
            std::fs::write(&path, source).unwrap();
        };
        write(&bar("b"));
        f.app.pump(0.5);
        assert_eq!(texts(&f.app), ["a"], "checked at most once per interval");
        f.app.pump(1.0);
        assert_eq!(texts(&f.app), ["b"]);

        for (bad, now) in [("this is not lua".to_owned(), 2.0), (program("state = 0", "error('x')"), 3.0)] {
            write(&bad);
            let out = logs(None, || assert!(f.app.pump(now).is_some()));
            assert!(out.contains("ERROR oxybar_core::app: config error: "), "{out}");
            assert_eq!(texts(&f.app), ["b"], "a broken config keeps the old bar");
        }
        assert!(ipc(&mut f.app, Request::Reload).error.unwrap().starts_with("config error:"));
        write(&bar("c"));
        assert_eq!(ipc(&mut f.app, Request::Reload), Response::ok());
        assert_eq!(texts(&f.app), ["c"]);
        std::fs::remove_file(&path).unwrap();
        assert!(f.app.reload(0.0).unwrap_err().starts_with("cannot read"));
        assert_eq!(ipc(&mut f.app, Request::Exit), Response::ok());
        assert!(f.app.should_quit());
    }
}

/// The shipped example configs must load and react to events.
#[cfg(test)]
mod example_configs {
    use super::*;
    use crate::event::MouseButton;
    use crate::platform::{DrawOp, Volume};
    use crate::testutil::{FakePlatform, waker};

    fn mouse(app: &mut App<FakePlatform>, kind: MouseKind, location: Point) {
        app.mouse(&MouseEvent { kind, location, button: MouseButton::Left, flags: 0, delta: 0.0 });
        app.pump(0.0);
    }

    fn app(file: &str) -> App<FakePlatform> {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/config").join(file);
        let mut app = App::new(FakePlatform::new(), Some(path), waker());
        app.platform.displays[0].notch_width = 200.0;
        app.platform.front_app = Some("Finder".into());
        app.platform.battery = Some(Battery { capacity: 87.0, max_capacity: 100.0, charging: true, plugged_in: true });
        app.platform.volume = Some(Volume { device: "Speakers".into(), level: Some(0.25), muted: false });
        app
    }

    /// Loads the config, but only echoes its commands.
    fn load(file: &str) -> App<FakePlatform> {
        let mut app = app(file);
        app.shell = "/bin/echo";
        app.reload(0.0).unwrap();
        app.waiting.clear();
        app.pump(0.0);
        app
    }

    fn texts(app: &App<FakePlatform>) -> Vec<(String, f64)> {
        let layers = app.scenes.iter().flat_map(|s| &s.layers);
        let text = |op: &DrawOp| if let DrawOp::Text { text, .. } = op { Some(text.clone()) } else { None };
        layers.filter_map(|l| Some((l.ops.iter().find_map(text)?, l.frame.x))).collect()
    }

    #[test]
    fn horizontal() {
        let mut app = load("init.lua");
        let shown = texts(&app);
        let names: Vec<&str> = shown.iter().map(|t| t.0.as_str()).collect();
        assert_eq!(names[..8], ["\u{F8FF}", "1", "2", "3", "4", "5", "Finder", "87%"]);
        let ops = app.scenes[0].layers.iter().flat_map(|l| &l.ops);
        let turn =
            |op: &DrawOp| if let DrawOp::Arc { start, end, .. } = op { Some((end - start).to_degrees()) } else { None };
        assert_eq!(ops.filter_map(turn).map(f64::round).collect::<Vec<_>>(), [360.0, 313.0]);
        assert_eq!(app.scenes[0].props.frame, crate::geometry::Rect::new(8.0, 10.0, 984.0, 32.0));
        // The left side ends before the notch in the middle, and the clock ends at the padding.
        assert!(shown[6].1 < 392.0 && shown[7].1 > 592.0);
        let clock = shown.last().unwrap();
        assert_eq!(clock.1 + 10.0 * clock.0.len() as f64 + 6.0 + 9.0, 984.0);
        app.send(
            &Message { name: "weather_loaded".into(), data: None },
            &table([("status", 0.0.into()), ("output", "+3°C\n".into())]),
        );
        app.pump(0.0);
        assert!(texts(&app).iter().any(|t| t.0 == "+3°C"));
    }

    #[test]
    fn volume() {
        let mut app = load("init.lua");
        let mut shown = |level, muted| {
            app.platform.volume = Some(Volume { device: "Speakers".into(), level, muted });
            app.platform_event(PlatformEvent::VolumeChanged);
            app.pump(0.0);
            let names: Vec<String> = texts(&app).into_iter().map(|t| t.0).collect();
            names[8..names.len() - 2].join(" ")
        };
        assert_eq!(shown(Some(0.25), false), "🔊 25%");
        assert_eq!(shown(Some(0.25), true), "🔇 25%");
        assert_eq!(shown(None, false), "🔊");
    }

    #[test]
    fn audio_apps() {
        let mut app = load("init.lua");
        app.platform.audio_apps = vec!["Slack".into(), "Music".into()];
        app.platform_event(PlatformEvent::AudioAppsChanged);
        app.pump(0.0);
        assert!(texts(&app).iter().any(|t| t.0 == "Music, Slack"));
    }

    #[test]
    fn caffeine() {
        let mut app = load("init.lua");
        let mut icon_after = |name: &str, status: f64| {
            app.send(&Message { name: name.into(), data: None }, &table([("status", status.into())]));
            app.pump(0.0);
            texts(&app).into_iter().map(|t| t.0).find(|t| ["☕", "💤"].contains(&t.as_str())).unwrap()
        };
        assert_eq!(icon_after("caffeine_checked", 1.0), "💤");
        assert_eq!(icon_after("toggle_caffeine", 0.0), "☕");
        assert_eq!(icon_after("toggle_caffeine", 0.0), "💤");
        // It was still running after a reload.
        assert_eq!(icon_after("caffeine_checked", 0.0), "☕");
        // It stopped by itself.
        assert_eq!(icon_after("caffeine_checked", 1.0), "💤");

        app.waiting.clear();
        app.send(&Message { name: "toggle_caffeine".into(), data: None }, &table([]));
        let bar = std::process::id().to_string();
        let started = app.waiting.values().next().unwrap().command.cmd.to_string();
        assert_eq!(started, format!("caffeinate -d -w {bar} >/dev/null &"));
    }

    #[test]
    fn vertical() {
        let mut app = load("vertical.lua");
        let done = |output: &str| table([("status", 0.0.into()), ("output", output.into())]);
        app.send(&Message { name: "workspaces_loaded".into(), data: None }, &done("1\nweb\n"));
        app.send(&Message { name: "focused_loaded".into(), data: None }, &done("web\n"));
        app.pump(0.0);
        let names: Vec<String> = texts(&app).into_iter().map(|t| t.0).collect();
        assert_eq!(names[..3], ["1", "web", "BAT"]);
        assert_eq!(app.scenes[0].props.frame, crate::geometry::Rect::new(0.0, 0.0, 40.0, 800.0));
    }

    #[test]
    fn volume_panel() {
        let mut app = load("init.lua");
        let bar = app.scenes[0].props.clone();
        // The middle of the percentage.
        let x = 8.0 + 15.0 + texts(&app).into_iter().find(|t| t.0 == "25%").unwrap().1;
        mouse(&mut app, MouseKind::Entered, Point::new(x, 25.0));
        app.pump(1.0);
        assert_eq!((app.scenes.len(), &app.scenes[0].props), (2, &bar));
        assert!(texts(&app).iter().any(|t| t.0 == "Nothing is playing"));

        let sets_volume = |h: &&Hit| h.on.click.as_ref().is_some_and(|m| m.name == "set_volume");
        let level = app.scenes[1].hits.iter().find(sets_volume).unwrap().rect;
        app.waiting.clear();
        mouse(&mut app, MouseKind::Clicked, Point::new(level.x + level.width / 2.0, level.y));
        let started = app.waiting.values().next().unwrap().command.cmd.to_string();
        assert_eq!(started, "osascript -e set volume output volume 50");
        // The new volume doesn't close it.
        app.platform.volume = Some(Volume { device: "Speakers".into(), level: Some(0.5), muted: false });
        app.platform_event(PlatformEvent::VolumeChanged);
        app.pump(1.0);
        assert!(app.scenes.len() == 2 && texts(&app).iter().any(|t| t.0 == "50%"));

        mouse(&mut app, MouseKind::Exited, Point::new(x, 500.0));
        app.pump(2.0);
        assert_eq!(app.scenes.len(), 1);
    }
}
