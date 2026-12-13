//! Zone logic, free of the watch API so it runs under `cargo test`.

pub const STEP: i16 = 5;
pub const MIN_BPM: u8 = 60;
pub const MAX_BPM: u8 = 220;
/// Seconds between two buzzes while the pulse stays out of the zone.
pub const REPEAT_S: u32 = 10;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Zone {
    NoReading,
    Below,
    In,
    Above,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Range {
    pub low: u8,
    pub high: u8,
}

impl Default for Range {
    fn default() -> Self {
        Range { low: 120, high: 150 }
    }
}

impl Range {
    pub fn zone(&self, bpm: i16) -> Zone {
        match bpm {
            b if b <= 0 => Zone::NoReading,
            b if b < self.low as i16 => Zone::Below,
            b if b > self.high as i16 => Zone::Above,
            _ => Zone::In,
        }
    }

    /// Moves one bound by `clicks` steps, keeping low < high and both in MIN..=MAX.
    pub fn adjust(&mut self, high: bool, clicks: i16) {
        let d = clicks * STEP;
        if high {
            self.high = (self.high as i16 + d).clamp(self.low as i16 + STEP, MAX_BPM as i16) as u8;
        } else {
            self.low = (self.low as i16 + d).clamp(MIN_BPM as i16, self.high as i16 - STEP) as u8;
        }
    }

    pub fn to_bytes(self) -> [u8; 2] {
        [self.low, self.high]
    }

    pub fn from_bytes(b: &[u8]) -> Option<Range> {
        match *b {
            [low, high] if MIN_BPM <= low && low < high && high <= MAX_BPM => Some(Range { low, high }),
            _ => None,
        }
    }
}

/// Decides when to buzz: on leaving the zone, then every REPEAT_S while still out.
#[derive(Default)]
pub struct Alarm {
    last: Option<u32>,
}

impl Alarm {
    /// `now_s` in seconds. True = buzz now.
    pub fn check(&mut self, zone: Zone, now_s: u32) -> bool {
        if !matches!(zone, Zone::Below | Zone::Above) {
            self.last = None;
            return false;
        }
        let due = self.last.is_none_or(|t| now_s.wrapping_sub(t) >= REPEAT_S);
        if due {
            self.last = Some(now_s);
        }
        due
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zones() {
        let r = Range::default();
        assert_eq!(r.zone(0), Zone::NoReading);
        assert_eq!(r.zone(119), Zone::Below);
        assert_eq!(r.zone(120), Zone::In);
        assert_eq!(r.zone(150), Zone::In);
        assert_eq!(r.zone(151), Zone::Above);
    }

    #[test]
    fn adjust_keeps_order_and_limits() {
        let mut r = Range::default();
        r.adjust(false, 100);
        assert_eq!(r.low, 145);
        r.adjust(true, -100);
        assert_eq!(r.high, 150);
        r.adjust(true, 100);
        assert_eq!(r.high, MAX_BPM);
        r.adjust(false, -100);
        assert_eq!(r.low, MIN_BPM);
    }

    #[test]
    fn bytes_round_trip_and_reject_garbage() {
        let r = Range { low: 100, high: 170 };
        assert_eq!(Range::from_bytes(&r.to_bytes()), Some(r));
        assert_eq!(Range::from_bytes(&[170, 100]), None);
        assert_eq!(Range::from_bytes(&[]), None);
    }

    #[test]
    fn alarm_repeats_only_while_out() {
        let mut a = Alarm::default();
        assert!(a.check(Zone::Above, 0));
        assert!(!a.check(Zone::Above, 5));
        assert!(a.check(Zone::Above, 10));
        assert!(!a.check(Zone::In, 11));
        assert!(a.check(Zone::Below, 12));
        assert!(!a.check(Zone::NoReading, 13));
    }
}
