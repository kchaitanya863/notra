use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::fmt;
use std::sync::Mutex;

/// Hybrid Logical Clock timestamp for causal ordering across offline devices
/// without requiring synchronized physical wall clocks.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Hlc {
    /// Physical wall-clock component in milliseconds since UNIX epoch.
    pub ts_ms: u64,
    /// Logical counter incremented when events occur within the same millisecond.
    pub counter: u32,
    /// Unique identifier of the originating device/node (tie-breaker for total order).
    pub node_id: String,
}

impl Hlc {
    pub fn zero(node_id: impl Into<String>) -> Self {
        Self {
            ts_ms: 0,
            counter: 0,
            node_id: node_id.into(),
        }
    }

    pub fn new(ts_ms: u64, counter: u32, node_id: impl Into<String>) -> Self {
        Self {
            ts_ms,
            counter,
            node_id: node_id.into(),
        }
    }

    /// Encodes HLC into a lexicographically sortable string:
    /// `<16-hex-ts>-<8-hex-counter>-<node_id>`
    pub fn to_sortable_string(&self) -> String {
        format!("{:016x}-{:08x}-{}", self.ts_ms, self.counter, self.node_id)
    }

    /// Parses an HLC from `to_sortable_string()`.
    pub fn parse_sortable(s: &str) -> Option<Self> {
        let mut parts = s.splitn(3, '-');
        let ts_hex = parts.next()?;
        let counter_hex = parts.next()?;
        let node_id = parts.next()?;
        let ts_ms = u64::from_str_radix(ts_hex, 16).ok()?;
        let counter = u32::from_str_radix(counter_hex, 16).ok()?;
        Some(Self {
            ts_ms,
            counter,
            node_id: node_id.to_string(),
        })
    }
}

impl Ord for Hlc {
    fn cmp(&self, other: &Self) -> Ordering {
        self.ts_ms
            .cmp(&other.ts_ms)
            .then_with(|| self.counter.cmp(&other.counter))
            .then_with(|| self.node_id.cmp(&other.node_id))
    }
}

impl PartialOrd for Hlc {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Display for Hlc {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.to_sortable_string())
    }
}

/// Thread-safe monotonic Hybrid Logical Clock generator bound to a local device ID.
#[derive(Debug)]
pub struct HlcClock {
    node_id: String,
    state: Mutex<(u64, u32)>,
}

impl HlcClock {
    pub fn new(node_id: impl Into<String>) -> Self {
        Self {
            node_id: node_id.into(),
            state: Mutex::new((0, 0)),
        }
    }

    pub fn node_id(&self) -> &str {
        &self.node_id
    }

    /// Advance the local clock for a new local mutation event.
    pub fn tick(&self) -> Hlc {
        self.tick_with_now(current_time_ms())
    }

    /// Deterministic tick with an injected wall-clock timestamp (useful in tests).
    pub fn tick_with_now(&self, now_ms: u64) -> Hlc {
        let mut guard = self.state.lock().expect("HlcClock mutex poisoned");
        let (last_ts, last_counter) = *guard;
        let (ts, counter) = if now_ms > last_ts {
            (now_ms, 0)
        } else {
            (last_ts, last_counter.saturating_add(1))
        };
        *guard = (ts, counter);
        Hlc {
            ts_ms: ts,
            counter,
            node_id: self.node_id.clone(),
        }
    }

    /// Merge a remote HLC timestamp into this local clock so subsequent local
    /// events are strictly causally greater than the received event.
    pub fn receive(&self, remote: &Hlc) -> Hlc {
        self.receive_with_now(remote, current_time_ms())
    }

    pub fn receive_with_now(&self, remote: &Hlc, now_ms: u64) -> Hlc {
        let mut guard = self.state.lock().expect("HlcClock mutex poisoned");
        let (last_ts, last_counter) = *guard;

        let max_ts = now_ms.max(last_ts).max(remote.ts_ms);
        let counter = if max_ts == last_ts && max_ts == remote.ts_ms {
            last_counter.max(remote.counter).saturating_add(1)
        } else if max_ts == last_ts {
            last_counter.saturating_add(1)
        } else if max_ts == remote.ts_ms {
            remote.counter.saturating_add(1)
        } else {
            0
        };

        *guard = (max_ts, counter);
        Hlc {
            ts_ms: max_ts,
            counter,
            node_id: self.node_id.clone(),
        }
    }

    /// Seed the clock from previously persisted state so monotonicity survives restarts.
    pub fn seed(&self, last: &Hlc) {
        let mut guard = self.state.lock().expect("HlcClock mutex poisoned");
        if last.ts_ms > guard.0 || (last.ts_ms == guard.0 && last.counter > guard.1) {
            *guard = (last.ts_ms, last.counter);
        }
    }
}

fn current_time_ms() -> u64 {
    Utc::now().timestamp_millis().max(0) as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hlc_monotonic_and_sortable() {
        let clock = HlcClock::new("device-a");
        let t1 = clock.tick_with_now(1000);
        let t2 = clock.tick_with_now(1000);
        let t3 = clock.tick_with_now(900); // clock went backwards
        let t4 = clock.tick_with_now(2000);

        assert!(t1 < t2);
        assert!(t2 < t3);
        assert!(t3 < t4);

        assert!(t1.to_sortable_string() < t2.to_sortable_string());
        assert!(t2.to_sortable_string() < t3.to_sortable_string());
        assert!(t3.to_sortable_string() < t4.to_sortable_string());

        let parsed = Hlc::parse_sortable(&t3.to_sortable_string()).unwrap();
        assert_eq!(parsed, t3);
    }

    #[test]
    fn hlc_receive_advances_past_remote() {
        let clock_a = HlcClock::new("device-a");
        let clock_b = HlcClock::new("device-b");
        let remote = clock_b.tick_with_now(5000);
        let merged = clock_a.receive_with_now(&remote, 1000);
        assert!(merged > remote);
    }
}
