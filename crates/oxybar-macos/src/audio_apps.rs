//! Finds the apps that are outputting sound through CoreAudio, and listens for changes to them.

use std::collections::HashSet;
use std::ffi::c_void;
use std::ptr;

use objc2_app_kit::NSRunningApplication;

use crate::coreaudio::{address, get};
use crate::events::on_audio_apps_change;
use crate::sys::*;

const PROCESSES: AudioObjectPropertyAddress = AudioObjectPropertyAddress {
    selector: kAudioHardwarePropertyProcessObjectList,
    scope: kAudioObjectPropertyScopeGlobal,
    element: kAudioObjectPropertyElementMain,
};

/// Starts telling the core when processes start or stop using audio at all.
pub fn listen() {
    unsafe {
        AudioObjectAddPropertyListener(kAudioObjectSystemObject, &PROCESSES, on_audio_apps_change, ptr::null_mut())
    };
}

/// Every process that uses audio, whether it is outputting anything or not.
fn processes() -> Vec<AudioObjectID> {
    let mut size = 0;
    unsafe {
        AudioObjectGetPropertyDataSize(kAudioObjectSystemObject, &PROCESSES, 0, ptr::null(), &mut size);
        let mut objects = vec![0; size as usize / size_of::<AudioObjectID>()];
        let data = objects.as_mut_ptr().cast::<c_void>();
        let status = AudioObjectGetPropertyData(kAudioObjectSystemObject, &PROCESSES, 0, ptr::null(), &mut size, data);
        // The list may have become shorter in between.
        objects.truncate(if status == 0 { size as usize / size_of::<AudioObjectID>() } else { 0 });
        objects
    }
}

/// The name of the app a process belongs to. Sound often comes from a helper process, such as a
/// browser's. Daemons and most command line tools have no name.
fn app_name(pid: i32) -> Option<String> {
    let name =
        |pid| Some(NSRunningApplication::runningApplicationWithProcessIdentifier(pid)?.localizedName()?.to_string());
    name(unsafe { responsibility_get_pid_responsible_for_pid(pid) }).or_else(|| name(pid))
}

/// The processes that are listened to.
#[derive(Default)]
pub struct Processes {
    /// With their process ids, since CoreAudio reuses the objects' ids.
    known: HashSet<(AudioObjectID, i32)>,
}

impl Processes {
    /// The names of the apps that are outputting sound, once for each process.
    pub fn query(&mut self) -> Vec<String> {
        let global = |selector| address(selector, kAudioObjectPropertyScopeGlobal);
        let pid = |object| unsafe { get(object, global(kAudioProcessPropertyPID)) };
        let current: HashSet<_> = processes().into_iter().filter_map(|object| Some((object, pid(object)?))).collect();
        // Before reading, so that no change is missed. The listeners of processes that are gone went
        // with them.
        for (object, _) in current.difference(&self.known) {
            // kAudioProcessPropertyIsRunningOutput never notifies. A process that is already recording
            // doesn't start running when it also starts to output, but its output devices change.
            for address in [
                global(kAudioProcessPropertyIsRunning),
                address(kAudioProcessPropertyDevices, kAudioObjectPropertyScopeOutput),
            ] {
                unsafe { AudioObjectAddPropertyListener(*object, &address, on_audio_apps_change, ptr::null_mut()) };
            }
        }
        self.known = current;
        let outputs = |object| unsafe { get::<u32>(object, global(kAudioProcessPropertyIsRunningOutput)) == Some(1) };
        self.known.iter().filter(|(object, _)| outputs(*object)).filter_map(|(_, pid)| app_name(*pid)).collect()
    }
}
