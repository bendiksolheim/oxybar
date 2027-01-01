//! Raw declarations for the private SkyLight / CoreGraphics-server and Carbon APIs.
//!
//! Signatures follow SketchyBar's `misc/extern.h`. Everything here is `unsafe` and
//! undocumented by Apple; keep wrappers thin and put logic in `oxybar-core`.
#![allow(non_snake_case, non_upper_case_globals, dead_code)]

use std::ffi::c_void;
use std::ptr::NonNull;

use objc2::runtime::AnyObject;
use objc2_core_foundation::{CFArray, CFDictionary, CFRunLoopSource, CFType, CGPoint, CGRect};
use objc2_core_graphics::{CGColorSpace, CGContext};
use objc2_foundation::{NSArray, NSDictionary, NSString};

pub type Cid = i32;
pub type Wid = u32;
pub type CGError = i32;
/// An opaque `CGSRegionRef` / `CFTypeRef`.
pub type RegionRef = *const CFType;
pub type TransactionRef = *const CFType;

pub const kCGSExposeFadeTagBit: u64 = 1 << 1;
pub const kCGSPreventsActivationTagBit: u64 = 1 << 16;
pub const kCGBackingStoreBuffered: i32 = 2;
/// Undocumented window creation options used by SketchyBar.
pub const WINDOW_OPTIONS: i32 = 13 | (1 << 18);
pub const TAG_SIZE: i32 = 64;
pub const W_ABOVE: i32 = 1;
pub const W_OUT: i32 = 0;
pub const W_BELOW: i32 = -1;
/// `SLSSpaceGetType` value for a fullscreen space.
pub const SPACE_TYPE_FULLSCREEN: i32 = 4;
/// `CGEventField` holding the id of the window under the event.
pub const CG_EVENT_FIELD_WINDOW_ID: u32 = 0x33;

