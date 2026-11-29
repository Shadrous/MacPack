//! The Mac's own battery and whole-system power draw, from `AppleSmartBattery`.

use super::iokit;

#[derive(Clone, Debug, Default)]
pub struct Battery {
    pub present: bool,
    pub percent: u8,
    pub charging: bool,
    pub plugged_in: bool,
    pub fully_charged: bool,
    /// Minutes to empty (on battery) or to full (charging), when macOS knows.
    pub minutes_remaining: Option<u32>,
    /// Whole-system power draw in watts.
    pub system_watts: f64,
    /// Power flowing out of (+) or into (−) the battery, in watts.
    pub battery_watts: f64,
    /// Power delivered by the adapter, in watts.
    pub adapter_watts: f64,
    pub health_percent: Option<u8>,
    pub cycle_count: Option<u32>,
    pub temperature_c: Option<f64>,
    /// Power the Mac is supplying out of each USB-C port.
    pub ports_out: Vec<PortOut>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PortOut {
    /// 1-based port index, matching `usb-drd<index - 1>` in the registry.
    pub port: u32,
    pub watts: f64,
}

pub fn read() -> Battery {
    let Some(p) = iokit::services("AppleSmartBattery").into_iter().next() else {
        return Battery::default();
    };

    let present = p.bool("BatteryInstalled").unwrap_or(true);
    let current = p.int("CurrentCapacity").unwrap_or(0) as f64;
    let max = p.int("MaxCapacity").unwrap_or(100).max(1) as f64;
    // Apple Silicon reports capacity as a percentage already (max == 100).
    let percent = (current / max * 100.0).round().clamp(0.0, 100.0) as u8;

    let charging = p.bool("IsCharging").unwrap_or(false);
    let plugged_in = p.bool("ExternalConnected").unwrap_or(false);
    let fully_charged = p.bool("FullyCharged").unwrap_or(false);

    let minutes_remaining = if charging {
        p.int("AvgTimeToFull")
    } else if !plugged_in {
        p.int("AvgTimeToEmpty").or_else(|| p.int("TimeRemaining"))
    } else {
        None
    }
    .filter(|&m| m > 0 && m < 65535)
    .map(|m| m as u32);

    let volts = p.int("Voltage").unwrap_or(0) as f64 / 1000.0;
    let amps = p
        .int("InstantAmperage")
        .or_else(|| p.int("Amperage"))
        .unwrap_or(0) as f64
        / 1000.0;
    // Negative current means the battery is discharging.
    let battery_watts = -(volts * amps);

    let telemetry = p.dict("PowerTelemetryData");
    let system_load = telemetry.as_ref().and_then(|t| t.int("SystemLoad")).unwrap_or(0) as f64 / 1000.0;
    let adapter_watts =
        telemetry.as_ref().and_then(|t| t.int("SystemPowerIn")).unwrap_or(0).max(0) as f64 / 1000.0;
    let system_watts = if system_load > 0.0 {
        system_load
    } else if adapter_watts > 0.0 {
        adapter_watts - battery_watts.min(0.0).abs()
    } else {
        battery_watts.max(0.0)
    };

    let health_percent = health(
        p.int("NominalChargeCapacity"),
        p.int("AppleRawMaxCapacity"),
        p.int("DesignCapacity"),
    );

    Battery {
        present,
        percent,
        charging,
        plugged_in,
        fully_charged,
        minutes_remaining,
        system_watts: system_watts.max(0.0),
        battery_watts,
        adapter_watts,
        health_percent,
        cycle_count: p.int("CycleCount").map(|c| c as u32),
        temperature_c: p.int("Temperature").map(|t| t as f64 / 100.0).filter(|t| *t > 0.0),
        ports_out: ports_out(&p),
    }
}

/// `PowerOutDetails` holds one entry per port the Mac is powering, with
/// `Watts` in milliwatts. Idle entries are dropped.
fn ports_out(p: &super::iokit::Props) -> Vec<PortOut> {
    p.dict_array("PowerOutDetails")
        .iter()
        .filter_map(|d| {
            let watts = d.int("Watts")? as f64 / 1000.0;
            let port = d.int("PortIndex")?;
            (watts >= 0.05 && port > 0).then_some(PortOut { port: port as u32, watts })
        })
        .collect()
}

/// Battery health as System Settings reports it ("Maximum Capacity").
///
/// macOS divides `NominalChargeCapacity` by `DesignCapacity` and truncates.
/// `AppleRawMaxCapacity` looks similar but is the gauge's live,
/// temperature- and load-compensated estimate: it wanders a couple of
/// percent from moment to moment, so it's only a fallback for batteries
/// that don't publish a nominal value.
fn health(nominal: Option<i64>, raw_max: Option<i64>, design: Option<i64>) -> Option<u8> {
    let design = design.filter(|&d| d > 0)?;
    let full = nominal.filter(|&n| n > 0).or(raw_max.filter(|&r| r > 0))?;
    Some((full * 100 / design).clamp(0, 100) as u8)
}

#[cfg(test)]
mod tests {
    use super::health;

    #[test]
    fn matches_system_settings() {
        // Values read from a real M1 MacBook Pro while Settings showed 84%
        // and the raw gauge estimate had drifted to 82%.
        assert_eq!(health(Some(4327), Some(4194), Some(5103)), Some(84));
    }

    #[test]
    fn truncates_rather_than_rounds() {
        // 84.79% must read 84%, like macOS, not 85%.
        assert_eq!(health(Some(4327), None, Some(5103)), Some(84));
    }

    #[test]
    fn falls_back_to_raw_estimate() {
        assert_eq!(health(None, Some(4194), Some(5103)), Some(82));
        assert_eq!(health(Some(0), Some(4194), Some(5103)), Some(82));
    }

    #[test]
    fn handles_missing_or_odd_data() {
        assert_eq!(health(Some(4327), None, None), None);
        assert_eq!(health(Some(4327), None, Some(0)), None);
        assert_eq!(health(None, None, Some(5103)), None);
        assert_eq!(health(Some(5600), None, Some(5103)), Some(100)); // new pack above spec
    }
}
