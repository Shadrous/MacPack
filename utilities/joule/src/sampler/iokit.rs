//! A tiny, allocation-light slice of IOKit: just enough to read registry
//! properties as CoreFoundation dictionaries.

use core_foundation::array::CFArray;
use core_foundation::base::{CFType, TCFType};
use core_foundation::boolean::CFBoolean;
use core_foundation::dictionary::{CFDictionary, CFMutableDictionary};
use core_foundation::number::CFNumber;
use core_foundation::string::CFString;
use core_foundation_sys::base::{CFAllocatorRef, kCFAllocatorDefault};
use core_foundation_sys::dictionary::CFMutableDictionaryRef;
use std::ffi::{CString, c_char};

type IoObject = u32;
const MAIN_PORT_DEFAULT: u32 = 0;

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOServiceMatching(name: *const c_char) -> CFMutableDictionaryRef;
    fn IOServiceGetMatchingServices(port: u32, matching: CFMutableDictionaryRef, it: *mut IoObject) -> i32;
    fn IOIteratorNext(iterator: IoObject) -> IoObject;
    fn IORegistryEntryCreateCFProperties(
        entry: IoObject,
        properties: *mut CFMutableDictionaryRef,
        allocator: CFAllocatorRef,
        options: u32,
    ) -> i32;
    fn IORegistryEntryCreateCFProperty(
        entry: IoObject,
        key: core_foundation_sys::string::CFStringRef,
        allocator: CFAllocatorRef,
        options: u32,
    ) -> core_foundation_sys::base::CFTypeRef;
    fn IOObjectRelease(object: IoObject) -> i32;
    fn IORegistryEntryGetChildIterator(entry: IoObject, plane: *const c_char, iterator: *mut IoObject) -> i32;
}

/// Property bag of one registry entry.
pub struct Props(CFDictionary<CFString, CFType>);

impl Props {
    fn raw(&self, key: &str) -> Option<CFType> {
        self.0.find(CFString::new(key)).map(|v| v.clone())
    }

    pub fn int(&self, key: &str) -> Option<i64> {
        self.raw(key)?.downcast::<CFNumber>()?.to_i64()
    }

    pub fn bool(&self, key: &str) -> Option<bool> {
        let v = self.raw(key)?;
        if let Some(b) = v.downcast::<CFBoolean>() {
            return Some(b.into());
        }
        v.downcast::<CFNumber>()?.to_i64().map(|n| n != 0)
    }

    pub fn string(&self, key: &str) -> Option<String> {
        Some(self.raw(key)?.downcast::<CFString>()?.to_string())
    }

    /// An array of dictionaries (e.g. `PowerOutDetails`, `AppUsage`).
    pub fn dict_array(&self, key: &str) -> Vec<Props> {
        let Some(arr) = self.raw(key).and_then(|v| v.downcast::<CFArray>()) else { return Vec::new() };
        arr.iter()
            .filter_map(|item| {
                let v = unsafe { CFType::wrap_under_get_rule(*item as core_foundation_sys::base::CFTypeRef) };
                let d = v.downcast::<CFDictionary>()?;
                Some(Props(unsafe { CFDictionary::wrap_under_get_rule(d.as_concrete_TypeRef()) }))
            })
            .collect()
    }

    pub fn dict(&self, key: &str) -> Option<Props> {
        let d = self.raw(key)?.downcast::<CFDictionary>()?;
        // SAFETY: registry dictionaries are keyed by CFString.
        Some(Props(unsafe { CFDictionary::wrap_under_get_rule(d.as_concrete_TypeRef()) }))
    }
}

/// Every registry entry of the given IOService class, as property bags.
pub fn services(class: &str) -> Vec<Props> {
    each_service(class, |entry| unsafe {
        let mut props: CFMutableDictionaryRef = std::ptr::null_mut();
        if IORegistryEntryCreateCFProperties(entry, &mut props, kCFAllocatorDefault, 0) == 0 && !props.is_null() {
            let dict: CFMutableDictionary<CFString, CFType> = CFMutableDictionary::wrap_under_create_rule(props);
            Some(Props(dict.to_immutable()))
        } else {
            None
        }
    })
}

/// Like [`services`], but copies only the named keys — far cheaper for
/// classes with many instances or large property tables.
pub fn services_with_keys(class: &str, keys: &[&str]) -> Vec<Props> {
    let cf_keys: Vec<CFString> = keys.iter().map(|k| CFString::new(k)).collect();
    each_service(class, |entry| copy_keys(entry, &cf_keys))
}

/// Children (in the IOService plane) of every `parent_class` service, with
/// only the named keys copied. Needed for objects that never register as
/// services themselves, such as user clients.
pub fn children_with_keys(parent_class: &str, keys: &[&str]) -> Vec<Props> {
    let cf_keys: Vec<CFString> = keys.iter().map(|k| CFString::new(k)).collect();
    let plane = CString::new("IOService").expect("static");
    let mut out = Vec::new();
    each_service(parent_class, |parent| {
        let mut iter: IoObject = 0;
        if unsafe { IORegistryEntryGetChildIterator(parent, plane.as_ptr(), &mut iter) } != 0 {
            return None;
        }
        loop {
            let child = unsafe { IOIteratorNext(iter) };
            if child == 0 {
                break;
            }
            if let Some(p) = copy_keys(child, &cf_keys) {
                out.push(p);
            }
            unsafe { IOObjectRelease(child) };
        }
        unsafe { IOObjectRelease(iter) };
        None
    });
    out
}

fn copy_keys(entry: IoObject, keys: &[CFString]) -> Option<Props> {
    let mut pairs = Vec::with_capacity(keys.len());
    for key in keys {
        let v = unsafe { IORegistryEntryCreateCFProperty(entry, key.as_concrete_TypeRef(), kCFAllocatorDefault, 0) };
        if !v.is_null() {
            pairs.push((key.clone(), unsafe { CFType::wrap_under_create_rule(v) }));
        }
    }
    (!pairs.is_empty()).then(|| Props(CFDictionary::from_CFType_pairs(&pairs)))
}

fn each_service(class: &str, mut f: impl FnMut(IoObject) -> Option<Props>) -> Vec<Props> {
    let Ok(name) = CString::new(class) else { return Vec::new() };
    let mut out = Vec::new();
    unsafe {
        let matching = IOServiceMatching(name.as_ptr());
        if matching.is_null() {
            return out;
        }
        let mut iter: IoObject = 0;
        // Consumes `matching`.
        if IOServiceGetMatchingServices(MAIN_PORT_DEFAULT, matching, &mut iter) != 0 {
            return out;
        }
        loop {
            let entry = IOIteratorNext(iter);
            if entry == 0 {
                break;
            }
            if let Some(p) = f(entry) {
                out.push(p);
            }
            IOObjectRelease(entry);
        }
        IOObjectRelease(iter);
    }
    out
}
