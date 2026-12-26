//! The event loop's brain. The platform calls [`App::pump`] whenever it is woken, then sleeps
//! until the returned deadline or the next event.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use crate::config::{Stamp, stamp};
use crate::event::{Event, EventSender, MouseEvent, MouseKind, PlatformEvent, Waker, modifier_names};
use crate::ipc::{Request, Response};
use crate::layout::layout;
use crate::lua::{Runtime, Task};
use crate::platform::{Battery, Platform};
use crate::scene::{Hit, WindowScene, build, diff};
use crate::value::Value;
use crate::world::Effect;

/// How often animations advance.
pub const FRAME_INTERVAL: f64 = 1.0 / 60.0;
/// How often the config directory is checked for edits.
pub const RELOAD_INTERVAL: f64 = 1.0;
/// Runs `oxybar.exec` commands.
const SHELL: &str = "/bin/sh";
/// Limit on effect rounds per pump, so triggers that trigger each other cannot hang the bar.
const MAX_EFFECT_ROUNDS: usize = 64;

pub struct App<P: Platform> {
    pub platform: P,
    config: Option<PathBuf>,
    stamp: Stamp,
    last_check: f64,
    runtime: Runtime,
    scenes: Vec<WindowScene>,
    /// The widget under the mouse, and the keys of the containers in it that are too.
    hovered: Option<(String, Vec<String>)>,
    /// What widgets were last told about.
    battery: Option<Battery>,
    sender: EventSender,
    rx: Receiver<Event>,
    /// Lua functions waiting for a command, by process id.
    waiting: HashMap<u64, Task>,
    next_process: u64,
    displays_dirty: bool,
    reload_requested: bool,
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
            runtime: Runtime::new(None).expect("creating an empty Lua runtime"),
            scenes: Vec::new(),
            hovered: None,
            battery: None,
            sender: EventSender::new(tx, waker),
            rx,
            waiting: HashMap::new(),
            next_process: 1,
            displays_dirty: true,
            reload_requested: false,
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
        self.refresh_displays();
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

