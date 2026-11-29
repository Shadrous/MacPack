//! Battery levels of connected accessories.
//!
//! Two sources, cheapest first:
//! * IOKit HID services expose `BatteryPercent` for Magic Mouse, Keyboard,
//!   Trackpad and most Bluetooth HID devices. Reading them is a registry walk.
//! * Headphones (AirPods, Beats, …) only publish battery through the Bluetooth
//!   stack; `system_profiler` is the one public door to it, so we call it
//!   sparingly and only while the panel is open.

use super::battery::PortOut;
use super::iokit;
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum DeviceKind {
    Phone,
    Tablet,
    Usb,
    Headphones,
    Mouse,
    Trackpad,
    Keyboard,
    Controller,
    Speaker,
    Other,
}

impl DeviceKind {
    pub fn symbol(self) -> &'static str {
        match self {
            DeviceKind::Phone => "iphone",
            DeviceKind::Tablet => "ipad",
            DeviceKind::Usb => "cable.connector",
            DeviceKind::Headphones => "airpodspro",
            DeviceKind::Mouse => "magicmouse.fill",
            DeviceKind::Trackpad => "rectangle.and.hand.point.up.left.fill",
            DeviceKind::Keyboard => "keyboard.fill",
            DeviceKind::Controller => "gamecontroller.fill",
            DeviceKind::Speaker => "hifispeaker.fill",
            DeviceKind::Other => "dot.radiowaves.left.and.right",
        }
    }

    fn guess(name: &str, hint: &str) -> Self {
        let s = format!("{} {}", name, hint).to_lowercase();
        let has = |w: &[&str]| w.iter().any(|w| s.contains(w));
        if has(&["iphone"]) {
            DeviceKind::Phone
        } else if has(&["ipad"]) {
            DeviceKind::Tablet
        } else if has(&["airpods", "headphone", "headset", "beats", "buds", "earphone"]) {
            DeviceKind::Headphones
        } else if has(&["trackpad"]) {
            DeviceKind::Trackpad
        } else if has(&["mouse"]) {
            DeviceKind::Mouse
        } else if has(&["keyboard"]) {
            DeviceKind::Keyboard
        } else if has(&["controller", "gamepad", "joy-con", "dualsense", "xbox"]) {
            DeviceKind::Controller
        } else if has(&["speaker"]) {
            DeviceKind::Speaker
        } else if hint.eq_ignore_ascii_case("usb") {
            DeviceKind::Usb
        } else {
            DeviceKind::Other
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Level {
    /// "L", "R", "Case" for multi-part devices; `None` for a single battery.
    pub label: Option<&'static str>,
    pub percent: u8,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub name: String,
    pub kind: DeviceKind,
    pub levels: Vec<Level>,
    /// Power the Mac is supplying to it over USB, when plugged in.
    pub watts: Option<f64>,
}

/// HID accessories (fast; safe to call every tick).
pub fn hid_devices() -> Vec<Device> {
    let mut found: BTreeMap<String, Device> = BTreeMap::new();
    // Bluetooth HID accessories publish battery on this service; reading two
    // keys per entry keeps the walk to a fraction of a millisecond.
    for class in ["AppleDeviceManagementHIDEventService", "AppleHSBluetoothDevice"] {
        for props in iokit::services_with_keys(class, &["Product", "BatteryPercent"]) {
            let Some(percent) = props.int("BatteryPercent") else { continue };
            let Some(name) = props.string("Product") else { continue };
            if found.contains_key(&name) {
                continue;
            }
            let kind = DeviceKind::guess(&name, "");
            found.insert(
                name.clone(),
                Device {
                    name,
                    kind,
                    levels: vec![Level { label: None, percent: percent.clamp(0, 100) as u8 }],
                    watts: None,
                },
            );
        }
    }
    found.into_values().collect()
}

/// Bluetooth audio and other devices via `system_profiler` (slow; ~150 ms).
pub fn bluetooth_devices() -> Vec<Device> {
    let Ok(out) = std::process::Command::new("/usr/sbin/system_profiler")
        .args(["SPBluetoothDataType", "-json", "-detailLevel", "basic"])
        .output()
    else {
        return Vec::new();
    };
    let Ok(json) = serde_json::from_slice::<Value>(&out.stdout) else { return Vec::new() };
    parse_bluetooth(&json)
}

fn parse_bluetooth(json: &Value) -> Vec<Device> {
    let mut devices = Vec::new();
    let Some(controllers) = json.get("SPBluetoothDataType").and_then(Value::as_array) else {
        return devices;
    };
    for controller in controllers {
        let Some(connected) = controller.get("device_connected").and_then(Value::as_array) else {
            continue;
        };
        for entry in connected {
            let Some(obj) = entry.as_object() else { continue };
            for (name, info) in obj {
                let pct = |key: &str| {
                    info.get(key)
                        .and_then(Value::as_str)
                        .and_then(|s| s.trim_end_matches('%').trim().parse::<u8>().ok())
                };
                let mut levels = Vec::new();
                for (key, label) in [
                    ("device_batteryLevelLeft", Some("L")),
                    ("device_batteryLevelRight", Some("R")),
                    ("device_batteryLevelCase", Some("Case")),
                    ("device_batteryLevelMain", None),
                    ("device_batteryLevel", None),
                ] {
                    if let Some(percent) = pct(key) {
                        levels.push(Level { label, percent: percent.min(100) });
                    }
                }
                if levels.is_empty() {
                    continue;
                }
                let hint = info.get("device_minorType").and_then(Value::as_str).unwrap_or("");
                devices.push(Device { name: name.clone(), kind: DeviceKind::guess(name, hint), levels, watts: None });
            }
        }
    }
    devices
}

/// Devices drawing power from the Mac's USB-C ports, named after the USB
/// device found on each port (e.g. a charging iPhone).
pub fn plugged_in(ports: &[PortOut]) -> Vec<Device> {
    if ports.is_empty() {
        return Vec::new();
    }
    // Upper byte of a USB device's locationID is its controller, and
    // controller N (`usb-drdN`) drives port N + 1.
    let usb: Vec<(u32, String)> = iokit::services_with_keys("IOUSBHostDevice", &["USB Product Name", "locationID"])
        .iter()
        .filter_map(|p| Some((((p.int("locationID")? as u32) >> 24) + 1, p.string("USB Product Name")?)))
        .collect();
    name_ports(ports, &usb)
}

fn name_ports(ports: &[PortOut], usb: &[(u32, String)]) -> Vec<Device> {
    ports
        .iter()
        .map(|p| {
            let on_port: Vec<&String> = usb.iter().filter(|(port, _)| *port == p.port).map(|(_, n)| n).collect();
            // A lone powered port with a lone USB device: that's the one.
            let name = on_port.first().copied().or(if ports.len() == 1 && usb.len() == 1 { Some(&usb[0].1) } else { None });
            let name = name.cloned().unwrap_or_else(|| format!("USB-C port {}", p.port));
            Device { kind: DeviceKind::guess(&name, "usb"), name, levels: Vec::new(), watts: Some(p.watts) }
        })
        .collect()
}

/// Merge all sources: plugged-in devices first, then Bluetooth (richer than
/// HID on name clashes), then HID accessories.
pub fn merge(plugged: Vec<Device>, hid: Vec<Device>, bluetooth: &[Device]) -> Vec<Device> {
    let mut all: Vec<Device> = bluetooth.to_vec();
    for d in hid {
        if !all.iter().any(|b| b.name.eq_ignore_ascii_case(&d.name)) {
            all.push(d);
        }
    }
    all.sort_by(|a, b| a.kind.cmp(&b.kind).then_with(|| a.name.cmp(&b.name)));
    let mut out = plugged;
    out.extend(all);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_airpods() {
        let json: Value = serde_json::from_str(
            r#"{"SPBluetoothDataType":[{"device_connected":[{"Ada's AirPods Pro":{
                "device_batteryLevelCase":"40%","device_batteryLevelLeft":"85%",
                "device_batteryLevelRight":"80%","device_minorType":"Headphones"}}]}]}"#,
        )
        .unwrap();
        let d = parse_bluetooth(&json);
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].kind, DeviceKind::Headphones);
        assert_eq!(d[0].levels.len(), 3);
        assert_eq!(d[0].levels[0], Level { label: Some("L"), percent: 85 });
    }

    #[test]
    fn names_powered_ports() {
        let ports = [PortOut { port: 2, watts: 3.36 }];
        let d = name_ports(&ports, &[(2, "iPhone".into())]);
        assert_eq!(d[0].name, "iPhone");
        assert_eq!(d[0].kind, DeviceKind::Phone);
        assert_eq!(d[0].watts, Some(3.36));
        // Unknown device on the port: fall back to the port's name.
        let d = name_ports(&ports, &[(1, "Keyboard".into()), (1, "Hub".into())]);
        assert_eq!(d[0].name, "USB-C port 2");
    }

    #[test]
    fn guesses_kinds() {
        assert_eq!(DeviceKind::guess("Magic Trackpad", ""), DeviceKind::Trackpad);
        assert_eq!(DeviceKind::guess("Magic Keyboard with Touch ID", ""), DeviceKind::Keyboard);
        assert_eq!(DeviceKind::guess("Xbox Wireless Controller", ""), DeviceKind::Controller);
    }
}
