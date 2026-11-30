//! Supplies live power readings to MacPack over its inherited pipes.

use joule::power::{PowerSampler, Snapshot, menu_title};
use joule::sampler::{Device, devices};
use std::io::{self, BufRead};
use std::path::Path;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

const SUMMARY_INTERVAL: Duration = Duration::from_secs(10);
const DETAILS_INTERVAL: Duration = Duration::from_secs(2);
const HID_INTERVAL: Duration = Duration::from_secs(10);
const BLUETOOTH_INTERVAL: Duration = Duration::from_secs(45);
const MIN_WATTS: f64 = 0.05;
const MAX_ROWS: usize = 8;

enum Message {
    Details(bool),
    Bluetooth(Vec<Device>),
    Close,
}

fn main() {
    let executable = std::env::current_exe()
        .ok()
        .and_then(|path| path.canonicalize().ok());
    // The worker resides at MacPack.app/Contents/Helpers/joule-monitor.
    let host_bundle = executable
        .as_deref()
        .and_then(|path| path.ancestors().nth(3))
        .filter(|path| path.extension().is_some_and(|ext| ext == "app"));
    let (sender, receiver) = mpsc::channel();
    let input = sender.clone();
    thread::spawn(move || {
        for line in io::stdin().lock().lines().map_while(Result::ok) {
            if let Some(open) = match line.as_str() {
                "details on" => Some(true),
                "details off" => Some(false),
                _ => None,
            } {
                if input.send(Message::Details(open)).is_err() {
                    return;
                }
            }
        }
        let _ = input.send(Message::Close);
    });

    let mut power = PowerSampler::new();
    let mut details = false;
    let mut hid = Vec::new();
    let mut hid_at: Option<Instant> = None;
    let mut bluetooth = Vec::new();
    let mut bluetooth_at: Option<Instant> = None;
    let mut bluetooth_pending = false;
    let mut next_sample = Instant::now();
    println!("ready");
    loop {
        match receiver.recv_timeout(next_sample.saturating_duration_since(Instant::now())) {
            Ok(Message::Details(open)) => {
                details = open;
                if open {
                    hid_at = None;
                    next_sample = Instant::now();
                } else {
                    next_sample = Instant::now() + SUMMARY_INTERVAL;
                }
            }
            Ok(Message::Bluetooth(found)) => {
                bluetooth = found;
                bluetooth_pending = false;
            }
            Ok(Message::Close) | Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {
                let snapshot = power.sample();
                println!("watts {}", menu_title(snapshot.total_watts()));
                if details {
                    if hid_at.is_none_or(|t| t.elapsed() >= HID_INTERVAL) {
                        hid_at = Some(Instant::now());
                        hid = devices::hid_devices();
                    }
                    if !bluetooth_pending
                        && bluetooth_at.is_none_or(|t| t.elapsed() >= BLUETOOTH_INTERVAL)
                    {
                        bluetooth_at = Some(Instant::now());
                        bluetooth_pending = true;
                        let output = sender.clone();
                        thread::spawn(move || {
                            let _ = output.send(Message::Bluetooth(devices::bluetooth_devices()));
                        });
                    }
                    let connected = devices::merge(
                        devices::plugged_in(&snapshot.battery.ports_out),
                        hid.clone(),
                        &bluetooth,
                    );
                    let rows = detail_rows(&snapshot, &connected, host_bundle);
                    println!(
                        "details {}",
                        serde_json::to_string(&rows).expect("string rows")
                    );
                }
                next_sample = Instant::now()
                    + if details {
                        DETAILS_INTERVAL
                    } else {
                        SUMMARY_INTERVAL
                    };
            }
        }
    }
}

