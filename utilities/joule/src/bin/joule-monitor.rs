//! Supplies live power readings to MacPack over its inherited pipes.

use joule::power::{PowerSampler, Snapshot, menu_title};
use joule::sampler::{Device, devices};
use std::io::{self, BufRead};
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
                    let rows = detail_rows(&snapshot, &connected);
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

fn detail_rows(snapshot: &Snapshot, devices: &[Device]) -> Vec<Vec<String>> {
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

    let mut apps: Vec<_> = snapshot
        .apps
        .iter()
        .filter(|app| app.watts >= MIN_WATTS)
        .collect();
    let mut app_rows: Vec<_> = apps
        .drain(..apps.len().min(MAX_ROWS))
        .map(|app| power_row(&app.name, app.watts))
        .collect();
    if !apps.is_empty() {
        app_rows.push(power_row(
            "Other apps",
            apps.iter().map(|app| app.watts).sum(),
        ));
    }

    let draw = snapshot.breakdown;
    let system = [
        ("System CPU", draw.system_cpu),
        ("Unattributed GPU", draw.gpu_other),
        ("Neural Engine", draw.neural_engine),
        ("Unattributed power", draw.display_other),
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
