//! Reads CoreAudio properties.

use std::ffi::c_void;
use std::ptr;

use crate::sys::*;

pub fn address(selector: u32, scope: u32) -> AudioObjectPropertyAddress {
    AudioObjectPropertyAddress { selector, scope, element: kAudioObjectPropertyElementMain }
}

/// `None` if the object doesn't have the property. `T` must be the property's own type.
pub unsafe fn get<T: Default>(object: AudioObjectID, address: AudioObjectPropertyAddress) -> Option<T> {
    let mut value = T::default();
    let mut size = size_of::<T>() as u32;
    let data = (&raw mut value).cast::<c_void>();
    let status = unsafe { AudioObjectGetPropertyData(object, &address, 0, ptr::null(), &mut size, data) };
    (status == 0).then_some(value)
}
