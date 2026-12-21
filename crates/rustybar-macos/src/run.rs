//! The daemon's main loop: a Carbon event loop with one run loop source (woken by other threads)
//! and one timer (the core's next deadline), both of which call [`App::pump`].

use std::cell::RefCell;
use std::ffi::c_void;
use std::path::PathBuf;
use std::ptr;
use std::sync::Arc;

use objc2_core_foundation::{
    CFAbsoluteTimeGetCurrent, CFRetained, CFRunLoop, CFRunLoopSource, CFRunLoopSourceContext, CFRunLoopTimer,
    kCFRunLoopCommonModes,
};
use objc2_foundation::MainThreadMarker;
use rustybar_core::app::App;
use rustybar_core::config::socket_path;
use rustybar_core::ipc;

use crate::platform::MacPlatform;
use crate::sys::*;

/// Far enough in the future to mean "never", but still a valid fire date.
const IDLE: f64 = 60.0 * 60.0 * 24.0 * 365.0;

thread_local! {
    static APP: RefCell<Option<App<MacPlatform>>> = const { RefCell::new(None) };
    static TIMER: RefCell<Option<CFRetained<CFRunLoopTimer>>> = const { RefCell::new(None) };
}

fn pump() {
    let now = CFAbsoluteTimeGetCurrent();
    APP.with(|cell| {
        // A nested call (should not happen) is skipped; the outer pump picks up the work.
        let Ok(mut guard) = cell.try_borrow_mut() else { return };
        let Some(app) = guard.as_mut() else { return };
        let next = app.pump(now).unwrap_or(now + IDLE);
        TIMER.with(|t| {
            if let Some(timer) = t.borrow().as_ref() {
                timer.set_next_fire_date(next);
            }
        });
        if app.should_quit() {
            app.platform.close_all();
            unsafe { QuitApplicationEventLoop() };
        }
    });
}

unsafe extern "C-unwind" fn on_source(_info: *mut c_void) {
    pump();
}

unsafe extern "C-unwind" fn on_timer(_timer: *mut CFRunLoopTimer, _info: *mut c_void) {
    pump();
}

/// Raw pointers to the run loop and its source, which CoreFoundation allows other threads to signal.
struct Wake {
    source: usize,
    run_loop: usize,
}

impl Wake {
    fn wake(&self) {
        unsafe {
            (*(self.source as *const CFRunLoopSource)).signal();
            (*(self.run_loop as *const CFRunLoop)).wake_up();
        }
    }
}

pub fn run(name: &str, config: Option<PathBuf>) -> Result<(), String> {
    let mtm = MainThreadMarker::new().ok_or("rustybar must run on the main thread")?;
    let env = |k: &str| std::env::var(k).ok();
    let socket = socket_path(name, &env);
    let listener = ipc::bind(&socket).map_err(|e| e.to_string())?;

    let platform = MacPlatform::new(mtm)?;
    unsafe { SLSWindowManagementBridgeSetDelegate(ptr::null_mut()) };

    let run_loop = CFRunLoop::main().ok_or("no main run loop")?;
    let mut context = CFRunLoopSourceContext {
        version: 0,
        info: ptr::null_mut(),
        retain: None,
        release: None,
        copyDescription: None,
        equal: None,
        hash: None,
        schedule: None,
        cancel: None,
        perform: Some(on_source),
    };
    let source = unsafe { CFRunLoopSource::new(None, 0, &mut context) }.ok_or("cannot create run loop source")?;
    run_loop.add_source(Some(&source), unsafe { kCFRunLoopCommonModes });
    let timer = unsafe {
        CFRunLoopTimer::new(None, CFAbsoluteTimeGetCurrent() + IDLE, IDLE, 0, 0, Some(on_timer), ptr::null_mut())
    }
    .ok_or("cannot create timer")?;
    run_loop.add_timer(Some(&timer), unsafe { kCFRunLoopCommonModes });
    TIMER.with(|t| *t.borrow_mut() = Some(timer));

    let wake = Wake {
        source: CFRetained::as_ptr(&source).as_ptr() as usize,
        run_loop: CFRetained::as_ptr(&run_loop).as_ptr() as usize,
    };
    let mut app = App::new(platform, config, Arc::new(move || wake.wake()));
    ipc::serve(listener, app.sender());
    crate::events::install(app.sender());

    let first = app.start(CFAbsoluteTimeGetCurrent());
    APP.with(|cell| *cell.borrow_mut() = Some(app));
    if let Some(next) = first {
        TIMER.with(|t| t.borrow().as_ref().map(|timer| timer.set_next_fire_date(next)));
    }

    unsafe { RunApplicationEventLoop() };

    let _ = std::fs::remove_file(&socket);
    // Keep the source and run loop alive until the loop has stopped.
    drop(source);
    drop(run_loop);
    Ok(())
}
