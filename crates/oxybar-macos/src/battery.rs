//! Reads the built-in battery through IOKit.

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_foundation::{NSDictionary, NSNumber, NSString};
use oxybar_core::platform::Battery;

use crate::sys::*;

type Description = NSDictionary<NSString, AnyObject>;

fn number(d: &Description, key: &str) -> Option<Retained<NSNumber>> {
    d.objectForKey(&NSString::from_str(key))?.downcast().ok()
}

fn string(d: &Description, key: &str) -> Option<String> {
    let value = d.objectForKey(&NSString::from_str(key))?.downcast::<NSString>().ok()?;
    Some(value.to_string())
}

fn battery(d: &Description) -> Option<Battery> {
    // Keys and values from IOPSKeys.h.
    if string(d, "Type")? != "InternalBattery" {
        return None;
    }
    Some(Battery {
        capacity: number(d, "Current Capacity")?.as_f64(),
        max_capacity: number(d, "Max Capacity")?.as_f64(),
        charging: number(d, "Is Charging").is_some_and(|n| n.as_bool()),
        plugged_in: string(d, "Power Source State").is_some_and(|s| s == "AC Power"),
    })
}

pub fn query() -> Option<Battery> {
    unsafe {
        let info = Retained::from_raw(IOPSCopyPowerSourcesInfo())?;
        let info = Retained::as_ptr(&info).cast_mut();
        let sources = Retained::from_raw(IOPSCopyPowerSourcesList(info))?;
        sources.iter().find_map(|s| battery(IOPSGetPowerSourceDescription(info, &*s).as_ref()?))
    }
}