#[link(name = "SkyLight", kind = "framework")]
unsafe extern "C" {
    pub fn SLSMainConnectionID() -> Cid;
    pub fn SLSNewWindowWithOpaqueShapeAndContext(
        cid: Cid,
        r#type: i32,
        region: RegionRef,
        opaque_shape: RegionRef,
        options: i32,
        tags: *mut u64,
        x: f32,
        y: f32,
        tag_size: i32,
        wid: *mut Wid,
        context: *mut c_void,
    ) -> CGError;
    pub fn SLSReleaseWindow(cid: Cid, wid: Wid) -> CGError;
    pub fn SLSSetWindowTags(cid: Cid, wid: Wid, tags: *mut u64, tag_size: i32) -> CGError;
    pub fn SLSSetWindowResolution(cid: Cid, wid: Wid, res: f64) -> CGError;
    pub fn SLSSetWindowOpacity(cid: Cid, wid: Wid, is_opaque: bool) -> CGError;
    pub fn SLSSetWindowBackgroundBlurRadius(cid: Cid, wid: Wid, radius: u32) -> CGError;
    pub fn SLSWindowSetShadowProperties(wid: Wid, options: *const CFDictionary) -> CGError;
    pub fn SLSSetWindowLevel(cid: Cid, wid: Wid, level: i32) -> CGError;
    pub fn SLSSetWindowAlpha(cid: Cid, wid: Wid, alpha: f32) -> CGError;
    pub fn SLSOrderWindow(cid: Cid, wid: Wid, mode: i32, relative_to: Wid) -> CGError;
    pub fn SLSMoveWindow(cid: Cid, wid: Wid, point: *const CGPoint) -> CGError;
    pub fn SLSSetWindowShape(cid: Cid, wid: Wid, x: f32, y: f32, shape: RegionRef) -> CGError;
    /// The caller owns the returned context, which draws in the window's own backing store.
    pub fn SLWindowContextCreate(cid: Cid, wid: Wid, options: *const CFDictionary) -> *mut CGContext;
    pub fn SLSAddTrackingRect(cid: Cid, wid: Wid, rect: CGRect) -> CGError;
    pub fn SLSRemoveAllTrackingAreas(cid: Cid, wid: Wid) -> CGError;
    pub fn SLSWindowManagementBridgeSetDelegate(delegate: *mut c_void) -> CGError;

    pub fn SLSAddSurface(cid: Cid, wid: Wid, sid: *mut u32) -> CGError;
    pub fn SLSRemoveSurface(cid: Cid, wid: Wid, sid: u32) -> CGError;
    pub fn SLSBindSurface(cid: Cid, wid: Wid, sid: u32, a: i32, b: i32, context_id: u32) -> CGError;
    pub fn SLSSetSurfaceBounds(cid: Cid, wid: Wid, sid: u32, bounds: CGRect) -> CGError;
    pub fn SLSSetSurfaceResolution(cid: Cid, wid: Wid, sid: u32, scale: f64) -> CGError;
    pub fn SLSSetSurfaceOpacity(cid: Cid, wid: Wid, sid: u32, opaque: bool) -> CGError;
    pub fn SLSSetSurfaceColorSpace(cid: Cid, wid: Wid, sid: u32, space: *const CGColorSpace) -> CGError;
    pub fn SLSOrderSurface(cid: Cid, wid: Wid, sid: u32, mode: i32, other: u32) -> CGError;
    pub fn SLSFlushSurface(cid: Cid, wid: Wid, sid: u32, param: i32) -> CGError;

    pub fn SLSTransactionCreate(cid: Cid) -> TransactionRef;
    pub fn SLSTransactionCommit(t: TransactionRef, synchronous: i32) -> CGError;
    pub fn SLSTransactionMoveWindowWithGroup(t: TransactionRef, wid: Wid, point: CGPoint) -> CGError;
    pub fn SLSTransactionOrderWindow(t: TransactionRef, wid: Wid, mode: i32, relative_to: Wid) -> CGError;
    pub fn SLSTransactionSetWindowLevel(t: TransactionRef, wid: Wid, level: i32) -> CGError;
    pub fn SLSTransactionSetWindowShape(t: TransactionRef, wid: Wid, x: f32, y: f32, shape: RegionRef) -> CGError;

    pub fn SLSSpaceCreate(cid: Cid, one: i32, zero: i32) -> u64;
    pub fn SLSSpaceSetAbsoluteLevel(cid: Cid, sid: u64, level: i32) -> CGError;
    /// Returns nothing useful (the proof of concept saw garbage), so it is declared as void.
    pub fn SLSShowSpaces(cid: Cid, spaces: *const CFArray);
    pub fn SLSSpaceAddWindowsAndRemoveFromSpaces(cid: Cid, sid: u64, windows: *const CFArray, seven: i32);
    pub fn SLSSpaceGetType(cid: Cid, sid: u64) -> i32;
    pub fn SLSManagedDisplayGetCurrentSpace(cid: Cid, uuid: *const CFType) -> u64;
    pub fn SLSCopyManagedDisplaySpaces(cid: Cid) -> *const CFArray;
    pub fn SLSGetMenuBarAutohideEnabled(cid: Cid, enabled: *mut i32) -> CGError;
    pub fn SLSGetDisplayMenubarHeight(did: u32, height: *mut u32) -> CGError;
    pub fn SLSRegisterNotifyProc(handler: *const c_void, event: u32, context: *mut c_void) -> CGError;

    pub fn CGSNewRegionWithRect(rect: *const CGRect, region: *mut RegionRef) -> CGError;
    pub fn CGRegionCreateEmptyRegion() -> RegionRef;
}

pub type EventRef = *mut c_void;
pub type EventHandlerCallRef = *mut c_void;
pub type EventTargetRef = *mut c_void;
pub type EventHandlerRef = *mut c_void;
pub type OSStatus = i32;
pub type EventHandlerProc =
    unsafe extern "C" fn(call: EventHandlerCallRef, event: EventRef, user: *mut c_void) -> OSStatus;

#[repr(C)]
pub struct EventTypeSpec {
    pub event_class: u32,
    pub event_kind: u32,
}

pub const kEventClassMouse: u32 = u32::from_be_bytes(*b"mous");
pub const kEventMouseDown: u32 = 1;
pub const kEventMouseUp: u32 = 2;
pub const kEventMouseMoved: u32 = 5;
pub const kEventMouseDragged: u32 = 6;
pub const kEventMouseEntered: u32 = 8;
pub const kEventMouseExited: u32 = 9;
pub const kEventMouseWheelMoved: u32 = 10;
pub const kEventMouseScroll: u32 = 11;

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    pub fn RunApplicationEventLoop();
    pub fn QuitApplicationEventLoop();
    pub fn GetEventDispatcherTarget() -> EventTargetRef;
    pub fn GetEventKind(event: EventRef) -> u32;
    pub fn CopyEventCGEvent(event: EventRef) -> *mut c_void;
    pub fn InstallEventHandler(
        target: EventTargetRef,
        handler: EventHandlerProc,
        num_types: u32,
        list: *const EventTypeSpec,
        user_data: *mut c_void,
        out_ref: *mut EventHandlerRef,
    ) -> OSStatus;
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    pub fn CGEventGetIntegerValueField(event: *mut c_void, field: u32) -> i64;
    pub fn CGEventGetLocation(event: *mut c_void) -> CGPoint;
    pub fn CGEventGetFlags(event: *mut c_void) -> u64;
    pub fn CGEventCreate(source: *mut c_void) -> *mut c_void;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    pub fn CFRelease(cf: *const c_void);
    pub fn CFUUIDCreateString(alloc: *const c_void, uuid: *const c_void) -> *const CFType;
}

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C-unwind" {
    pub fn IOPSCopyPowerSourcesInfo() -> *mut AnyObject;
    pub fn IOPSCopyPowerSourcesList(info: *mut AnyObject) -> *mut NSArray<AnyObject>;
    /// Owned by `info`.
    pub fn IOPSGetPowerSourceDescription(
        info: *mut AnyObject,
        source: *const AnyObject,
    ) -> *const NSDictionary<NSString, AnyObject>;
    pub fn IOPSNotificationCreateRunLoopSource(
        callback: unsafe extern "C-unwind" fn(*mut c_void),
        context: *mut c_void,
    ) -> Option<NonNull<CFRunLoopSource>>;
}

