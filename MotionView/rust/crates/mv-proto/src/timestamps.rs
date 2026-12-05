use std::time::Duration;

pub const WRAP: i64 = 0x1_0000;

pub const STALL_MS: f64 = 30_000.0;

#[derive(Debug, Default)]
pub struct TimestampUnwrapper {
    last_raw: Option<u16>,
    wrap_offset: i64,
    last_wall: Option<Duration>,
    resume_pending: bool,
}

impl TimestampUnwrapper {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn seed(&mut self, full_timestamp: u32, now: Duration) -> i64 {
        let timestamp = full_timestamp as i64;
        self.last_raw = Some((timestamp & 0xFFFF) as u16);
        self.wrap_offset = timestamp & !0xFFFF;
        self.last_wall = Some(now);
        self.resume_pending = false;
        timestamp
    }

    pub fn resume(
        &mut self,
        full_timestamp: u64,
        observed_monotonic: Duration,
    ) -> Result<(), &'static str> {
        if full_timestamp > 9_007_199_254_740_991 {
            return Err("invalid timestamp resume anchor");
        }
        self.last_raw = Some((full_timestamp & 0xFFFF) as u16);
        self.wrap_offset = (full_timestamp as i64) & !0xFFFF;
        self.last_wall = Some(observed_monotonic);
        self.resume_pending = true;
        Ok(())
    }

    pub fn expand(&mut self, raw: u16, now: Duration) -> i64 {
        let last_raw = match self.last_raw {
            None => {
                self.last_raw = Some(raw);
                self.last_wall = Some(now);
                return raw as i64;
            }
            Some(last) => last,
        };

        let gap_ms = match self.last_wall {
            Some(last_wall) => now.saturating_sub(last_wall).as_secs_f64() * 1_000.0,
            None => 0.0,
        };

        if self.resume_pending || gap_ms > STALL_MS {
            let last_expanded = self.wrap_offset + last_raw as i64;
            let expected = last_expanded as f64 + gap_ms - raw as f64;
            let wraps = (expected / WRAP as f64).round() as i64;
            self.wrap_offset = WRAP * wraps.max(0);
        } else if raw < last_raw && (last_raw as i64 - raw as i64) > 0x8000 {
            self.wrap_offset += WRAP;
        }

        self.last_raw = Some(raw);
        self.last_wall = Some(now);
        self.resume_pending = false;
        self.wrap_offset + raw as i64
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn ms(v: u64) -> Duration {
        Duration::from_millis(v)
    }

    #[test]
    fn first_sample_passes_through() {
        let mut u = TimestampUnwrapper::new();
        assert_eq!(u.expand(1000, ms(0)), 1000);
    }

    #[test]
    fn detects_single_wrap() {
        let mut u = TimestampUnwrapper::new();
        assert_eq!(u.expand(0xFFFE, ms(0)), 65534);
        assert_eq!(u.expand(0x0002, ms(4)), 65538);
        assert_eq!(u.expand(0x0003, ms(5)), 65539);
    }

    #[test]
    fn seed_resets_to_absolute_time() {
        let mut u = TimestampUnwrapper::new();
        u.expand(0xFFFE, ms(0));
        u.expand(0x0002, ms(4));
        assert_eq!(u.seed(200_000, ms(10)), 200_000);

        assert_eq!(u.expand(0x0D41, ms(11)), 200_001);
        assert_eq!(u.expand(0x0D42, ms(12)), 200_002);
    }

    #[test]
    fn stall_resynchronises_by_wall_clock() {
        let mut u = TimestampUnwrapper::new();
        assert_eq!(u.expand(0x0000, ms(0)), 0);

        assert_eq!(u.expand(0x0010, ms(40_000)), 65_552);
    }

    #[test]
    fn resume_anchor_uses_nearest_wrap() {
        let mut u = TimestampUnwrapper::new();

        u.resume(200, ms(5_000)).unwrap();
        let expanded = u.expand(0x00C8, ms(5_001));
        assert_eq!(expanded, 200);
    }
}
