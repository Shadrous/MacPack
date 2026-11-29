//! Per-process GPU time, from the GPU driver's registry entries.
//!
//! Every process that talks to the GPU owns a user client (`AGXDeviceUserClient`
//! on Apple Silicon) under the `IOAccelerator` service, whose
//! `AppUsage` array carries `accumulatedGPUTime` (ns), and whose
//! `IOUserClientCreator` reads "pid 123, name". Readable without root.

use super::iokit;
use std::collections::HashMap;

/// GPU time each process used since the previous call.
pub struct GpuTimeSampler {
    previous: HashMap<(i32, String), u64>,
}

#[derive(Clone, Debug)]
pub struct GpuUse {
    pub name: String,
    pub busy_ns: u64,
}

impl GpuTimeSampler {
    pub fn new() -> Self {
        Self { previous: HashMap::new() }
    }

    pub fn sample(&mut self) -> HashMap<i32, GpuUse> {
        let mut totals: HashMap<(i32, String), u64> = HashMap::new();
        // User clients hang off the GPU accelerator service but aren't
        // registered services themselves, so walk its children.
        for props in iokit::children_with_keys("IOAccelerator", &["IOUserClientCreator", "AppUsage"]) {
            let Some((pid, name)) = props.string("IOUserClientCreator").as_deref().and_then(parse_creator) else {
                continue;
            };
            let time: u64 = props
                .dict_array("AppUsage")
                .iter()
                .filter_map(|u| u.int("accumulatedGPUTime"))
                .map(|t| t.max(0) as u64)
                .sum();
            *totals.entry((pid, name)).or_default() += time;
        }

        let mut out = HashMap::new();
        for ((pid, name), total) in &totals {
            // Unknown before: first sighting only primes the counter.
            if let Some(prev) = self.previous.get(&(*pid, name.clone())) {
                let busy_ns = total.saturating_sub(*prev);
                if busy_ns > 0 {
                    out.insert(*pid, GpuUse { name: name.clone(), busy_ns });
                }
            }
        }
        self.previous = totals;
        out
    }
}

/// "pid 155, WindowServer" → (155, "WindowServer")
fn parse_creator(s: &str) -> Option<(i32, String)> {
    let rest = s.strip_prefix("pid ")?;
    let (pid, name) = rest.split_once(", ")?;
    Some((pid.trim().parse().ok()?, name.trim().to_string()))
}

#[cfg(test)]
mod tests {
    #[test]
    fn parses_creator() {
        assert_eq!(super::parse_creator("pid 155, WindowServer"), Some((155, "WindowServer".into())));
        assert_eq!(super::parse_creator("pid 835, Claude Helper"), Some((835, "Claude Helper".into())));
        assert_eq!(super::parse_creator("garbage"), None);
    }
}