pub type AudioObjectID = u32;
pub type AudioObjectPropertyListenerProc = unsafe extern "C-unwind" fn(
    object: AudioObjectID,
    count: u32,
    addresses: *const AudioObjectPropertyAddress,
    user: *mut c_void,
) -> OSStatus;

#[repr(C)]
pub struct AudioObjectPropertyAddress {
    pub selector: u32,
    pub scope: u32,
    pub element: u32,
}

pub const kAudioObjectSystemObject: AudioObjectID = 1;
pub const kAudioObjectPropertyElementMain: u32 = 0;
pub const kAudioObjectPropertyScopeGlobal: u32 = u32::from_be_bytes(*b"glob");
pub const kAudioObjectPropertyScopeOutput: u32 = u32::from_be_bytes(*b"outp");
pub const kAudioObjectPropertyName: u32 = u32::from_be_bytes(*b"lnam");
pub const kAudioHardwarePropertyDefaultOutputDevice: u32 = u32::from_be_bytes(*b"dOut");
pub const kAudioHardwarePropertyProcessObjectList: u32 = u32::from_be_bytes(*b"prs#");
pub const kAudioProcessPropertyPID: u32 = u32::from_be_bytes(*b"ppid");
pub const kAudioProcessPropertyDevices: u32 = u32::from_be_bytes(*b"pdv#");
pub const kAudioProcessPropertyIsRunning: u32 = u32::from_be_bytes(*b"pir?");
pub const kAudioProcessPropertyIsRunningOutput: u32 = u32::from_be_bytes(*b"piro");
pub const kAudioDevicePropertyMute: u32 = u32::from_be_bytes(*b"mute");
/// What the volume keys change, also on devices with one volume per channel. From AudioToolbox.
pub const kAudioHardwareServiceDeviceProperty_VirtualMainVolume: u32 = u32::from_be_bytes(*b"vmvc");

// Implements the virtual volume.
#[link(name = "AudioToolbox", kind = "framework")]
unsafe extern "C" {}

#[link(name = "CoreAudio", kind = "framework")]
unsafe extern "C-unwind" {
    pub fn AudioObjectGetPropertyDataSize(
        object: AudioObjectID,
        address: *const AudioObjectPropertyAddress,
        qualifier_size: u32,
        qualifier: *const c_void,
        size: *mut u32,
    ) -> OSStatus;
    pub fn AudioObjectGetPropertyData(
        object: AudioObjectID,
        address: *const AudioObjectPropertyAddress,
        qualifier_size: u32,
        qualifier: *const c_void,
        size: *mut u32,
        data: *mut c_void,
    ) -> OSStatus;
    pub fn AudioObjectAddPropertyListener(
        object: AudioObjectID,
        address: *const AudioObjectPropertyAddress,
        listener: AudioObjectPropertyListenerProc,
        user: *mut c_void,
    ) -> OSStatus;
    pub fn AudioObjectRemovePropertyListener(
        object: AudioObjectID,
        address: *const AudioObjectPropertyAddress,
        listener: AudioObjectPropertyListenerProc,
        user: *mut c_void,
    ) -> OSStatus;
}

// In libSystem, which is always linked.
unsafe extern "C" {
    /// The app that a helper process works for, or the process itself. Private.
    pub fn responsibility_get_pid_responsible_for_pid(pid: i32) -> i32;
}

#[link(name = "ColorSync", kind = "framework")]
unsafe extern "C" {
    pub fn CGDisplayCreateUUIDFromDisplayID(did: u32) -> *const c_void;
}

pub const kCGMouseEventButtonNumber: u32 = 3;
pub const kCGScrollWheelEventDeltaAxis1: u32 = 11;
