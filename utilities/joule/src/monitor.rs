//! The live model: owns the samplers and publishes a [`Snapshot`] on a
//! cadence that adapts to whether anyone is looking.

use crate::sampler::energy::{EnergySampler, SocPower};
use crate::sampler::gpu::GpuTimeSampler;
use crate::sampler::{self, AppSampler, AppUsage, Battery, Device};
use std::collections::HashMap;
use gpui::{Context, Task};
use std::time::{Duration, Instant};

/// Refresh cadence while the panel is visible.
const OPEN_INTERVAL: Duration = Duration::from_secs(2);
/// Cadence while only the menu bar label is visible. Long intervals also mean
/// the first sample after opening is a meaningful average, not a 2 s blip.
const CLOSED_INTERVAL: Duration = Duration::from_secs(10);
/// `system_profiler` is comparatively expensive; poll it rarely.
const BLUETOOTH_INTERVAL: Duration = Duration::from_secs(45);
/// Accessory battery levels move slowly; no need to read them every tick.
const HID_INTERVAL: Duration = Duration::from_secs(10);

#[derive(Clone, Default)]
pub struct Snapshot {
    pub battery: Battery,
    pub apps: Vec<AppUsage>,
    pub devices: Vec<Device>,
    /// How the draw splits beyond the per-app rows.
    pub breakdown: Breakdown,
    pub samples: u64,
}

/// The parts of system draw that don't belong to one app, all in watts.
#[derive(Clone, Copy, Default, Debug)]
pub struct Breakdown {
    /// CPU energy of processes we can't read (kernel, root daemons).
    pub system_cpu: f64,
    /// GPU energy we couldn't pin on a process.
    pub gpu_other: f64,
    pub neural_engine: f64,
    /// Everything outside the SoC: mostly the display backlight, plus
    /// memory, storage and radios. Without IOReport (Intel), it's simply
    /// whatever the apps don't account for.
    pub display_other: f64,
}

impl Snapshot {
    /// Power to show in the menu bar and header.
    pub fn total_watts(&self) -> f64 {
        if self.battery.system_watts > 0.0 {
            self.battery.system_watts
        } else {
            self.apps.iter().map(|a| a.watts).sum()
        }
    }
}

pub struct Monitor {
    apps: AppSampler,
    energy: Option<EnergySampler>,
    gpu: GpuTimeSampler,
    hid: Vec<Device>,
    hid_at: Option<Instant>,
    bluetooth: Vec<Device>,
    bluetooth_at: Option<Instant>,
    bluetooth_task: Option<Task<()>>,
    panel_open: bool,
    pub snapshot: Snapshot,
    _ticker: Task<()>,
}

