//! Per-application energy sampling.
//!
//! The kernel keeps a cumulative, per-process energy counter (`ri_energy_nj`,
//! in nanojoules) inside `rusage_info_v6`. Sampling it twice and dividing the
//! delta by the elapsed time gives the average power drawn by that process in
//! watts — the same signal Activity Monitor's "Energy" tab is built on, read
//! straight from `libproc` without spawning anything.
//!
//! Processes are then folded into the `.app` bundle they live in, so Chrome's
//! dozen helpers show up as one "Google Chrome" row.

use std::collections::HashMap;
use std::ffi::{CStr, c_char, c_int, c_void};
use std::path::PathBuf;
use std::time::Instant;

const RUSAGE_INFO_V6: c_int = 6;
const PROC_PIDPATHINFO_MAXSIZE: usize = 4096;

/// Mirror of `struct rusage_info_v6` from `<sys/resource.h>`: a 16-byte UUID
/// followed by 57 `uint64_t` fields. We only name the ones we read.
#[repr(C)]
struct RusageInfoV6 {
    uuid: [u8; 16],
    fields: [u64; 57],
}

impl RusageInfoV6 {
    const USER_TIME: usize = 0;
    const SYSTEM_TIME: usize = 1;
    const PROC_START_ABSTIME: usize = 8;
    const ENERGY_NJ: usize = 40;
}

unsafe extern "C" {
    fn proc_listallpids(buffer: *mut c_void, buffersize: c_int) -> c_int;
    fn proc_pid_rusage(pid: c_int, flavor: c_int, buffer: *mut c_void) -> c_int;
    fn proc_pidpath(pid: c_int, buffer: *mut c_void, buffersize: u32) -> c_int;
    fn proc_name(pid: c_int, buffer: *mut c_void, buffersize: u32) -> c_int;
    fn mach_timebase_info(info: *mut MachTimebaseInfo) -> c_int;
    /// libquarantine (re-exported by libSystem): the pid macOS charges a
    /// process's resource use to — e.g. Safari for a WebKit XPC helper.
    fn responsibility_get_pid_responsible_for_pid(pid: c_int) -> c_int;
}

#[repr(C)]
#[derive(Default)]
struct MachTimebaseInfo {
    numer: u32,
    denom: u32,
}

/// What a single application is costing right now.
#[derive(Clone, Debug)]
pub struct AppUsage {
    /// Stable identity: the bundle path, or `proc:<name>` for bare executables.
    pub key: String,
    pub name: String,
    /// Path to the `.app` bundle, if the process lives inside one.
    pub bundle: Option<PathBuf>,
    /// Total power: CPU energy plus its share of GPU energy.
    pub watts: f64,
    /// The GPU part of `watts`.
    pub gpu_watts: f64,
    /// CPU usage in percent of one core (can exceed 100).
    pub cpu: f64,
    pub processes: u32,
}

/// Result of one sampling pass.
pub struct AppSample {
    pub apps: Vec<AppUsage>,
    /// CPU power the readable processes account for (before smoothing).
    pub cpu_watts: f64,
}

#[derive(Clone, Copy)]
struct ProcSample {
    start: u64,
    energy_nj: u64,
    cpu_abs: u64,
}

/// Where a pid belongs, cached so we only call `proc_pidpath` once per process.
#[derive(Clone)]
struct Owner {
    key: String,
    name: String,
    bundle: Option<PathBuf>,
}

pub struct AppSampler {
    previous: HashMap<i32, ProcSample>,
    owners: HashMap<(i32, u64), Owner>,
    smoothed: HashMap<String, f64>,
    last: Option<Instant>,
    pids: Vec<i32>,
    timebase: f64,
}

impl AppSampler {
    pub fn new() -> Self {
        let mut tb = MachTimebaseInfo::default();
        unsafe { mach_timebase_info(&mut tb) };
        let timebase = if tb.denom == 0 { 1.0 } else { tb.numer as f64 / tb.denom as f64 };
        Self {
            previous: HashMap::new(),
            owners: HashMap::new(),
            smoothed: HashMap::new(),
            last: None,
            pids: vec![0; 4096],
            timebase,
        }
    }

