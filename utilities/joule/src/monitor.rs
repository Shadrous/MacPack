//! The live model: owns the samplers and publishes a [`Snapshot`] on a
//! cadence that adapts to whether anyone is looking.

use crate::sampler::{self, Device};
pub use joule::power::Snapshot;
use joule::power::PowerSampler;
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

pub struct Monitor {
    power: PowerSampler,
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
            power: PowerSampler::new(),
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
        let mut snapshot = self.power.sample();
        // Debug: `JOULE_DEMO_CHURN=1` drops apps on alternate ticks to
        // exercise the panel's resize transitions.
        #[cfg(debug_assertions)]
        if std::env::var_os("JOULE_DEMO_CHURN").is_some() && snapshot.samples % 2 == 0 {
            snapshot.apps.truncate(2);
        }

        snapshot.devices = if self.panel_open {
            self.poll_bluetooth(cx);
            if self.hid_at.is_none_or(|t| t.elapsed() >= HID_INTERVAL) {
                self.hid_at = Some(Instant::now());
                self.hid = sampler::devices::hid_devices();
            }
            sampler::devices::merge(sampler::devices::plugged_in(&snapshot.battery.ports_out), self.hid.clone(), &self.bluetooth)
        } else {
            std::mem::take(&mut self.snapshot.devices)
        };

        self.snapshot = snapshot;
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
