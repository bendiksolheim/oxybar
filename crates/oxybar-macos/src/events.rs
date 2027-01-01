//! Event sources: Carbon mouse events, workspace and distributed notifications, display changes.
//! Each source only converts the OS event into a [`PlatformEvent`] and posts it.
#![allow(non_upper_case_globals)] // Carbon constant names are used as patterns.

use std::ffi::c_void;
use std::ptr::{self, NonNull};
use std::sync::OnceLock;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_app_kit::{
    NSRunningApplication, NSWorkspace, NSWorkspaceActiveSpaceDidChangeNotification, NSWorkspaceApplicationKey,
    NSWorkspaceDidActivateApplicationNotification, NSWorkspaceDidWakeNotification, NSWorkspaceWillSleepNotification,
};
use objc2_core_foundation::{CFRetained, CFRunLoop, kCFRunLoopCommonModes};
use objc2_core_graphics::{CGDisplayChangeSummaryFlags, CGDisplayRegisterReconfigurationCallback};
use objc2_foundation::{
    NSDistributedNotificationCenter, NSNotification, NSNotificationCenter, NSOperationQueue, NSString,
};
use oxybar_core::event::{Event, EventSender, MouseButton, MouseEvent, MouseKind, PlatformEvent};
use oxybar_core::geometry::Point;

use crate::sys::*;

static SENDER: OnceLock<EventSender> = OnceLock::new();

const MENU_BAR_HIDING_CHANGED: &str = "AppleInterfaceMenuBarHidingChangedNotification";

fn post(event: PlatformEvent) {
    if let Some(sender) = SENDER.get() {
        sender.send(Event::Platform(event));
    }
}

unsafe extern "C" fn on_mouse(_call: EventHandlerCallRef, event: EventRef, _user: *mut c_void) -> OSStatus {
    unsafe {
        let kind = match GetEventKind(event) {
            kEventMouseUp => MouseKind::Clicked,
            kEventMouseEntered => MouseKind::Entered,
            kEventMouseExited => MouseKind::Exited,
            kEventMouseWheelMoved | kEventMouseScroll => MouseKind::Scrolled,
            _ => return -9874, // eventNotHandledErr
        };
        let cg = CopyEventCGEvent(event);
        if cg.is_null() {
            return -9874;
        }
        let location = CGEventGetLocation(cg);
        let button = match CGEventGetIntegerValueField(cg, kCGMouseEventButtonNumber) {
            0 => MouseButton::Left,
            1 => MouseButton::Right,
            _ => MouseButton::Other,
        };
        let flags = CGEventGetFlags(cg);
        let delta = CGEventGetIntegerValueField(cg, kCGScrollWheelEventDeltaAxis1) as f64;
        CFRelease(cg);
        post(PlatformEvent::Mouse(MouseEvent {
            kind,
            location: Point::new(location.x, location.y),
            button,
            flags,
            delta,
        }));
    }
    -9874
}

unsafe extern "C-unwind" fn on_display_change(_did: u32, flags: CGDisplayChangeSummaryFlags, _user: *mut c_void) {
    // Ignore the "about to change" callback; wait for the change itself.
    if flags.0 & CGDisplayChangeSummaryFlags::BeginConfigurationFlag.0 == 0 {
        post(PlatformEvent::DisplaysChanged);
    }
}

unsafe extern "C-unwind" fn on_power_change(_user: *mut c_void) {
    post(PlatformEvent::PowerChanged);
}

/// CoreAudio calls this on a thread of its own.
pub unsafe extern "C-unwind" fn on_volume_change(
    _object: AudioObjectID,
    _count: u32,
    _addresses: *const AudioObjectPropertyAddress,
    _user: *mut c_void,
) -> OSStatus {
    post(PlatformEvent::VolumeChanged);
    0
}

/// CoreAudio calls this on a thread of its own.
pub unsafe extern "C-unwind" fn on_audio_apps_change(
    _object: AudioObjectID,
    _count: u32,
    _addresses: *const AudioObjectPropertyAddress,
    _user: *mut c_void,
) -> OSStatus {
    post(PlatformEvent::AudioAppsChanged);
    0
}

fn observe(center: &NSNotificationCenter, name: Option<&NSString>, f: impl Fn(&NSNotification) + 'static) {
    let block = RcBlock::new(move |n: NonNull<NSNotification>| f(unsafe { n.as_ref() }));
    let token = unsafe {
        center.addObserverForName_object_queue_usingBlock(name, None, Some(&NSOperationQueue::mainQueue()), &block)
    };
    // Observers live as long as the process.
    std::mem::forget(token);
}

fn front_app_name(n: &NSNotification) -> Option<String> {
    let info = n.userInfo()?;
    let app: Retained<AnyObject> = info.objectForKey(unsafe { NSWorkspaceApplicationKey })?;
    let app = app.downcast::<NSRunningApplication>().ok()?;
    app.localizedName().map(|s| s.to_string())
}

/// Installs every event source. Must be called once, on the main thread.
pub fn install(sender: EventSender) {
    let _ = SENDER.set(sender);
    unsafe {
        let types = [kEventMouseUp, kEventMouseEntered, kEventMouseExited, kEventMouseWheelMoved, kEventMouseScroll]
            .map(|event_kind| EventTypeSpec { event_class: kEventClassMouse, event_kind });
        let mut handler: EventHandlerRef = ptr::null_mut();
        InstallEventHandler(
            GetEventDispatcherTarget(),
            on_mouse,
            types.len() as u32,
            types.as_ptr(),
            ptr::null_mut(),
            &mut handler,
        );
        CGDisplayRegisterReconfigurationCallback(Some(on_display_change), ptr::null_mut());
        // The run loop retains the source, which lives as long as the process.
        if let (Some(run_loop), Some(source)) =
            (CFRunLoop::main(), IOPSNotificationCreateRunLoopSource(on_power_change, ptr::null_mut()))
        {
            run_loop.add_source(Some(&CFRetained::from_raw(source)), kCFRunLoopCommonModes);
        }
    }

    crate::volume::listen();
    crate::audio_apps::listen();

    let workspace = NSWorkspace::sharedWorkspace().notificationCenter();
    unsafe {
        observe(&workspace, Some(NSWorkspaceActiveSpaceDidChangeNotification), |_| post(PlatformEvent::SpaceChanged));
        observe(&workspace, Some(NSWorkspaceWillSleepNotification), |_| post(PlatformEvent::SystemWillSleep));
        observe(&workspace, Some(NSWorkspaceDidWakeNotification), |_| post(PlatformEvent::SystemWoke));
        observe(&workspace, Some(NSWorkspaceDidActivateApplicationNotification), |n| {
            if let Some(name) = front_app_name(n) {
                post(PlatformEvent::FrontAppChanged(name));
            }
        });
    }

    let distributed = NSDistributedNotificationCenter::defaultCenter();
    observe(&distributed, None, |n| {
        let name = n.name().to_string();
        if name == MENU_BAR_HIDING_CHANGED {
            post(PlatformEvent::MenuBarChanged);
        }
        post(PlatformEvent::Notification(name));
    });
}