    /// Takes a new sample and returns per-app power, highest first.
    /// `gpu` is each process's GPU power (pid → creator name, watts), folded
    /// into the same groups. The first call only primes the counters.
    pub fn sample(&mut self, gpu: &HashMap<i32, (String, f64)>) -> AppSample {
        let now = Instant::now();
        let elapsed = self.last.map(|t| now.duration_since(t).as_secs_f64());
        self.last = Some(now);

        let pids = self.list_pids();
        let mut current = HashMap::with_capacity(pids.len());
        let mut groups: HashMap<String, AppUsage> = HashMap::new();
        let mut cpu_watts = 0.0;
        let mut gpu_assigned: Vec<i32> = Vec::new();

        for pid in pids {
            if pid <= 0 {
                continue;
            }
            let Some(info) = rusage(pid) else { continue };
            let sample = ProcSample {
                start: info.fields[RusageInfoV6::PROC_START_ABSTIME],
                energy_nj: info.fields[RusageInfoV6::ENERGY_NJ],
                cpu_abs: info.fields[RusageInfoV6::USER_TIME]
                    + info.fields[RusageInfoV6::SYSTEM_TIME],
            };
            current.insert(pid, sample);

            let Some(elapsed) = elapsed else { continue };
            let Some(prev) = self.previous.get(&pid) else { continue };
            if prev.start != sample.start {
                continue; // pid was recycled
            }
            let energy = sample.energy_nj.saturating_sub(prev.energy_nj) as f64;
            let cpu_ns = sample.cpu_abs.saturating_sub(prev.cpu_abs) as f64 * self.timebase;
            let watts = energy / 1e9 / elapsed;
            let cpu = cpu_ns / 1e9 / elapsed * 100.0;

            let owner = self
                .owners
                .entry((pid, sample.start))
                .or_insert_with(|| owner_of(pid))
                .clone();
            let entry = groups.entry(owner.key.clone()).or_insert_with(|| AppUsage {
                key: owner.key,
                name: owner.name,
                bundle: owner.bundle,
                watts: 0.0,
                gpu_watts: 0.0,
                cpu: 0.0,
                processes: 0,
            });
            entry.watts += watts;
            entry.cpu += cpu;
            entry.processes += 1;
            cpu_watts += watts;
            if let Some((_, g)) = gpu.get(&pid) {
                entry.watts += g;
                entry.gpu_watts += g;
                gpu_assigned.push(pid);
            }
        }

        // GPU users we can't read rusage for (WindowServer, root daemons):
        // give them rows by the name the GPU driver recorded.
        if elapsed.is_some() {
            for (pid, (name, g)) in gpu {
                if gpu_assigned.contains(pid) {
                    continue;
                }
                let key = format!("proc:{name}");
                let entry = groups.entry(key.clone()).or_insert_with(|| AppUsage {
                    key,
                    name: name.clone(),
                    bundle: None,
                    watts: 0.0,
                    gpu_watts: 0.0,
                    cpu: 0.0,
                    processes: 0,
                });
                entry.watts += g;
                entry.gpu_watts += g;
                entry.processes += 1;
            }
        }

        // Forget processes that exited.
        self.owners.retain(|(pid, start), _| current.get(pid).is_some_and(|s| s.start == *start));
        self.previous = current;

        // Light exponential smoothing keeps the bars from jittering between ticks.
        let mut apps: Vec<AppUsage> = groups.into_values().collect();
        let mut next_smoothed = HashMap::with_capacity(apps.len());
        for app in &mut apps {
            let prev = self.smoothed.get(&app.key).copied().unwrap_or(app.watts);
            app.watts = prev * 0.35 + app.watts * 0.65;
            next_smoothed.insert(app.key.clone(), app.watts);
        }
        self.smoothed = next_smoothed;

        apps.sort_by(|a, b| b.watts.total_cmp(&a.watts));
        AppSample { apps, cpu_watts }
    }

    fn list_pids(&mut self) -> Vec<i32> {
        loop {
            let bytes = (self.pids.len() * size_of::<i32>()) as c_int;
            let n = unsafe { proc_listallpids(self.pids.as_mut_ptr().cast(), bytes) };
            if n <= 0 {
                return Vec::new();
            }
            let n = n as usize;
            if n < self.pids.len() {
                return self.pids[..n].to_vec();
            }
            self.pids.resize(self.pids.len() * 2, 0);
        }
    }
}

fn rusage(pid: i32) -> Option<RusageInfoV6> {
    let mut info = std::mem::MaybeUninit::<RusageInfoV6>::zeroed();
    let rc = unsafe { proc_pid_rusage(pid, RUSAGE_INFO_V6, info.as_mut_ptr().cast()) };
    (rc == 0).then(|| unsafe { info.assume_init() })
}

fn owner_of(pid: i32) -> Owner {
    let path = pid_path(pid);
    // XPC services and path-less processes are charged to whoever spawned
    // them, the way Activity Monitor's Energy tab does it. Plain CLI tools
    // keep their own name, which is more useful than "Terminal".
    if path.is_empty() || path.contains(".xpc/") {
        let responsible = unsafe { responsibility_get_pid_responsible_for_pid(pid) };
        if responsible > 0 && responsible != pid {
            let parent = pid_path(responsible);
            if let Some(owner) = bundle_owner(&parent) {
                return owner;
            }
        }
    }
    if let Some(owner) = bundle_owner(&path) {
        return owner;
    }
    let name = process_name(pid)
        .or_else(|| path.rsplit('/').next().map(str::to_string))
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| format!("pid {pid}"));
    Owner { key: format!("proc:{name}"), name, bundle: None }
}

fn pid_path(pid: i32) -> String {
    let mut buf = [0u8; PROC_PIDPATHINFO_MAXSIZE];
    let len = unsafe { proc_pidpath(pid, buf.as_mut_ptr().cast(), buf.len() as u32) };
    if len > 0 { String::from_utf8_lossy(&buf[..len as usize]).into_owned() } else { String::new() }
}

fn bundle_owner(path: &str) -> Option<Owner> {
    // The outermost `.app` wins, so helpers nested inside frameworks roll up
    // into their parent application.
    if let Some(idx) = path.find(".app/") {
        let bundle = &path[..idx + 4];
        let name = bundle
            .rsplit('/')
            .next()
            .unwrap_or(bundle)
            .trim_end_matches(".app")
            .to_string();
        return Some(Owner { key: bundle.to_string(), name, bundle: Some(PathBuf::from(bundle)) });
    }
    None
}

fn process_name(pid: i32) -> Option<String> {
    let mut buf = [0 as c_char; 256];
    let len = unsafe { proc_name(pid, buf.as_mut_ptr().cast(), buf.len() as u32) };
    (len > 0).then(|| unsafe { CStr::from_ptr(buf.as_ptr()) }.to_string_lossy().into_owned())
}
