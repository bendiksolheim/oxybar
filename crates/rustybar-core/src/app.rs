//! The event loop's brain. The platform calls [`App::pump`] whenever it is woken, then sleeps
//! until the returned deadline or the next event.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::time::SystemTime;

use mlua::Function;

use crate::config::stamp;
use crate::event::{Event, EventSender, MouseEvent, MouseKind, PlatformEvent, Waker, modifier_names};
use crate::geometry::Rect;
use crate::ipc::{Request, Response, json_to_value};
use crate::layout::layout;
use crate::lua::Runtime;
use crate::model::Target;
use crate::platform::Platform;
use crate::scene::{WindowScene, build, diff};
use crate::value::Value;
use crate::world::{Effect, log};

/// How often animations advance.
pub const FRAME_INTERVAL: f64 = 1.0 / 60.0;
/// How often the config file is checked for edits.
pub const RELOAD_INTERVAL: f64 = 1.0;
/// Limit on effect rounds per pump, so triggers that trigger each other cannot hang the bar.
const MAX_EFFECT_ROUNDS: usize = 64;

pub struct App<P: Platform> {
    pub platform: P,
    config: Option<PathBuf>,
    stamp: Option<SystemTime>,
    last_check: f64,
    runtime: Runtime,
    scenes: Vec<WindowScene>,
    hovered: Option<String>,
    sender: EventSender,
    rx: Receiver<Event>,
    callbacks: HashMap<u64, Function>,
    next_process: u64,
    shell: String,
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
            stamp: None,
            last_check: 0.0,
            runtime: Runtime::new(None).expect("creating an empty Lua runtime"),
            scenes: Vec::new(),
            hovered: None,
            sender: EventSender::new(tx, waker),
            rx,
            callbacks: HashMap::new(),
            next_process: 1,
            shell: "/bin/sh".to_owned(),
            displays_dirty: true,
            reload_requested: false,
            quit: false,
        }
    }

    /// A handle other threads (IPC, processes, the platform) use to post events.
    pub fn sender(&self) -> EventSender {
        self.sender.clone()
    }

    pub fn set_shell(&mut self, shell: &str) {
        self.shell = shell.to_owned();
    }

    pub fn should_quit(&self) -> bool {
        self.quit
    }

    /// Loads the config and draws the first frame.
    pub fn start(&mut self, now: f64) -> Option<f64> {
        self.last_check = now;
        self.refresh_displays();
        if let Err(e) = self.reload(now) {
            log(&e);
        }
        self.pump(now)
    }

    /// Replaces the Lua runtime with a fresh one running the config file. On error the old one stays.
    pub fn reload(&mut self, now: f64) -> Result<(), String> {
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
        self.callbacks.clear();
        self.hovered = None;
        self.displays_dirty = true;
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
        for func in due {
            self.runtime.call(&func, ());
        }
        self.process_effects();
        if std::mem::take(&mut self.reload_requested) {
            self.reload_and_log(now);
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
            self.reload_and_log(now);
        }
    }

    fn reload_and_log(&mut self, now: f64) {
        match self.reload(now) {
            Ok(()) => log("config reloaded"),
            Err(e) => log(&e),
        }
    }

    fn handle(&mut self, event: Event, now: f64) {
        match event {
            Event::Ipc { request, reply } => {
                let response = self.request(request, now);
                let _ = reply.send(response);
            }
            Event::ProcessDone { id, status, stdout } => {
                if let Some(func) = self.callbacks.remove(&id) {
                    self.runtime.call(&func, (stdout, status));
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
        let one = |key: &'static str, value: Value| move |_: Option<&str>| vec![(key.to_owned(), value.clone())];
        match event {
            E::DisplaysChanged => rt.dispatch("display_change", None, &none),
            E::SpaceChanged => self.dispatch_space_change(),
            E::MenuBarChanged => {}
            E::FrontAppSwitched(app) => rt.dispatch("front_app_switched", None, &one("app", Value::Str(app))),
            E::SystemWillSleep => rt.dispatch("system_will_sleep", None, &none),
            E::SystemWoke => rt.dispatch("system_woke", None, &none),
            E::Notification(name) => {
                let event = rt.world.borrow().event_for_notification(&name);
                if let Some(event) = event {
                    rt.dispatch(&event, None, &one("notification", Value::Str(name)));
                }
            }
            E::VolumeChanged(v) => rt.dispatch("volume_change", None, &one("volume", Value::Number(v))),
            E::PowerSourceChanged(s) => rt.dispatch("power_source_change", None, &one("source", Value::Str(s))),
            E::WifiChanged(ssid) => rt.dispatch("wifi_change", None, &one("ssid", Value::Str(ssid))),
            E::Mouse(m) => self.mouse(&m),
        }
    }

    fn refresh_displays(&mut self) {
        self.runtime.world.borrow_mut().displays = self.platform.displays();
        self.displays_dirty = true;
    }

    /// Space items (`space = N`) get `selected`; everyone gets the active display's `space`.
    fn dispatch_space_change(&self) {
        let w = self.runtime.world.borrow();
        let active = w.displays.iter().find(|d| d.is_active).map_or(0, |d| d.space);
        let shown: Vec<u32> = w.displays.iter().map(|d| d.space).collect();
        let spaces: BTreeMap<String, f64> = w.model.items.iter().map(|i| (i.name.clone(), i.style.space)).collect();
        drop(w);
        self.runtime.dispatch("space_change", None, &|item| {
            let mut env = vec![("space".to_owned(), Value::Number(f64::from(active)))];
            if let Some(space) = item.and_then(|i| spaces.get(i)).filter(|s| **s > 0.0) {
                env.push(("selected".to_owned(), Value::Bool(shown.contains(&(*space as u32)))));
            }
            env
        });
    }

    /// The top-most item under a global point.
    fn hit(&self, p: crate::geometry::Point) -> Option<(String, Rect)> {
        self.scenes
            .iter()
            .rev()
            .filter(|s| s.props.visible)
            .flat_map(|s| s.hits.iter())
            .find(|(_, r)| r.contains(p))
            .cloned()
    }

    fn mouse(&mut self, m: &MouseEvent) {
        let hit = self.hit(m.location);
        let rt = &self.runtime;
        match m.kind {
            MouseKind::Clicked | MouseKind::Scrolled => {
                let Some((name, rect)) = hit else { return };
                let event = if m.kind == MouseKind::Clicked { "mouse.clicked" } else { "mouse.scrolled" };
                rt.dispatch(event, Some(&name), &|_| {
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
                let now = hit.map(|h| h.0);
                if now != self.hovered {
                    if let Some(old) = &self.hovered {
                        rt.dispatch("mouse.exited", Some(old), &|_| Vec::new());
                    }
                    if let Some(new) = &now {
                        rt.dispatch("mouse.entered", Some(new), &|_| Vec::new());
                    }
                    self.hovered = now;
                }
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
                    Effect::Exec { cmd, callback } => {
                        let id = self.next_process;
                        self.next_process += 1;
                        if let Some(f) = callback {
                            self.callbacks.insert(id, f);
                        }
                        crate::process::spawn(&self.shell, id, &cmd, self.sender.clone());
                    }
                    Effect::Trigger { event, env } => self.runtime.dispatch(&event, None, &|_| env.clone()),
                    Effect::Reload => self.reload_requested = true,
                }
            }
        }
        log("too many chained triggers; dropping the rest");
        self.runtime.world.borrow_mut().effects.clear();
    }

    fn request(&mut self, request: Request, now: f64) -> Response {
        match request {
            Request::Trigger { event, env } => {
                let env: Result<Vec<(String, Value)>, String> =
                    env.iter().map(|(k, v)| json_to_value(k, v).map(|v| (k.clone(), v))).collect();
                match env {
                    Ok(env) => {
                        self.runtime.world.borrow_mut().effects.push(Effect::Trigger { event, env });
                        Response::ok(None)
                    }
                    Err(e) => Response::error(e),
                }
            }
            Request::Set { item, props } => {
                let target = match item.as_str() {
                    "bar" => Target::Bar,
                    "default" => Target::Default,
                    _ => Target::Item(item),
                };
                let mut w = self.runtime.world.borrow_mut();
                for (path, json) in &props {
                    let result = json_to_value(path, json)
                        .and_then(|v| w.set_prop(&target, path, &v).map_err(|e| e.to_string()));
                    if let Err(e) = result {
                        return Response::error(e);
                    }
                }
                Response::ok(None)
            }
            Request::Query { what } => self.query(what.as_deref()),
            Request::Reload => match self.reload(now) {
                Ok(()) => Response::ok(None),
                Err(e) => Response::error(e),
            },
            Request::Exit => {
                self.quit = true;
                Response::ok(None)
            }
        }
    }

    fn query(&self, what: Option<&str>) -> Response {
        let w = self.runtime.world.borrow();
        let data = match what.unwrap_or("bar") {
            "bar" => serde_json::json!(w.model.bar),
            "default" => serde_json::json!(w.model.defaults),
            "items" => serde_json::json!(w.model.items.iter().map(|i| &i.name).collect::<Vec<_>>()),
            "displays" => serde_json::json!(w.displays),
            "events" => serde_json::json!(w.custom_events),
            name => match w.model.item(name) {
                Some(item) => serde_json::json!(item),
                None => return Response::error(format!("no item named '{name}'")),
            },
        };
        Response::ok(Some(data))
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
    use crate::event::MouseButton;
    use crate::geometry::Point;
    use crate::platform::{LayerChange, WindowChange};
    use crate::testutil::FakePlatform;
    use std::path::Path;
    use std::time::{Duration, Instant};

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
        format!("rustybar.bar {{ left = {{ rustybar.widget {{ name = '{name}' }} }} }}")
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
            for _, k in ipairs({ "item", "app", "space", "selected", "volume", "source", "ssid", "notification", "button", "modifiers", "x", "delta" }) do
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
            r#"rustybar.bar { right = { rustybar.widget { name = "clock", label = { string = "12:00" } } } }"#,
        );
        assert_eq!(f.app.start(10.0), Some(11.0));
        assert_eq!(layer_keys(&f.app.platform.take()), ["bar", "item:clock"]);
        f.app.pump(10.5);
        assert!(f.app.platform.take().is_empty());
        let r = ipc(
            &mut f.app,
            Request::Set {
                item: "clock".into(),
                props: BTreeMap::from([("label.string".into(), serde_json::json!("12:01"))]),
            },
        );
        assert_eq!(r, Response::ok(None));
        assert_eq!(layer_keys(&f.app.platform.take()), ["item:clock"]);
    }

    #[test]
    fn timers_and_processes() {
        let mut f = fixture(
            "timers",
            r#"
            seen = {}
            rustybar.every(1, function() table.insert(seen, "tick") end)
            rustybar.exec("echo out; exit 2", function(out, status) table.insert(seen, out .. status) end)
            rustybar.exec("true")
            "#,
        );
        f.app.start(0.0);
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
        assert_eq!(ipc(&mut f.app, Request::Reload), Response::ok(None));
        std::fs::remove_file(&path).unwrap();
        assert!(f.app.reload(0.0).unwrap_err().starts_with("cannot read"));
    }

    #[test]
    fn lua_can_request_a_reload() {
        let config = "rustybar.reload()\nrustybar.subscribe('again', function() rustybar.reload() end)";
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
            &format!("{RECORDER}\n{}\nrustybar.add_event('custom')\nrustybar.subscribe('custom', record)", bar("a")),
        );
        f.app.start(0.0);
        let trig = |env: serde_json::Value| Request::Trigger {
            event: "custom".into(),
            env: serde_json::from_value(env).unwrap(),
        };
        assert_eq!(ipc(&mut f.app, trig(serde_json::json!({"app": "x"}))), Response::ok(None));
        assert_eq!(seen(&f.app), ["custom app=x"]);
        assert!(!ipc(&mut f.app, trig(serde_json::json!({"app": [1]}))).ok);

        let set = |item: &str, k: &str, v: serde_json::Value| Request::Set {
            item: item.into(),
            props: BTreeMap::from([(k.into(), v)]),
        };
        assert!(ipc(&mut f.app, set("bar", "height", serde_json::json!(40))).ok);
        assert!(ipc(&mut f.app, set("default", "width", serde_json::json!(4))).ok);
        assert_eq!(ipc(&mut f.app, set("a", "nope", serde_json::json!(1))).error.unwrap(), "unknown property 'nope'");
        assert!(!ipc(&mut f.app, set("a", "width", serde_json::json!({}))).ok);

        let query = |what: Option<&str>| Request::Query { what: what.map(Into::into) };
        assert_eq!(ipc(&mut f.app, query(None)).data.unwrap()["height"], 40.0);
        assert_eq!(ipc(&mut f.app, query(Some("default"))).data.unwrap()["width"], 4.0);
        assert_eq!(ipc(&mut f.app, query(Some("items"))).data.unwrap(), serde_json::json!(["a"]));
        assert_eq!(ipc(&mut f.app, query(Some("displays"))).data.unwrap()[0]["id"], 1);
        assert_eq!(ipc(&mut f.app, query(Some("events"))).data.unwrap(), serde_json::json!({"custom": null}));
        assert_eq!(ipc(&mut f.app, query(Some("a"))).data.unwrap()["name"], "a");
        assert_eq!(ipc(&mut f.app, query(Some("zz"))).error.unwrap(), "no item named 'zz'");

        assert_eq!(ipc(&mut f.app, Request::Exit), Response::ok(None));
        assert!(f.app.should_quit());
    }

    #[test]
    fn platform_events_reach_subscribers() {
        let config = format!(
            "{RECORDER}
            local function w(name, space)
                return rustybar.widget {{ name = name, space = space, on = {{ space_change = function(_, env) record(env) end }} }}
            end
            rustybar.bar {{ left = {{ w('s1', 1), w('s2', 2), w('plain') }} }}
            rustybar.add_event('theme', 'AppleThemeChanged')
            rustybar.subscribe({{ 'display_change', 'front_app_switched', 'system_will_sleep', 'system_woke',
                'volume_change', 'power_source_change', 'wifi_change', 'theme' }}, record)"
        );
        let mut f = fixture("platform", &config);
        f.app.start(0.0);
        for e in [
            PlatformEvent::SpaceChanged,
            PlatformEvent::DisplaysChanged,
            PlatformEvent::MenuBarChanged,
            PlatformEvent::FrontAppSwitched("Safari".into()),
            PlatformEvent::SystemWillSleep,
            PlatformEvent::SystemWoke,
            PlatformEvent::Notification("AppleThemeChanged".into()),
            PlatformEvent::Notification("Unrelated".into()),
            PlatformEvent::VolumeChanged(50.0),
            PlatformEvent::PowerSourceChanged("AC".into()),
            PlatformEvent::WifiChanged("home".into()),
        ] {
            platform(&mut f.app, e);
        }
        assert_eq!(
            seen(&f.app),
            [
                "space_change item=s1 space=1 selected=true",
                "space_change item=s2 space=1 selected=false",
                "space_change item=plain space=1",
                "display_change",
                "front_app_switched app=Safari",
                "system_will_sleep",
                "system_woke",
                "theme notification=AppleThemeChanged",
                "volume_change volume=50",
                "power_source_change source=AC",
                "wifi_change ssid=home",
            ]
        );
    }

    #[test]
    fn space_change_without_an_active_display() {
        let mut f = fixture("nodisplay", &format!("{RECORDER}\nrustybar.subscribe('space_change', record)"));
        f.app.platform.displays[0].is_active = false;
        f.app.start(0.0);
        platform(&mut f.app, PlatformEvent::SpaceChanged);
        assert_eq!(seen(&f.app), ["space_change space=0"]);
    }

    #[test]
    fn mouse_events_hit_items() {
        let config = format!(
            "{RECORDER}
            local function rec(_, env) record(env) end
            local function w(name)
                return rustybar.widget {{ name = name, width = 50, on = {{
                    ['mouse.entered'] = rec, ['mouse.exited'] = rec, ['mouse.scrolled'] = rec, ['mouse.clicked'] = rec,
                }} }}
            end
            rustybar.bar {{ height = 30, left = {{ w('a'), w('b'), rustybar.widget {{ name = 'hidden', width = 50 }} }} }}"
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
                "mouse.clicked item=a button=right modifiers=cmd x=10 delta=2",
                "mouse.scrolled item=b button=right modifiers=cmd x=10 delta=2",
                "mouse.entered item=a",
                "mouse.exited item=a",
                "mouse.entered item=b",
                "mouse.exited item=b",
            ]
        );
        // Hidden bars receive no clicks.
        let r = ipc(
            &mut f.app,
            Request::Set { item: "bar".into(), props: BTreeMap::from([("hidden".into(), serde_json::json!(true))]) },
        );
        assert!(r.ok);
        platform(&mut f.app, mouse(MouseKind::Clicked, 10.0));
        assert_eq!(seen(&f.app).len(), 6);
    }

    #[test]
    fn animations_request_frames() {
        let mut f = fixture("anim", r#"rustybar.bar { left = { rustybar.widget { name = "a", width = 0 } } }"#);
        f.app.start(0.0);
        let r = ipc(&mut f.app, Request::Trigger { event: "go".into(), env: BTreeMap::new() });
        assert!(r.ok);
        f.app
            .runtime
            .exec(r#"rustybar.animate({ duration = 1, curve = "linear" }, function() rustybar.set("a", { width = 100 }) end)"#, "t")
            .unwrap();
        assert_eq!(f.app.pump(0.5), Some(0.5 + FRAME_INTERVAL));
        assert_eq!(
            f.app.runtime.world.borrow_mut().model.get(&Target::Item("a".into()), "width").unwrap(),
            Value::from(50.0)
        );
        assert_eq!(f.app.pump(1.0), Some(2.0));
    }

    #[test]
    fn runaway_triggers_are_cut_off() {
        let mut f = fixture("loop", r#"rustybar.subscribe("ping", function() rustybar.trigger("ping") end)"#);
        f.app.start(0.0);
        assert!(ipc(&mut f.app, Request::Trigger { event: "ping".into(), env: BTreeMap::new() }).ok);
        assert!(f.app.runtime.world.borrow().effects.is_empty());
    }

    #[test]
    fn custom_shell() {
        let mut f = fixture(
            "shell",
            r#"seen = {}; rustybar.exec("x", function(out, status) table.insert(seen, tostring(status)) end)"#,
        );
        f.app.set_shell("/nonexistent/sh");
        f.app.start(0.0);
        let deadline = Instant::now() + Duration::from_secs(5);
        while seen(&f.app).is_empty() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
            f.app.pump(0.1);
        }
        assert_eq!(seen(&f.app), ["-1"]);
        let _ = Path::new("");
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
        assert!(app.reload(0.0).is_ok());
        app.start(0.0);
        let names: Vec<String> = app.runtime.world.borrow().model.items.iter().map(|i| i.name.clone()).collect();
        // Right-hand items are placed right to left, so `clock` (rightmost) comes before `battery`.
        let expected =
            ["group.1", "apple", "space.1", "space.2", "space.3", "space.4", "space.5", "front_app", "clock"];
        assert_eq!(names[..9], expected);
        assert_eq!(names[9], "battery");
        let send = |app: &mut App<FakePlatform>, e: PlatformEvent| {
            app.sender().send(Event::Platform(e));
            app.pump(1.0);
        };
        send(&mut app, PlatformEvent::FrontAppSwitched("Finder".into()));
        send(&mut app, PlatformEvent::SpaceChanged);
        // Hovering the clock fades its background in.
        let clock = app.scenes[0].hits.iter().find(|(n, _)| n == "clock").map(|h| h.1).unwrap();
        let enter = MouseEvent {
            kind: MouseKind::Entered,
            location: Point::new(clock.x + 1.0, clock.y + 1.0),
            button: MouseButton::Left,
            flags: 0,
            delta: 0.0,
        };
        send(&mut app, PlatformEvent::Mouse(enter));
        assert!(app.runtime.world.borrow().animator.is_active());
        let w = app.runtime.world.borrow();
        assert_eq!(w.model.item("front_app").unwrap().style.label.string, "Finder");
        assert!(w.model.item("clock").unwrap().style.background.drawing);
        drop(w);
        let parse: (Option<i64>, bool) = app
            .runtime
            .lua
            .load(r#"return require("plugins.battery").parse("Now drawing from 'AC Power'\n -InternalBattery-0 (id=1) 87%; charging")"#)
            .eval()
            .unwrap();
        assert_eq!(parse, (Some(87), true));
    }
}