    /// Replaces the Lua runtime with a fresh one running the config file. On error the old one stays.
    fn load(&mut self, now: f64) -> Result<(), String> {
        let Some(path) = self.config.clone() else {
            return Err("no config file found; running with an empty bar".to_owned());
        };
        self.stamp = stamp(&path);
        let source = std::fs::read_to_string(&path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        let runtime = Runtime::new(path.parent()).expect("creating a Lua runtime");
        {
            let mut w = runtime.world.borrow_mut();
            w.now = now;
            w.displays = self.platform.displays();
        }
        runtime.exec(&source, &path.to_string_lossy()).map_err(|e| format!("config error: {e}"))?;
        // A config that reloads itself while loading would reload forever.
        runtime.world.borrow_mut().effects.retain(|e| !matches!(e, Effect::Reload));
        self.runtime = runtime;
        self.waiting.clear();
        self.hovered = None;
        self.displays_dirty = true;
        self.runtime.start();
        // These are otherwise only sent on changes.
        self.dispatch_space();
        self.battery = self.platform.battery();
        self.dispatch_battery();
        if let Some(app) = self.platform.front_app() {
            self.platform_event(PlatformEvent::FrontAppChanged(app));
        }
        self.process_effects();
        Ok(())
    }

    /// Handles pending events, timers and animations, renders, and returns when to wake next.
    pub fn pump(&mut self, now: f64) -> Option<f64> {
        self.runtime.world.borrow_mut().now = now;
        while let Ok(event) = self.rx.try_recv() {
            self.handle(event, now);
        }
        let due = self.runtime.world.borrow_mut().timers.due(now);
        for timer in due {
            self.runtime.fire(timer);
        }
        self.process_effects();
        if std::mem::take(&mut self.reload_requested) {
            let _ = self.reload(now);
        }
        self.check_config(now);
        self.runtime.world.borrow_mut().step_animations(now);
        self.render();

        let w = self.runtime.world.borrow();
        let frame = w.animator.is_active().then_some(now + FRAME_INTERVAL);
        let reload = self.config.as_ref().map(|_| self.last_check + RELOAD_INTERVAL);
        [w.timers.next_deadline(), frame, reload].into_iter().flatten().min_by(f64::total_cmp)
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
                // Unknown if it was started before a reload.
                if let Some(task) = self.waiting.remove(&id) {
                    self.runtime.resume(task, stdout, status);
                }
            }
            Event::Platform(e) => self.platform_event(e),
        }
        self.process_effects();
    }

    fn platform_event(&mut self, event: PlatformEvent) {
        use PlatformEvent as E;
        if matches!(event, E::DisplaysChanged | E::SpaceChanged | E::MenuBarChanged | E::SystemWoke) {
            self.refresh_displays();
        }
        let rt = &self.runtime;
        let none = |_: Option<&str>| Vec::new();
        match event {
            E::DisplaysChanged => rt.dispatch("displays_changed", None, &none),
            E::SpaceChanged => self.dispatch_space(),
            E::MenuBarChanged => {}
            E::FrontAppChanged(app) => {
                rt.dispatch("front_app_changed", None, &|_| vec![("app".into(), Value::Str(app.clone()))]);
            }
            E::PowerChanged => {
                // Also sent when only the time remaining changes.
                let battery = self.platform.battery();
                if battery != self.battery {
                    self.battery = battery;
                    self.dispatch_battery();
                }
            }
            E::SystemWillSleep => rt.dispatch("system_will_sleep", None, &none),
            E::SystemWoke => rt.dispatch("system_woke", None, &none),
            // A distributed notification is an event under its own name.
            E::Notification(name) => rt.dispatch(&name, None, &none),
            E::Mouse(m) => self.mouse(&m),
        }
    }

    fn refresh_displays(&mut self) {
        self.runtime.set_displays(self.platform.displays());
        self.displays_dirty = true;
    }

    /// Which widgets have their space shown is in the `ctx` of their views instead.
    fn dispatch_space(&self) {
        let w = self.runtime.world.borrow();
        let active = w.displays.iter().find(|d| d.is_active).map_or(0, |d| d.space);
        drop(w);
        self.runtime.dispatch("space_changed", None, &|_| vec![("space".into(), Value::from(f64::from(active)))]);
    }

    /// Nothing is sent on machines without a battery.
    fn dispatch_battery(&self) {
        let Some(battery) = self.battery else { return };
        self.runtime.dispatch("battery_changed", None, &|_| {
            vec![
                ("percent".into(), Value::from(battery.percent())),
                ("charging".into(), Value::from(battery.charging)),
                ("plugged_in".into(), Value::from(battery.plugged_in)),
            ]
        });
    }

    /// The top-most widget or container under a global point.
    fn hit(&self, p: crate::geometry::Point) -> Option<&Hit> {
        self.scenes.iter().rev().filter(|s| s.props.visible).flat_map(|s| s.hits.iter()).find(|h| h.contains(p))
    }

    fn mouse(&mut self, m: &MouseEvent) {
        let hit = self.hit(m.location);
        let rt = &self.runtime;
        match m.kind {
            MouseKind::Clicked | MouseKind::Scrolled => {
                let Some(hit) = hit else { return };
                rt.dispatch_mouse(m.kind.event(), hit, |rect| {
                    vec![
                        ("button".into(), Value::from(m.button.name())),
                        ("modifiers".into(), Value::Str(modifier_names(m.flags))),
                        ("x".into(), Value::Number(m.location.x - rect.x)),
                        ("y".into(), Value::Number(m.location.y - rect.y)),
                        ("delta".into(), Value::Number(m.delta)),
                    ]
                });
            }
            MouseKind::Entered | MouseKind::Exited => {
                let now = hit.map(|h| (h.widget.clone(), h.keys()));
                if now == self.hovered {
                    return;
                }
                let widget = |hovered: &Option<(String, Vec<String>)>| hovered.as_ref().map(|h| h.0.clone());
                let (old, new) = (widget(&self.hovered), widget(&now));
                let moved = old != new;
                if let Some(old) = old.filter(|_| moved) {
                    rt.set_hovered(&old, None);
                    rt.dispatch(MouseKind::Exited.event(), Some(&old), &|_| Vec::new());
                }
                if let Some((name, keys)) = &now {
                    rt.set_hovered(name, Some(keys.clone()));
                }
                if let Some(new) = new.filter(|_| moved) {
                    rt.dispatch(MouseKind::Entered.event(), Some(&new), &|_| Vec::new());
                }
                self.hovered = now;
            }
        }
    }

    /// Runs effects requested by Lua until none are left.
    fn process_effects(&mut self) {
        for _ in 0..MAX_EFFECT_ROUNDS {
            let effects = std::mem::take(&mut self.runtime.world.borrow_mut().effects);
            if effects.is_empty() {
                return;
            }
            for effect in effects {
                match effect {
                    Effect::Exec { cmd, timeout, task } => {
                        let id = self.next_process;
                        self.next_process += 1;
                        self.waiting.insert(id, task);
                        crate::process::spawn(SHELL, id, &cmd, Duration::from_secs_f64(timeout), self.sender.clone());
                    }
                    Effect::Trigger { event, env } => self.runtime.dispatch(&event, None, &|_| env.clone()),
                    Effect::Reload => self.reload_requested = true,
                }
            }
        }
        tracing::warn!("too many chained triggers; dropping the rest");
        self.runtime.world.borrow_mut().effects.clear();
    }

    fn request(&mut self, request: Request, now: f64) -> Response {
        match request {
            Request::Trigger { event, env } => {
                let env = env.into_iter().map(|(k, v)| (k, Value::Str(v))).collect();
                self.runtime.world.borrow_mut().effects.push(Effect::Trigger { event, env });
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

    fn render(&mut self) {
        let mut w = self.runtime.world.borrow_mut();
        if !w.dirty && !self.displays_dirty {
            return;
        }
        let bars = layout(&w.model, &w.displays, &mut self.platform);
        let scales = w.displays.iter().map(|d| (d.id, d.scale)).collect();
        let scenes = build(&w.model, &bars, &scales);
        let changes = diff(&self.scenes, &scenes);
        if !changes.is_empty() {
            self.platform.apply(changes);
        }
        self.scenes = scenes;
        w.dirty = false;
        self.displays_dirty = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    use crate::event::MouseButton;
    use crate::geometry::Point;
    use crate::platform::{LayerChange, WindowChange};
    use crate::testutil::{FakePlatform, logs};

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
        let app = App::new(FakePlatform::new(), Some(path), crate::testutil::waker());
        Fixture { dir, app }
    }

    /// A config with one bar item.
    fn bar(name: &str) -> String {
        format!(
            "oxybar.bar {{ left = {{ oxybar.widget {{ name = '{name}', view = function() return {{ 'x' }} end }} }} }}"
        )
    }

    fn seen(app: &App<FakePlatform>) -> Vec<String> {
        app.runtime.lua.globals().get::<Option<Vec<String>>>("seen").unwrap().unwrap_or_default()
    }

    fn layer_keys(changes: &[WindowChange]) -> Vec<String> {
        let layers = changes
            .iter()
            .filter_map(|c| if let WindowChange::Update { layers, .. } = c { Some(layers) } else { None });
        let key = |l: &LayerChange| match l {
            LayerChange::Upsert { key, .. } | LayerChange::Remove { key } => key.clone(),
        };
        layers.flatten().map(key).collect()
    }

    fn ipc(app: &mut App<FakePlatform>, request: Request) -> Response {
        let (reply, rx) = mpsc::channel();
        app.sender().send(Event::Ipc { request, reply });
        app.pump(0.0);
        rx.recv().unwrap()
    }

    fn platform(app: &mut App<FakePlatform>, e: PlatformEvent) {
        app.sender().send(Event::Platform(e));
        app.pump(0.0);
    }

    const RECORDER: &str = r#"
        seen = {}
        local function record(env)
            local parts = { env.event }
            for _, k in ipairs({ "widget", "app", "space", "selected", "percent", "charging", "plugged_in", "button", "modifiers", "x", "delta" }) do
                if env[k] ~= nil then table.insert(parts, k .. "=" .. tostring(env[k])) end
            end
            table.insert(seen, table.concat(parts, " "))
        end
    "#;

    #[test]
    fn starts_without_a_config() {
        let mut app = App::new(FakePlatform::new(), None, crate::testutil::waker());
        assert_eq!(app.start(0.0), None);
        assert_eq!(layer_keys(&app.platform.take()), ["bar"]);
        assert_eq!(app.reload(0.0), Err("no config file found; running with an empty bar".into()));
        assert!(!app.should_quit());
    }

    #[test]
    fn renders_config_and_only_redraws_changes() {
        let mut f = fixture(
            "render",
            r#"
            oxybar.bar { right = { oxybar.widget {
                name = "clock",
                state = "12:00",
                on = { tick = function() return "12:01" end },
                view = function(state) return { state } end,
            } } }
            "#,
        );
        assert_eq!(f.app.start(10.0), Some(11.0));
        assert_eq!(layer_keys(&f.app.platform.take()), ["bar", "item:clock"]);
        f.app.pump(10.5);
        assert!(f.app.platform.take().is_empty());
        let r = ipc(&mut f.app, Request::Trigger { event: "tick".into(), env: BTreeMap::new() });
        assert_eq!(r, Response::ok());
        assert_eq!(layer_keys(&f.app.platform.take()), ["item:clock"]);
    }

    #[test]
    fn timers_and_processes() {
        let mut f = fixture(
            "timers",
            r#"
            seen = {}
            oxybar.every(1, function() table.insert(seen, "tick") end)
            oxybar.after(0, function()
                local out, status = oxybar.exec("echo out; exit 2")
                table.insert(seen, out .. status)
            end)
            "#,
        );
        f.app.start(0.0);
        f.app.pump(0.1);
        let deadline = Instant::now() + Duration::from_secs(5);
        while seen(&f.app).is_empty() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
            f.app.pump(0.5);
        }
        assert_eq!(seen(&f.app), ["out\n2"]);
        assert_eq!(f.app.pump(1.0), Some(2.0));
        assert_eq!(seen(&f.app), ["out\n2", "tick"]);
        // An unknown process id (e.g. from before a reload) is ignored.
        f.app.sender().send(Event::ProcessDone { id: 999, status: 0, stdout: String::new() });
        f.app.pump(1.2);
    }

    #[test]
    fn hot_reload_and_bad_configs() {
        let mut f = fixture("reload", &bar("a"));
        let path = f.dir.join("init.lua");
        f.app.start(0.0);
        f.app.platform.take();
        std::thread::sleep(Duration::from_millis(20));
        std::fs::write(&path, bar("b")).unwrap();
        f.app.pump(0.5);
        assert!(f.app.platform.take().is_empty(), "checked at most once per interval");
        f.app.pump(1.0);
        assert_eq!(layer_keys(&f.app.platform.take()), ["item:a", "item:b"]);
        // Nothing changed: no reload.
        f.app.pump(2.0);
        assert!(f.app.platform.take().is_empty());

        std::thread::sleep(Duration::from_millis(20));
        std::fs::write(&path, "this is not lua").unwrap();
        f.app.pump(3.0);
        assert!(f.app.platform.take().is_empty(), "a broken config keeps the old bar");
        let r = ipc(&mut f.app, Request::Reload);
        assert!(r.error.unwrap().starts_with("config error:"));

        std::fs::write(&path, bar("c")).unwrap();
        assert_eq!(ipc(&mut f.app, Request::Reload), Response::ok());
        std::fs::remove_file(&path).unwrap();
        assert!(f.app.reload(0.0).unwrap_err().starts_with("cannot read"));
    }

    #[test]
    fn hot_reload_watches_the_whole_config_directory() {
        let mut f = fixture("reloaddir", "require('plugins.a')");
        let plugins = f.dir.join("plugins");
        std::fs::create_dir_all(&plugins).unwrap();
        std::fs::write(plugins.join("a.lua"), bar("a")).unwrap();
        f.app.start(0.0);
        f.app.platform.take();

        // An edited plugin takes effect.
        std::thread::sleep(Duration::from_millis(20));
        std::fs::write(plugins.join("a.lua"), bar("b")).unwrap();
        f.app.pump(1.0);
        assert_eq!(layer_keys(&f.app.platform.take()), ["item:a", "item:b"]);

        // So does adding or removing a file, even one the config doesn't use. Nothing else reloads.
        let mut reloads = |now: f64| {
            let before = std::rc::Rc::downgrade(&f.app.runtime.world);
            f.app.pump(now);
            !std::ptr::eq(before.as_ptr(), std::rc::Rc::as_ptr(&f.app.runtime.world))
        };
        assert!(!reloads(2.0));
        std::fs::write(plugins.join("unused.lua"), "").unwrap();
        assert!(reloads(3.0));
        assert!(!reloads(4.0));
        std::fs::remove_file(plugins.join("unused.lua")).unwrap();
        assert!(reloads(5.0));
        assert!(!reloads(6.0));
    }

    #[test]
    fn loading_the_config_is_logged() {
        let mut f = fixture("log", &bar("a"));
        let out = logs(None, || assert!(f.app.start(0.0).is_some()));
        assert!(out.contains(" INFO oxybar_core::app: config loaded elapsed="), "{out}");

        std::fs::write(f.dir.join("init.lua"), "this is not lua").unwrap();
        let out = logs(None, || assert!(!ipc(&mut f.app, Request::Reload).ok));
        assert!(out.contains("ERROR oxybar_core::app: config error: "), "{out}");
        assert!(out.contains(" elapsed="), "{out}");
    }

    #[test]
    fn lua_can_request_a_reload() {
        let config = "oxybar.reload()\noxybar.subscribe('again', function() oxybar.reload() end)";
        let mut f = fixture("luareload", config);
        f.app.start(0.0);
        let first = std::rc::Rc::as_ptr(&f.app.runtime.world);
        f.app.pump(0.1);
        assert_eq!(std::rc::Rc::as_ptr(&f.app.runtime.world), first, "a reload while loading is ignored");
        assert!(ipc(&mut f.app, Request::Trigger { event: "again".into(), env: BTreeMap::new() }).ok);
        assert_ne!(std::rc::Rc::as_ptr(&f.app.runtime.world), first);
    }

    #[test]
    fn ipc_requests() {
        let mut f = fixture(
            "ipc",
            &format!(
                "{RECORDER}
                oxybar.bar {{ style = {{ height = 40 }}, left = {{}} }}
                oxybar.subscribe('custom', record)"
            ),
        );
        f.app.start(0.0);
        let env = BTreeMap::from([("app".into(), "x".into())]);
        assert_eq!(ipc(&mut f.app, Request::Trigger { event: "custom".into(), env }), Response::ok());
        assert_eq!(seen(&f.app), ["custom app=x"]);

        assert_eq!(ipc(&mut f.app, Request::Exit), Response::ok());
        assert!(f.app.should_quit());
    }

    #[test]
    fn platform_events_reach_subscribers() {
        let config = format!(
            "{RECORDER}
            local function w(name, space)
                return oxybar.widget {{ name = name, space = space, view = function() end, on = {{ space_changed = function(_, env) record(env) end }} }}
            end
            oxybar.bar {{ left = {{ w('s1', 1), w('s2', 2), w('plain') }} }}
            oxybar.subscribe({{ 'displays_changed', 'front_app_changed', 'system_will_sleep', 'system_woke',
                'battery_changed', 'AppleThemeChanged' }}, record)"
        );
        let mut f = fixture("platform", &config);
        f.app.platform.front_app = Some("Finder".into());
        f.app.start(0.0);
        for e in [
            PlatformEvent::SpaceChanged,
            PlatformEvent::DisplaysChanged,
            PlatformEvent::MenuBarChanged,
            PlatformEvent::FrontAppChanged("Safari".into()),
            PlatformEvent::SystemWillSleep,
            PlatformEvent::SystemWoke,
            PlatformEvent::Notification("AppleThemeChanged".into()),
            PlatformEvent::Notification("Unrelated".into()),
        ] {
            platform(&mut f.app, e);
        }
        assert_eq!(
            seen(&f.app),
            [
                // Once when the config has loaded, then on changes.
                "space_changed widget=s1 space=1",
                "space_changed widget=s2 space=1",
                "space_changed widget=plain space=1",
                "front_app_changed app=Finder",
                "space_changed widget=s1 space=1",
                "space_changed widget=s2 space=1",
                "space_changed widget=plain space=1",
                "displays_changed",
                "front_app_changed app=Safari",
                "system_will_sleep",
                "system_woke",
                "AppleThemeChanged",
            ]
        );
    }

    #[test]
    fn battery_events_are_sent_when_it_changes() {
        let mut f = fixture("battery", &format!("{RECORDER}\noxybar.subscribe('battery_changed', record)"));
        f.app.start(0.0);
        platform(&mut f.app, PlatformEvent::PowerChanged);
        assert!(seen(&f.app).is_empty(), "there is no battery");
        let full = Battery { capacity: 50.0, max_capacity: 50.0, charging: false, plugged_in: true };
        f.app.platform.battery = Some(full);
        platform(&mut f.app, PlatformEvent::PowerChanged);
        platform(&mut f.app, PlatformEvent::PowerChanged);
        assert_eq!(seen(&f.app), ["battery_changed percent=100 charging=false plugged_in=true"]);
        // A reloaded config is told again.
        f.app.reload(0.0).unwrap();
        assert_eq!(seen(&f.app).len(), 1);
    }

    #[test]
    fn triggered_data_is_copied_for_each_handler() {
        let config = r#"
            seen = {}
            for _ = 1, 2 do
                oxybar.subscribe("custom", function(env)
                    table.insert(seen, env.a.b .. #env.a.list)
                    env.a.b = "changed"
                end)
            end
            oxybar.trigger("custom", { a = { b = "x", list = { 1, 2 } } })
        "#;
        let mut f = fixture("nested", config);
        f.app.start(0.0);
        assert_eq!(seen(&f.app), ["x2", "x2"]);
    }

    #[test]
    fn space_change_without_an_active_display() {
        let mut f = fixture("nodisplay", &format!("{RECORDER}\noxybar.subscribe('space_changed', record)"));
        f.app.platform.displays[0].is_active = false;
        f.app.start(0.0);
        platform(&mut f.app, PlatformEvent::SpaceChanged);
        assert_eq!(seen(&f.app), ["space_changed space=0"; 2]);
    }

    #[test]
    fn mouse_events_hit_items() {
        let config = format!(
            "{RECORDER}
            local function rec(_, env) record(env) end
            local function view() return {{ style = {{ width = 50 }} }} end
            local function w(name)
                return oxybar.widget {{ name = name, view = view, on = {{
                    mouse_entered = rec, mouse_exited = rec, mouse_scrolled = rec, mouse_clicked = rec,
                }} }}
            end
            oxybar.bar {{ style = {{ height = 30 }}, left = {{ w('a'), w('b'), oxybar.widget {{ name = 'c', view = view }} }} }}"
        );
        let mut f = fixture("mouse", &config);
        f.app.start(0.0);
        let mouse = |kind, x: f64| {
            PlatformEvent::Mouse(MouseEvent {
                kind,
                location: Point::new(x, 10.0),
                button: MouseButton::Right,
                flags: 0x100000,
                delta: 2.0,
            })
        };
        for e in [
            mouse(MouseKind::Clicked, 10.0),
            mouse(MouseKind::Clicked, 500.0),
            mouse(MouseKind::Scrolled, 60.0),
            mouse(MouseKind::Entered, 10.0),
            mouse(MouseKind::Entered, 10.0),
            mouse(MouseKind::Entered, 60.0),
            mouse(MouseKind::Exited, 500.0),
        ] {
            platform(&mut f.app, e);
        }
        assert_eq!(
            seen(&f.app),
            [
                "mouse_clicked widget=a button=right modifiers=cmd x=10 delta=2",
                "mouse_scrolled widget=b button=right modifiers=cmd x=10 delta=2",
                "mouse_entered widget=a",
                "mouse_exited widget=a",
                "mouse_entered widget=b",
                "mouse_exited widget=b",
            ]
        );
        // Hidden bars receive no clicks.
        {
            let mut w = f.app.runtime.world.borrow_mut();
            w.displays[0].fullscreen = true;
            w.dirty = true;
        }
        f.app.pump(0.0);
        platform(&mut f.app, mouse(MouseKind::Clicked, 10.0));
        assert_eq!(seen(&f.app).len(), 6);
    }

    #[test]
    fn containers_get_their_own_mouse_events() {
        let config = format!(
            "{RECORDER}
            local function rec(who)
                return function(state, env)
                    table.insert(seen, who .. ' ' .. env.event .. ' ' .. env.widget .. ' x=' .. env.x)
                    return state + 1
                end
            end
            oxybar.bar {{ style = {{ height = 30 }}, left = {{ oxybar.widget {{
                name = 'w',
                state = 0,
                on = {{
                    mouse_clicked = rec('widget'),
                    mouse_entered = function(_, env) record(env) end,
                    mouse_exited = function(_, env) record(env) end,
                }},
                view = function(state, ctx)
                    hovered = tostring(ctx.is_hovered('outer')) .. ' ' .. tostring(ctx.is_hovered('inner'))
                    shown = state
                    return {{
                        style = {{ padding = 10 }},
                        oxybar.container {{
                            key = 'outer',
                            on = {{ mouse_clicked = rec('outer'), mouse_scrolled = rec('outer') }},
                            oxybar.container {{ style = {{ width = 20 }} }},
                            oxybar.container {{
                                key = 'inner',
                                style = {{ width = 20 }},
                                on = {{ mouse_clicked = rec('inner') }},
                            }},
                        }},
                    }}
                end,
            }} }} }}"
        );
        let mut f = fixture("containers", &config);
        f.app.start(0.0);
        let mut mouse = |kind, x: f64| {
            let (location, button) = (Point::new(x, 10.0), MouseButton::Left);
            platform(&mut f.app, PlatformEvent::Mouse(MouseEvent { kind, location, button, flags: 0, delta: 0.0 }));
            let globals = f.app.runtime.lua.globals();
            (globals.get::<String>("hovered").unwrap(), globals.get::<u32>("shown").unwrap())
        };
        // The innermost container with a handler gets the event, and changes the widget's state.
        for (kind, x, state) in [
            (MouseKind::Clicked, 5.0, 1),
            (MouseKind::Clicked, 15.0, 2),
            (MouseKind::Clicked, 35.0, 3),
            (MouseKind::Scrolled, 35.0, 4),
            (MouseKind::Scrolled, 5.0, 4),
        ] {
            assert_eq!(mouse(kind, x), ("false false".into(), state));
        }
        // Moving inside the widget only changes what is hovered.
        for (x, hovered) in [(5.0, "false false"), (15.0, "true false"), (35.0, "true true"), (500.0, "false false")] {
            assert_eq!(mouse(MouseKind::Entered, x).0, hovered);
        }
        assert_eq!(
            seen(&f.app),
            [
                "widget mouse_clicked w x=5",
                "outer mouse_clicked w x=5",
                "inner mouse_clicked w x=5",
                "outer mouse_scrolled w x=25",
                "mouse_entered widget=w",
                "mouse_exited widget=w",
            ]
        );
    }

    #[test]
    fn hovering_animates_the_view() {
        let mut f = fixture(
            "anim",
            r#"oxybar.bar { left = { oxybar.widget { name = "a", view = function(_, ctx)
                return { style = { width = ctx.hovered and 100 or 50, transition = { duration = 1, curve = "linear" } } }
            end } } }"#,
        );
        f.app.start(0.0);
        let width = |f: &Fixture| f.app.scenes[0].hits[0].rect.width;
        let mouse = |kind, x| {
            let location = Point::new(x, 10.0);
            PlatformEvent::Mouse(MouseEvent { kind, location, button: MouseButton::Left, flags: 0, delta: 0.0 })
        };
        platform(&mut f.app, mouse(MouseKind::Entered, 10.0));
        assert_eq!(width(&f), 50.0);
        assert_eq!(f.app.pump(0.5), Some(0.5 + FRAME_INTERVAL));
        assert_eq!(width(&f), 75.0);
        assert_eq!(f.app.pump(1.0), Some(2.0));
        assert_eq!(width(&f), 100.0);
        platform(&mut f.app, mouse(MouseKind::Exited, 500.0));
        f.app.pump(1.5);
        assert!(width(&f) < 100.0);
    }

    #[test]
    fn runaway_triggers_are_cut_off() {
        let mut f = fixture("loop", r#"oxybar.subscribe("ping", function() oxybar.trigger("ping") end)"#);
        f.app.start(0.0);
        assert!(ipc(&mut f.app, Request::Trigger { event: "ping".into(), env: BTreeMap::new() }).ok);
        assert!(f.app.runtime.world.borrow().effects.is_empty());
    }
}

