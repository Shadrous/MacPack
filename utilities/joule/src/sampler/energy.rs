//! SoC energy counters from IOReport's "Energy Model" group.
//!
//! `libIOReport` is the interface `powermetrics` is built on. The Energy Model
//! group is readable without root, and gives cumulative CPU and GPU (and, on
//! some chips, Neural Engine) energy. Sampling it twice gives watts.

use core_foundation::array::CFArray;
use core_foundation::base::{CFType, TCFType};
use core_foundation::dictionary::{CFDictionary, CFMutableDictionary};
use core_foundation::string::CFString;
use core_foundation_sys::base::CFTypeRef;
use core_foundation_sys::dictionary::{CFDictionaryRef, CFMutableDictionaryRef};
use core_foundation_sys::string::CFStringRef;
use std::ffi::c_void;
use std::time::Instant;

#[link(name = "IOReport")]
unsafe extern "C" {
    fn IOReportCopyChannelsInGroup(group: CFStringRef, subgroup: CFStringRef, a: u64, b: u64, c: u64) -> CFDictionaryRef;
    fn IOReportCreateSubscription(
        allocator: *const c_void,
        channels: CFMutableDictionaryRef,
        subscribed: *mut CFMutableDictionaryRef,
        id: u64,
        options: CFTypeRef,
    ) -> *const c_void;
    fn IOReportCreateSamples(sub: *const c_void, channels: CFMutableDictionaryRef, options: CFTypeRef) -> CFDictionaryRef;
    fn IOReportCreateSamplesDelta(a: CFDictionaryRef, b: CFDictionaryRef, options: CFTypeRef) -> CFDictionaryRef;
    fn IOReportChannelGetChannelName(channel: CFDictionaryRef) -> CFStringRef;
    fn IOReportChannelGetUnitLabel(channel: CFDictionaryRef) -> CFStringRef;
    fn IOReportSimpleGetIntegerValue(channel: CFDictionaryRef, index: i32) -> i64;
}

/// Average power over the last sampling interval, in watts.
#[derive(Clone, Copy, Debug, Default)]
pub struct SocPower {
    pub cpu: f64,
    pub gpu: f64,
    /// Neural Engine; zero on chips that don't publish it.
    pub ane: f64,
}

pub struct EnergySampler {
    subscription: *const c_void,
    channels: CFMutableDictionary<CFString, CFType>,
    last: Option<(CFDictionary<CFString, CFType>, Instant)>,
}

impl EnergySampler {
    /// `None` if IOReport is unavailable (e.g. Intel Macs).
    pub fn new() -> Option<Self> {
        unsafe {
            let group = CFString::new("Energy Model");
            let found = IOReportCopyChannelsInGroup(group.as_concrete_TypeRef(), std::ptr::null(), 0, 0, 0);
            if found.is_null() {
                return None;
            }
            let found: CFDictionary<CFString, CFType> = CFDictionary::wrap_under_create_rule(found);
            let channels = CFMutableDictionary::from(&found);
            let mut subscribed: CFMutableDictionaryRef = std::ptr::null_mut();
            let subscription = IOReportCreateSubscription(
                std::ptr::null(),
                channels.as_concrete_TypeRef(),
                &mut subscribed,
                0,
                std::ptr::null(),
            );
            if subscription.is_null() || subscribed.is_null() {
                return None;
            }
            let channels: CFMutableDictionary<CFString, CFType> = CFMutableDictionary::wrap_under_create_rule(subscribed);
            Some(Self { subscription, channels, last: None })
        }
    }

    /// Power since the previous call; `None` on the first call.
    pub fn sample(&mut self) -> Option<SocPower> {
        let now = Instant::now();
        let sample = unsafe {
            let s = IOReportCreateSamples(self.subscription, self.channels.as_concrete_TypeRef(), std::ptr::null());
            if s.is_null() {
                return None;
            }
            CFDictionary::<CFString, CFType>::wrap_under_create_rule(s)
        };
        let previous = self.last.take();
        let power = previous.and_then(|(prev, then)| Self::power_between(&prev, &sample, now.duration_since(then).as_secs_f64()));
        self.last = Some((sample, now));
        power
    }

    fn power_between(
        prev: &CFDictionary<CFString, CFType>,
        sample: &CFDictionary<CFString, CFType>,
        secs: f64,
    ) -> Option<SocPower> {
        if secs <= 0.0 {
            return None;
        }
        let delta = unsafe {
            let d = IOReportCreateSamplesDelta(prev.as_concrete_TypeRef(), sample.as_concrete_TypeRef(), std::ptr::null());
            if d.is_null() {
                return None;
            }
            CFDictionary::<CFString, CFType>::wrap_under_create_rule(d)
        };
        let channels = delta.find(CFString::new("IOReportChannels"))?.downcast::<CFArray>()?;

        let mut power = SocPower::default();
        for item in channels.iter() {
            let channel = *item as CFDictionaryRef;
            let (name, unit, value) = unsafe {
                (
                    cf_string(IOReportChannelGetChannelName(channel)),
                    cf_string(IOReportChannelGetUnitLabel(channel)),
                    IOReportSimpleGetIntegerValue(channel, 0),
                )
            };
            let joules = value as f64 * unit_scale(&unit);
            match name.as_str() {
                "CPU Energy" => power.cpu += joules / secs,
                "GPU Energy" => power.gpu += joules / secs,
                n if n.starts_with("ANE") => power.ane += joules / secs,
                _ => {}
            }
        }
        Some(power)
    }
}

fn cf_string(s: CFStringRef) -> String {
    if s.is_null() {
        return String::new();
    }
    // Get rule: IOReport keeps ownership.
    unsafe { CFString::wrap_under_get_rule(s) }.to_string()
}

fn unit_scale(unit: &str) -> f64 {
    match unit.trim() {
        "J" => 1.0,
        "mJ" => 1e-3,
        "uJ" | "µJ" => 1e-6,
        "nJ" => 1e-9,
        _ => 0.0,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn unit_scales() {
        assert_eq!(super::unit_scale("mJ"), 1e-3);
        assert_eq!(super::unit_scale("nJ"), 1e-9);
        assert_eq!(super::unit_scale("bogus"), 0.0);
    }
}
