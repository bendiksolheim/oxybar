//! Display and space information from CoreGraphics, AppKit and SkyLight.

use std::ptr;

use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_app_kit::NSScreen;
use objc2_core_graphics::{
    CGDisplayBounds, CGDisplayCopyDisplayMode, CGDisplayMode, CGGetActiveDisplayList, CGMainDisplayID,
};
use objc2_foundation::{MainThreadMarker, NSNumber, NSString};
use oxybar_core::geometry::{Point, Rect};
use oxybar_core::platform::Display;

use crate::sys::*;

const MAX_DISPLAYS: usize = 32;
const DEFAULT_MENU_BAR_HEIGHT: f64 = 24.0;

fn object(dict: &AnyObject, key: &str) -> Option<Retained<AnyObject>> {
    let key = NSString::from_str(key);
    unsafe { msg_send![dict, objectForKey: &*key] }
}

fn int(obj: &AnyObject) -> i64 {
    unsafe { msg_send![obj, longLongValue] }
}

fn items(array: &AnyObject) -> Vec<Retained<AnyObject>> {
    let count: usize = unsafe { msg_send![array, count] };
    (0..count).map(|i| unsafe { msg_send![array, objectAtIndex: i] }).collect()
}

fn string(obj: &AnyObject) -> String {
    let s: &NSString = unsafe { &*(obj as *const AnyObject as *const NSString) };
    s.to_string()
}

/// Spaces per display, in Mission Control order: (display uuid, [(space id, type)], current id).
struct ManagedDisplay {
    uuid: String,
    spaces: Vec<(i64, i64)>,
    current: i64,
}

fn managed_displays(cid: Cid) -> Vec<ManagedDisplay> {
    unsafe {
        let raw = SLSCopyManagedDisplaySpaces(cid);
        if raw.is_null() {
            return Vec::new();
        }
        let array: Retained<AnyObject> = Retained::from_raw(raw as *mut AnyObject).expect("non-null");
        items(&array)
            .iter()
            .map(|d| ManagedDisplay {
                uuid: object(d, "Display Identifier").map(|s| string(&s)).unwrap_or_default(),
                spaces: object(d, "Spaces")
                    .map(|a| {
                        items(&a)
                            .iter()
                            .map(|s| {
                                (object(s, "id64").map_or(0, |n| int(&n)), object(s, "type").map_or(0, |n| int(&n)))
                            })
                            .collect()
                    })
                    .unwrap_or_default(),
                current: object(d, "Current Space").and_then(|c| object(&c, "id64")).map_or(0, |n| int(&n)),
            })
            .collect()
    }
}

fn display_uuid(did: u32) -> String {
    unsafe {
        let uuid = CGDisplayCreateUUIDFromDisplayID(did);
        if uuid.is_null() {
            return String::new();
        }
        let s = CFUUIDCreateString(ptr::null(), uuid);
        CFRelease(uuid);
        let out = string(&*(s as *const AnyObject));
        CFRelease(s.cast());
        out
    }
}

/// Width of the camera housing on each screen, keyed by display id.
fn notch_widths(mtm: MainThreadMarker) -> Vec<(u32, f64)> {
    NSScreen::screens(mtm)
        .iter()
        .filter_map(|screen| {
            let desc = screen.deviceDescription();
            let number = desc.objectForKey(&NSString::from_str("NSScreenNumber"))?;
            let number = number.downcast::<NSNumber>().ok()?;
            // The menu bar's areas on either side of the housing, which are empty without one.
            let (left, right) = (screen.auxiliaryTopLeftArea(), screen.auxiliaryTopRightArea());
            let sides = left.size.width + right.size.width;
            let width = if sides > 0.0 { screen.frame().size.width - sides } else { 0.0 };
            Some((number.unsignedIntValue(), width))
        })
        .collect()
}

pub fn cursor() -> Point {
    unsafe {
        let event = CGEventCreate(ptr::null_mut());
        let p = CGEventGetLocation(event);
        CFRelease(event);
        Point::new(p.x, p.y)
    }
}

pub fn query(cid: Cid, mtm: MainThreadMarker) -> Vec<Display> {
    let mut ids = [0u32; MAX_DISPLAYS];
    let mut count = 0u32;
    unsafe { CGGetActiveDisplayList(MAX_DISPLAYS as u32, ids.as_mut_ptr(), &mut count) };
    let main = CGMainDisplayID();
    let mouse = cursor();
    let mut autohide = 0i32;
    unsafe { SLSGetMenuBarAutohideEnabled(cid, &mut autohide) };
    let managed = managed_displays(cid);
    let all_spaces: Vec<i64> = managed.iter().flat_map(|m| m.spaces.iter().map(|s| s.0)).collect();
    let notches = notch_widths(mtm);

    ids[..count as usize]
        .iter()
        .enumerate()
        .map(|(i, &did)| {
            let b = CGDisplayBounds(did);
            let frame = Rect::new(b.origin.x, b.origin.y, b.size.width, b.size.height);
            let mode = CGDisplayCopyDisplayMode(did);
            let (pw, w) = (CGDisplayMode::pixel_width(mode.as_deref()), CGDisplayMode::width(mode.as_deref()));
            let scale = if w > 0 { pw as f64 / w as f64 } else { 2.0 };
            let uuid = display_uuid(did);
            let m = managed.iter().find(|m| m.uuid == uuid || (m.uuid == "Main" && did == main));
            let current = m.map_or(0, |m| m.current);
            let space = all_spaces.iter().position(|s| *s == current).map_or(0, |p| p as u32 + 1);
            let fullscreen = m
                .and_then(|m| m.spaces.iter().find(|s| s.0 == current))
                .is_some_and(|s| s.1 == i64::from(SPACE_TYPE_FULLSCREEN));
            let mut menu_bar = 0u32;
            unsafe { SLSGetDisplayMenubarHeight(did, &mut menu_bar) };
            Display {
                id: did,
                arrangement: i + 1,
                frame,
                scale,
                notch_width: notches.iter().find(|n| n.0 == did).map_or(0.0, |n| n.1),
                menu_bar_height: if menu_bar > 0 { f64::from(menu_bar) } else { DEFAULT_MENU_BAR_HEIGHT },
                menu_bar_visible: autohide == 0,
                is_main: did == main,
                is_active: frame.contains(mouse),
                space,
                fullscreen,
            }
        })
        .collect()
}