/// The shipped example config must load and react to events.
#[cfg(test)]
mod example_config {
    use super::*;
    use crate::event::MouseButton;
    use crate::geometry::Point;
    use crate::testutil::{FakePlatform, waker};

    #[test]
    fn loads_and_handles_events() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/config/init.lua");
        let mut app = App::new(FakePlatform::new(), Some(path), waker());
        app.platform.front_app = Some("Finder".into());
        app.platform.battery = Some(Battery { capacity: 87.0, max_capacity: 100.0, charging: true, plugged_in: true });
        assert!(app.reload(0.0).is_ok());
        let names: Vec<String> = app.runtime.world.borrow().model.items.iter().map(|i| i.name.clone()).collect();
        let expected =
            ["apple", "space.1", "space.2", "space.3", "space.4", "space.5", "front_app", "battery", "clock"];
        assert_eq!(names, expected);
        app.pump(0.0);
        let view = |app: &App<FakePlatform>, name: &str| {
            app.runtime.world.borrow().model.item(name).unwrap().view.clone().unwrap()
        };
        assert_eq!(view(&app, "front_app").content[0].text().string, "Finder");
        let battery = view(&app, "battery").content;
        assert_eq!(battery.iter().map(|t| t.text().string.as_str()).collect::<Vec<_>>(), ["AC", "87%"]);
        let space = |n: &str| view(&app, n).style.background.color;
        assert_ne!(space("space.1"), space("space.2"));
        // Hovering the clock fades its background in.
        assert!(!view(&app, "clock").style.background.is_visible());
        let clock = app.scenes[0].hits.iter().find(|h| h.widget == "clock").map(|h| h.rect).unwrap();
        let enter = MouseEvent {
            kind: MouseKind::Entered,
            location: Point::new(clock.x + 1.0, clock.y + 1.0),
            button: MouseButton::Left,
            flags: 0,
            delta: 0.0,
        };
        app.sender().send(Event::Platform(PlatformEvent::Mouse(enter)));
        app.pump(1.0);
        assert!(app.runtime.world.borrow().animator.is_active());
        app.pump(1.5);
        assert!(view(&app, "clock").style.background.is_visible());
    }
}
