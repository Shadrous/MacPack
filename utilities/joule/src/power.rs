//! Power sampling shared by the desktop and menu-bar front ends.

use crate::sampler::energy::{EnergySampler, SocPower};
use crate::sampler::gpu::GpuTimeSampler;
use crate::sampler::{self, AppSampler, AppUsage, Battery, Device};
use std::collections::HashMap;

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

pub struct PowerSampler {
    apps: AppSampler,
    energy: Option<EnergySampler>,
    gpu: GpuTimeSampler,
    samples: u64,
}

impl PowerSampler {
    pub fn new() -> Self {
        Self {
            apps: AppSampler::new(),
            energy: EnergySampler::new(),
            gpu: GpuTimeSampler::new(),
            samples: 0,
        }
    }

    pub fn sample(&mut self) -> Snapshot {
        let battery = sampler::battery::read();
        let soc = self.energy.as_mut().and_then(EnergySampler::sample);

        // Split the measured GPU energy across processes by GPU time.
        let gpu_use = self.gpu.sample();
        let busy_total: u64 = gpu_use.values().map(|u| u.busy_ns).sum();
        let gpu_watts: HashMap<i32, (String, f64)> = match soc {
            Some(soc) if busy_total > 0 => gpu_use
                .into_iter()
                .map(|(pid, u)| {
                    (
                        pid,
                        (u.name, soc.gpu * u.busy_ns as f64 / busy_total as f64),
                    )
                })
                .collect(),
            _ => HashMap::new(),
        };

        let sample = self.apps.sample(&gpu_watts);
        let breakdown = breakdown(
            &battery,
            soc,
            sample.cpu_watts,
            gpu_watts.values().map(|g| g.1).sum(),
            &sample.apps,
        );
        self.samples += 1;
        Snapshot {
            battery,
            apps: sample.apps,
            breakdown,
            samples: self.samples,
            ..Default::default()
        }
    }
}

impl Default for PowerSampler {
    fn default() -> Self {
        Self::new()
    }
}

pub fn menu_title(watts: f64) -> String {
    if watts <= 0.0 {
        String::new()
    } else if watts < 10.0 {
        format!("{watts:.1} W")
    } else {
        format!("{watts:.0} W")
    }
}

fn breakdown(
    battery: &Battery,
    soc: Option<SocPower>,
    app_cpu: f64,
    app_gpu: f64,
    apps: &[AppUsage],
) -> Breakdown {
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
            Breakdown {
                display_other: (battery.system_watts - attributed - ports).max(0.0),
                ..Default::default()
            }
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
            ports_out: vec![PortOut {
                port: 2,
                watts: 3.4,
            }],
            ..Default::default()
        };
        let soc = SocPower {
            cpu: 2.3,
            gpu: 7.1,
            ane: 0.0,
        };
        let b = breakdown(&battery, Some(soc), 1.8, 7.0, &[]);
        assert!((b.system_cpu - 0.5).abs() < 1e-9);
        assert!((b.gpu_other - 0.1).abs() < 1e-9);
        assert!((b.display_other - (24.0 - 2.3 - 7.1 - 3.4)).abs() < 1e-9);
    }

    #[test]
    fn never_negative() {
        let battery = Battery {
            system_watts: 1.0,
            ..Default::default()
        };
        let b = breakdown(
            &battery,
            Some(SocPower {
                cpu: 3.0,
                gpu: 2.0,
                ane: 0.0,
            }),
            4.0,
            3.0,
            &[],
        );
        assert_eq!(
            (b.system_cpu, b.gpu_other, b.display_other),
            (0.0, 0.0, 0.0)
        );
    }
}
