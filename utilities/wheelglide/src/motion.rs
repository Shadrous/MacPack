use std::time::{Duration, Instant};

const SETTLE: Duration = Duration::from_millis(150);

#[derive(Default)]
pub struct Motion {
    // Remaining distance at the start of this segment, in signed pixels.
    distance: i64,
    sent: i64,
    start: Option<Instant>,
}

impl Motion {
    pub fn push(&mut self, delta: i64, now: Instant) {
        let remaining = self.distance - self.sent;
        self.distance = if remaining.signum() == delta.signum() {
            remaining + delta
        } else {
            delta
        }
        .clamp(i32::MIN as i64, i32::MAX as i64);
        self.sent = 0;
        self.start = Some(now);
    }

    pub fn step(&mut self, now: Instant) -> i32 {
        let Some(start) = self.start else { return 0 };
        let t = (now.duration_since(start).as_secs_f64() / SETTLE.as_secs_f64()).min(1.);
        let target = (self.distance as f64 * (1. - (1. - t).powi(3))).round() as i64;
        let step = target - self.sent;
        self.sent = target;
        if self.sent == self.distance {
            self.start = None;
        }
        step as i32
    }

    pub fn active(&self) -> bool {
        self.start.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn burst_conserves_pixels_across_irregular_ticks() {
        let mut m = Motion::default();
        let now = Instant::now();
        let mut sum = 0;
        for ms in [0, 4, 9, 24, 33] {
            let time = now + Duration::from_millis(ms);
            m.push(-47, time);
            sum += m.step(time + Duration::from_millis(2));
        }
        sum += m.step(now + Duration::from_secs(1));
        assert_eq!(sum, -235);
        assert!(!m.active());
    }
    #[test]
    fn reversal_discards_old_tail() {
        let mut m = Motion::default();
        let now = Instant::now();
        m.push(100, now);
        assert!(m.step(now + Duration::from_millis(8)) > 0);
        m.push(-37, now + Duration::from_millis(10));
        assert_eq!(m.step(now + SETTLE * 2), -37);
    }
}
