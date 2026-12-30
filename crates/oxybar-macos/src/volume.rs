//! Reads the volume of the default output device through CoreAudio, and listens for changes to it.

use std::ffi::c_void;
use std::ptr::{self, NonNull};

use objc2_core_foundation::{CFRetained, CFString};
use oxybar_core::platform::Volume;

use crate::events::on_volume_change;
use crate::sys::*;

fn address(selector: u32, scope: u32) -> AudioObjectPropertyAddress {
    AudioObjectPropertyAddress { selector, scope, element: kAudioObjectPropertyElementMain }
}

/// `None` if the object doesn't have the property. `T` must be the property's own type.
unsafe fn get<T: Default>(object: AudioObjectID, address: AudioObjectPropertyAddress) -> Option<T> {
    let mut value = T::default();
    let mut size = size_of::<T>() as u32;
    let data = (&raw mut value).cast::<c_void>();
    let status = unsafe { AudioObjectGetPropertyData(object, &address, 0, ptr::null(), &mut size, data) };
    (status == 0).then_some(value)
}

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