impl Monitor {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let ticker = Self::ticker(cx);
        let mut monitor = Self {
            apps: AppSampler::new(),
            energy: EnergySampler::new(),
            gpu: GpuTimeSampler::new(),
            hid: Vec::new(),
            hid_at: None,
            bluetooth: Vec::new(),
            bluetooth_at: None,
            bluetooth_task: None,
            panel_open: false,
            snapshot: Snapshot::default(),
            _ticker: ticker,
        };
        monitor.refresh(cx);
        monitor
    }

    fn ticker(cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            loop {
                let Ok(interval) = this.read_with(cx, |m, _| m.interval()) else { break };
                cx.background_executor().timer(interval).await;
                if this.update(cx, |m, cx| m.refresh(cx)).is_err() {
                    break;
                }
            }
        })
    }

    fn interval(&self) -> Duration {
        if self.panel_open { OPEN_INTERVAL } else { CLOSED_INTERVAL }
    }

    pub fn set_panel_open(&mut self, open: bool, cx: &mut Context<Self>) {
        self.panel_open = open;
        self.hid_at = None; // fresh accessory levels on every open
        // Restart the ticker so the new cadence applies immediately.
        self._ticker = Self::ticker(cx);
        if open {
            self.refresh(cx);
        }
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let battery = sampler::battery::read();
        let soc = self.energy.as_mut().and_then(EnergySampler::sample);

        // Split the measured GPU energy across processes by GPU time.
        let gpu_use = self.gpu.sample();
        let busy_total: u64 = gpu_use.values().map(|u| u.busy_ns).sum();
        let gpu_watts: HashMap<i32, (String, f64)> = match soc {
            Some(soc) if busy_total > 0 => gpu_use
                .into_iter()
                .map(|(pid, u)| (pid, (u.name, soc.gpu * u.busy_ns as f64 / busy_total as f64)))
                .collect(),
            _ => HashMap::new(),
        };

        let sample = self.apps.sample(&gpu_watts);
        #[allow(unused_mut)]
        let mut apps = sample.apps;
        // Debug: `JOULE_DEMO_CHURN=1` drops apps on alternate ticks, to
        // exercise the panel's resize transitions.
        #[cfg(debug_assertions)]
        if std::env::var_os("JOULE_DEMO_CHURN").is_some() && self.snapshot.samples % 2 == 1 {
            apps.truncate(2);
        }

        let devices = if self.panel_open {
            self.poll_bluetooth(cx);
            if self.hid_at.is_none_or(|t| t.elapsed() >= HID_INTERVAL) {
                self.hid_at = Some(Instant::now());
                self.hid = sampler::devices::hid_devices();
            }
            sampler::devices::merge(sampler::devices::plugged_in(&battery.ports_out), self.hid.clone(), &self.bluetooth)
        } else {
            std::mem::take(&mut self.snapshot.devices)
        };

        let breakdown = breakdown(&battery, soc, sample.cpu_watts, gpu_watts.values().map(|g| g.1).sum(), &apps);

        self.snapshot = Snapshot {
            battery,
            apps,
            devices,
            breakdown,
            samples: self.snapshot.samples + 1,
        };
        cx.notify();
    }

    fn poll_bluetooth(&mut self, cx: &mut Context<Self>) {
        let due = self.bluetooth_at.is_none_or(|t| t.elapsed() >= BLUETOOTH_INTERVAL);
        if !due || self.bluetooth_task.is_some() {
            return;
        }
        self.bluetooth_at = Some(Instant::now());
        let job = cx.background_executor().spawn(async { sampler::devices::bluetooth_devices() });
        self.bluetooth_task = Some(cx.spawn(async move |this, cx| {
            let devices = job.await;
            this.update(cx, |m, cx| {
                m.bluetooth = devices;
                m.bluetooth_task = None;
                m.snapshot.devices = sampler::devices::merge(
                    sampler::devices::plugged_in(&m.snapshot.battery.ports_out),
                    m.hid.clone(),
                    &m.bluetooth,
                );
                cx.notify();
            })
            .ok();
        }));
    }
}

fn breakdown(battery: &Battery, soc: Option<SocPower>, app_cpu: f64, app_gpu: f64, apps: &[AppUsage]) -> Breakdown {
    let ports: f64 = battery.ports_out.iter().map(|p| p.watts).sum();
    match soc {
        Some(soc) => Breakdown {
            system_cpu: (soc.cpu - app_cpu).max(0.0),
            gpu_other: (soc.gpu - app_gpu).max(0.0),
            neural_engine: soc.ane,
            display_other: (battery.system_watts - soc.cpu - soc.gpu - soc.ane - ports).max(0.0),
        },
        None => {
            let attributed: f64 = apps.iter().map(|a| a.watts).sum();
            Breakdown { display_other: (battery.system_watts - attributed - ports).max(0.0), ..Default::default() }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sampler::battery::PortOut;

    #[test]
    fn splits_system_draw() {
        let battery = Battery {
            system_watts: 24.0,
            ports_out: vec![PortOut { port: 2, watts: 3.4 }],
            ..Default::default()
        };
        let soc = SocPower { cpu: 2.3, gpu: 7.1, ane: 0.0 };
        let b = breakdown(&battery, Some(soc), 1.8, 7.0, &[]);
        assert!((b.system_cpu - 0.5).abs() < 1e-9);
        assert!((b.gpu_other - 0.1).abs() < 1e-9);
        assert!((b.display_other - (24.0 - 2.3 - 7.1 - 3.4)).abs() < 1e-9);
    }

    #[test]
    fn never_negative() {
        let battery = Battery { system_watts: 1.0, ..Default::default() };
        let b = breakdown(&battery, Some(SocPower { cpu: 3.0, gpu: 2.0, ane: 0.0 }), 4.0, 3.0, &[]);
        assert_eq!((b.system_cpu, b.gpu_other, b.display_other), (0.0, 0.0, 0.0));
    }
}