fn detail_rows(
    snapshot: &Snapshot,
    devices: &[Device],
    host_bundle: Option<&Path>,
) -> Vec<Vec<String>> {
    let mut battery = Vec::new();
    let b = &snapshot.battery;
    if b.present {
        let source = if b.charging {
            "Charging"
        } else if b.plugged_in {
            "Power adapter"
        } else {
            "On battery"
        };
        battery.push(format!("{}% · {source}", b.percent));
        if let Some(minutes) = b.minutes_remaining {
            let label = if b.charging {
                "until full"
            } else {
                "remaining"
            };
            battery.push(format!("{}h {:02}m {label}", minutes / 60, minutes % 60));
        }
        if b.adapter_watts >= MIN_WATTS {
            battery.push(power_row("Adapter input", b.adapter_watts));
        } else if b.battery_watts >= MIN_WATTS {
            battery.push(power_row("Discharging", b.battery_watts));
        } else if b.battery_watts <= -MIN_WATTS {
            battery.push(power_row("Charging", -b.battery_watts));
        }
        let stats = [
            b.health_percent.map(|health| format!("Health {health}%")),
            b.cycle_count.map(|cycles| format!("{cycles} cycles")),
            b.temperature_c.map(|temp| format!("{temp:.0} °C")),
        ];
        let stats: Vec<_> = stats.into_iter().flatten().collect();
        if !stats.is_empty() {
            battery.push(stats.join(" · "));
        }
    }

    let is_host = |app: &joule::sampler::AppUsage| {
        host_bundle.is_some() && app.bundle.as_deref() == host_bundle
    };
    let mut regular_apps = snapshot
        .apps
        .iter()
        .filter(|app| !is_host(app) && app.watts >= MIN_WATTS);
    let mut app_rows: Vec<_> = regular_apps
        .by_ref()
        .take(MAX_ROWS)
        .map(|app| power_row(&app.name, app.watts))
        .collect();
    if host_bundle.is_some() {
        let row = match snapshot.apps.iter().find(|app| is_host(app)) {
            Some(app) if app.watts > 0.0 && app.watts < 0.01 => "MacPack · <0.01 W".into(),
            Some(app) => power_row("MacPack", app.watts),
            None if snapshot.samples <= 1 => "MacPack · Measuring…".into(),
            None => "MacPack · Unavailable".into(),
        };
        app_rows.push(row);
    }
    let other_watts: f64 = regular_apps.map(|app| app.watts).sum();
    if other_watts > 0.0 {
        app_rows.push(power_row("Other apps", other_watts));
    }

    let draw = snapshot.breakdown;
    let system = [
        ("System CPU", draw.system_cpu),
        ("Unattributed GPU", draw.gpu_other),
        ("Neural Engine", draw.neural_engine),
        ("Display and other", draw.display_other),
    ]
    .into_iter()
    .filter(|(_, watts)| *watts >= MIN_WATTS)
    .map(|(label, watts)| power_row(label, watts))
    .collect();

    let mut device_rows: Vec<_> = devices
        .iter()
        .take(MAX_ROWS)
        .map(|device| {
            let mut row = device.name.clone();
            if let Some(watts) = device.watts {
                row = power_row(&row, watts);
            }
            for level in &device.levels {
                let label = level
                    .label
                    .map_or(String::new(), |label| format!("{label} "));
                row.push_str(&format!(" · {label}{}%", level.percent));
            }
            row
        })
        .collect();
    if devices.len() > MAX_ROWS {
        device_rows.push(format!("{} more devices", devices.len() - MAX_ROWS));
    }

    vec![battery, app_rows, system, device_rows]
}

fn power_row(label: &str, watts: f64) -> String {
    format!("{label} · {watts:.2} W")
}

#[cfg(test)]
mod tests {
    use super::*;
    use joule::sampler::AppUsage;
    use std::path::PathBuf;

    #[test]
    fn only_macpack_bypasses_the_app_cutoff() {
        let mut snapshot = Snapshot::default();
        for (name, watts) in (0..10)
            .map(|index| (format!("App {index}"), 0.1))
            .chain([("Renamed MacPack".into(), 0.001), ("ChatGPT".into(), 0.001)])
        {
            snapshot.apps.push(AppUsage {
                key: name.clone(),
                bundle: Some(PathBuf::from(format!("{name}.app"))),
                name,
                watts,
                gpu_watts: 0.0,
                cpu: 0.0,
                processes: 1,
            });
        }
        let rows = detail_rows(&snapshot, &[], Some(Path::new("Renamed MacPack.app")));
        assert_eq!(rows[1].len(), 10);
        assert_eq!(&rows[1][8..], ["MacPack · <0.01 W", "Other apps · 0.20 W"]);
        assert!(rows[1].iter().all(|row| !row.starts_with("ChatGPT")));
    }
}
