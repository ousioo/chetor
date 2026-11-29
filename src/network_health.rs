use std::{collections::HashSet, net::SocketAddr, sync::Arc};
#[cfg(not(test))]
use std::{net::TcpStream, thread, time::Duration};

pub type NetworkHealthSource = Arc<dyn Fn() -> NetworkHealthTracker + Send + Sync>;

pub const FAILURE_THRESHOLD: u32 = 3;
pub const RECOVERY_THRESHOLD: u32 = 3;
#[cfg(not(test))]
pub const PROBE_TIMEOUT: Duration = Duration::from_secs(2);
const MIN_DESTINATIONS: usize = 2;
const MAX_DESTINATIONS: usize = 8;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ProbeRound {
    pub succeeded: usize,
    pub failed: usize,
}

impl ProbeRound {
    pub fn total(self) -> usize {
        self.succeeded + self.failed
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NetworkHealthState {
    Available,
    Degraded,
    Unavailable,
    #[default]
    Unknown,
    Recovering,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetworkHealthTracker {
    pub state: NetworkHealthState,
    pub last_round: ProbeRound,
    pub consecutive_failures: u32,
    pub consecutive_successes: u32,
    pub generation: u64,
    pub last_transition_ms: u64,
}

impl Default for NetworkHealthTracker {
    fn default() -> Self {
        Self {
            state: NetworkHealthState::Unknown,
            last_round: ProbeRound::default(),
            consecutive_failures: 0,
            consecutive_successes: 0,
            generation: 0,
            last_transition_ms: 0,
        }
    }
}

impl NetworkHealthTracker {
    /// Apply a complete destination probe round at caller-supplied monotonic time.
    pub fn observe(&mut self, round: ProbeRound, now_ms: u64) -> bool {
        self.last_round = round;
        let next = if round.total() == 0 {
            self.consecutive_failures = 0;
            self.consecutive_successes = 0;
            NetworkHealthState::Unknown
        } else if round.succeeded == round.total() {
            self.consecutive_failures = 0;
            self.consecutive_successes = self.consecutive_successes.saturating_add(1);
            if self.state == NetworkHealthState::Available
                || self.consecutive_successes >= RECOVERY_THRESHOLD
            {
                NetworkHealthState::Available
            } else {
                NetworkHealthState::Recovering
            }
        } else if round.succeeded > 0 {
            self.consecutive_failures = 0;
            self.consecutive_successes = 0;
            NetworkHealthState::Degraded
        } else {
            self.consecutive_successes = 0;
            self.consecutive_failures = self.consecutive_failures.saturating_add(1);
            if self.consecutive_failures >= FAILURE_THRESHOLD {
                NetworkHealthState::Unavailable
            } else if self.state == NetworkHealthState::Unknown {
                NetworkHealthState::Unknown
            } else {
                NetworkHealthState::Degraded
            }
        };
        if next == self.state {
            return false;
        }
        self.state = next;
        self.generation = self.generation.wrapping_add(1);
        self.last_transition_ms = self.last_transition_ms.max(now_ms);
        true
    }

    pub fn permits_measurements(&self, generation: u64) -> bool {
        self.state == NetworkHealthState::Available && self.generation == generation
    }
}

pub fn parse_destinations(value: &str) -> Result<Vec<SocketAddr>, String> {
    let mut addresses = Vec::new();
    let mut unique = HashSet::new();
    for value in value.split(',').map(str::trim) {
        if value.is_empty() {
            return Err("network probe destinations cannot contain empty entries".into());
        }
        let address = value
            .parse::<SocketAddr>()
            .map_err(|_| "network probe destinations must be numeric IP:port addresses")?;
        if unique.insert(address) {
            addresses.push(address);
        } else {
            return Err("network probe destinations must be unique".into());
        }
    }
    if !(MIN_DESTINATIONS..=MAX_DESTINATIONS).contains(&addresses.len()) {
        return Err("network probe destinations require 2..=8 unique addresses".into());
    }
    Ok(addresses)
}

/// Probe configured numeric TCP endpoints directly, outside Tor and Xray.
/// All sockets run concurrently; every connect attempt has a fixed timeout.
#[cfg(not(test))]
pub fn probe_destinations(value: &str, timeout: Duration) -> ProbeRound {
    let Ok(addresses) = parse_destinations(value) else {
        return ProbeRound::default();
    };
    let results = thread::scope(|scope| {
        let handles = addresses
            .into_iter()
            .map(|address| {
                scope.spawn(move || TcpStream::connect_timeout(&address, timeout).is_ok())
            })
            .collect::<Vec<_>>();
        handles
            .into_iter()
            .filter_map(|handle| handle.join().ok())
            .collect::<Vec<_>>()
    });
    ProbeRound {
        succeeded: results.iter().filter(|result| **result).count(),
        failed: results.iter().filter(|result| !**result).count(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_bounded_unique_numeric_destinations() {
        assert_eq!(
            parse_destinations("192.0.2.1:443, 198.51.100.2:8443")
                .unwrap()
                .len(),
            2
        );
        assert!(parse_destinations("example.org:443,192.0.2.1:443").is_err());
        assert!(parse_destinations("192.0.2.1:443,192.0.2.1:443").is_err());
        assert!(parse_destinations("192.0.2.1:443").is_err());
    }

    #[test]
    fn healthy_network_requires_initial_success_threshold() {
        let mut health = NetworkHealthTracker::default();
        let all_success = ProbeRound {
            succeeded: 3,
            failed: 0,
        };
        assert!(health.observe(all_success, 10));
        assert_eq!(health.state, NetworkHealthState::Recovering);
        assert!(!health.permits_measurements(health.generation));
        assert!(!health.observe(all_success, 20));
        assert!(health.observe(all_success, 30));
        assert_eq!(health.state, NetworkHealthState::Available);
        assert!(health.permits_measurements(health.generation));
        assert_eq!(health.last_transition_ms, 30);
    }

    #[test]
    fn one_endpoint_failure_degrades_without_declaring_outage() {
        let mut health = NetworkHealthTracker::default();
        let partial = ProbeRound {
            succeeded: 2,
            failed: 1,
        };
        assert!(health.observe(partial, 1));
        assert_eq!(health.state, NetworkHealthState::Degraded);
        assert_eq!(health.consecutive_failures, 0);
    }

    #[test]
    fn transient_endpoint_failure_recovers_only_after_success_threshold() {
        let mut health = NetworkHealthTracker::default();
        health.observe(
            ProbeRound {
                succeeded: 2,
                failed: 1,
            },
            1,
        );
        let success = ProbeRound {
            succeeded: 3,
            failed: 0,
        };
        health.observe(success, 2);
        assert_eq!(health.state, NetworkHealthState::Recovering);
        health.observe(success, 3);
        assert_eq!(health.state, NetworkHealthState::Recovering);
        health.observe(success, 4);
        assert_eq!(health.state, NetworkHealthState::Available);
    }

    #[test]
    fn complete_probe_failure_needs_threshold_and_remains_probe_scoped() {
        let mut health = NetworkHealthTracker::default();
        let all_failed = ProbeRound {
            succeeded: 0,
            failed: 3,
        };
        health.observe(all_failed, 1);
        assert_eq!(health.state, NetworkHealthState::Unknown);
        health.observe(all_failed, 2);
        assert_eq!(health.state, NetworkHealthState::Unknown);
        health.observe(all_failed, 3);
        assert_eq!(health.state, NetworkHealthState::Unavailable);
    }

    #[test]
    fn recovery_requires_consecutive_all_success_rounds() {
        let mut health = NetworkHealthTracker::default();
        let failed = ProbeRound {
            succeeded: 0,
            failed: 3,
        };
        let success = ProbeRound {
            succeeded: 3,
            failed: 0,
        };
        for tick in 1..=3 {
            health.observe(failed, tick);
        }
        assert_eq!(health.state, NetworkHealthState::Unavailable);
        health.observe(success, 4);
        assert_eq!(health.state, NetworkHealthState::Recovering);
        health.observe(success, 5);
        assert_eq!(health.state, NetworkHealthState::Recovering);
        health.observe(success, 6);
        assert_eq!(health.state, NetworkHealthState::Available);
    }

    #[test]
    fn transition_generation_rejects_stale_measurement() {
        let mut health = NetworkHealthTracker::default();
        let success = ProbeRound {
            succeeded: 2,
            failed: 0,
        };
        for tick in 1..=3 {
            health.observe(success, tick);
        }
        let measurement_generation = health.generation;
        health.observe(
            ProbeRound {
                succeeded: 1,
                failed: 1,
            },
            4,
        );
        assert_eq!(health.state, NetworkHealthState::Degraded);
        assert!(!health.permits_measurements(measurement_generation));
    }
}
