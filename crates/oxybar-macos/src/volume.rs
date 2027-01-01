//! Reads the volume of the default output device through CoreAudio, and listens for changes to it.

use std::ptr::{self, NonNull};

use objc2_core_foundation::{CFRetained, CFString};
use oxybar_core::platform::Volume;

use crate::coreaudio::{address, get};
use crate::events::on_volume_change;
use crate::sys::*;

/// Starts telling the core when the default output device changes.
pub fn listen() {
    let device = address(kAudioHardwarePropertyDefaultOutputDevice, kAudioObjectPropertyScopeGlobal);
    unsafe { AudioObjectAddPropertyListener(kAudioObjectSystemObject, &device, on_volume_change, ptr::null_mut()) };
}

/// The default output device. Its volume and mute are listened to.
#[derive(Default)]
pub struct Output {
    device: AudioObjectID,
}

impl Output {
    fn follow(&mut self, device: AudioObjectID) {
        if device == self.device {
            return;
        }
        // Either fails harmlessly for a device that is gone or doesn't have the property.
        for selector in [kAudioHardwareServiceDeviceProperty_VirtualMainVolume, kAudioDevicePropertyMute] {
            let address = address(selector, kAudioObjectPropertyScopeOutput);
            unsafe {
                AudioObjectRemovePropertyListener(self.device, &address, on_volume_change, ptr::null_mut());
                AudioObjectAddPropertyListener(device, &address, on_volume_change, ptr::null_mut());
            }
        }
        self.device = device;
    }

    pub fn query(&mut self) -> Option<Volume> {
        let global = |selector| address(selector, kAudioObjectPropertyScopeGlobal);
        let output = |selector| address(selector, kAudioObjectPropertyScopeOutput);
        unsafe {
            let device = get(kAudioObjectSystemObject, global(kAudioHardwarePropertyDefaultOutputDevice)).unwrap_or(0);
            // Before reading, so that no change is missed.
            self.follow(device);
            // The caller owns the name.
            let name: Option<NonNull<CFString>> = get(device, global(kAudioObjectPropertyName))?;
            Some(Volume {
                device: CFRetained::from_raw(name?).to_string(),
                level: get(device, output(kAudioHardwareServiceDeviceProperty_VirtualMainVolume)),
                muted: get::<u32>(device, output(kAudioDevicePropertyMute)).is_some_and(|m| m != 0),
            })
        }
    }
}
