use crate::destination_compatibility::DestinationResult;
use std::collections::VecDeque;

pub const INITIAL_SCORE: u8 = 60;
pub const HISTORY_LIMIT: usize = 32;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MeasurementKind {
    Excellent,
    Acceptable,
    Slow,
    ConnectionFailure,
    BootstrapFailure,
    CircuitFailure,
    RecoveryFailed,
}
impl MeasurementKind {
    pub fn delta(self) -> i16 {
        match self {
            Self::Excellent => 3,
            Self::Acceptable => 1,
            Self::Slow => -3,
            Self::ConnectionFailure => -8,
            Self::BootstrapFailure => -12,
            Self::CircuitFailure => -12,
            Self::RecoveryFailed => -10,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Excellent => "excellent",
            Self::Acceptable => "acceptable",
            Self::Slow => "slow",
            Self::ConnectionFailure => "connection_failure",
            Self::BootstrapFailure => "bootstrap_failure",
            Self::CircuitFailure => "circuit_failure",
            Self::RecoveryFailed => "recovery_failed",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "excellent" => Self::Excellent,
            "acceptable" => Self::Acceptable,
            "slow" => Self::Slow,
            "connection_failure" => Self::ConnectionFailure,
            "bootstrap_failure" => Self::BootstrapFailure,
            "circuit_failure" => Self::CircuitFailure,
            "recovery_failed" => Self::RecoveryFailed,
            _ => return None,
        })
    }
    pub fn successful(self) -> bool {
        matches!(self, Self::Excellent | Self::Acceptable | Self::Slow)
    }
}

#[derive(Clone, Debug)]
pub struct Measurement {
    pub at: u64,
    pub kind: MeasurementKind,
    pub latency_ms: Option<u64>,
    pub tester: bool,
}

#[derive(Clone, Debug)]
pub struct Score {
    pub value: u8,
    pub successes: u64,
    pub connection_failures: u64,
    pub bootstrap_failures: u64,
    pub circuit_failures: u64,
    pub completed_tests: u64,
    pub tester_tests: u64,
    pub avg_latency_ms: Option<u64>,
    pub bootstrap_reliability: f64,
    pub connectivity_reliability: f64,
    pub last_test_epoch: u64,
    pub last_tester_result: Option<MeasurementKind>,
    pub last_success_epoch: u64,
    pub last_failure_epoch: u64,
    pub failure_streak: u32,
    pub rejected_at: Option<u64>,
    pub rejection_reason: Option<String>,
    pub last_quarantined_at: Option<u64>,
    pub last_quarantine_reason: Option<String>,
    pub recovery_attempts: u32,
    pub next_recovery_epoch: u64,
    pub history: VecDeque<Measurement>,
    pub destination_compatibility: Vec<DestinationResult>,
}
impl Default for Score {
    fn default() -> Self {
        Self {
            value: INITIAL_SCORE,
            successes: 0,
            connection_failures: 0,
            bootstrap_failures: 0,
            circuit_failures: 0,
            completed_tests: 0,
            tester_tests: 0,
            avg_latency_ms: None,
            bootstrap_reliability: 0.5,
            connectivity_reliability: 0.5,
            last_test_epoch: 0,
            last_tester_result: None,
            last_success_epoch: 0,
            last_failure_epoch: 0,
            failure_streak: 0,
            rejected_at: None,
            rejection_reason: None,
            last_quarantined_at: None,
            last_quarantine_reason: None,
            recovery_attempts: 0,
            next_recovery_epoch: 0,
            history: VecDeque::new(),
            destination_compatibility: Vec::new(),
        }
    }
}
impl Score {
    pub fn record(
        &mut self,
        kind: MeasurementKind,
        latency_ms: Option<u64>,
        now: u64,
        tester: bool,
    ) {
        self.completed_tests = self.completed_tests.saturating_add(u64::from(tester));
        if kind.successful() {
            self.successes = self.successes.saturating_add(1);
            self.last_success_epoch = now;
            self.failure_streak = 0;
        } else {
            match kind {
                MeasurementKind::BootstrapFailure => {
                    self.bootstrap_failures = self.bootstrap_failures.saturating_add(1)
                }
                MeasurementKind::CircuitFailure => {
                    self.circuit_failures = self.circuit_failures.saturating_add(1)
                }
                _ => self.connection_failures = self.connection_failures.saturating_add(1),
            }
            self.last_failure_epoch = now;
            self.failure_streak = self.failure_streak.saturating_add(1);
        }
        if tester {
            self.tester_tests = self.tester_tests.saturating_add(1);
            self.last_test_epoch = now;
            self.last_tester_result = Some(kind);
        }
        self.bootstrap_reliability = ewma(
            self.bootstrap_reliability,
            f64::from(kind != MeasurementKind::BootstrapFailure),
            0.2,
        );
        self.connectivity_reliability = ewma(
            self.connectivity_reliability,
            f64::from(kind.successful()),
            0.2,
        );
        if let Some(ms) = latency_ms {
            self.avg_latency_ms = Some(self.avg_latency_ms.map_or(ms, |old| {
                ((old as f64 * 0.8) + (ms as f64 * 0.2)).round() as u64
            }));
        }
        self.history.push_back(Measurement {
            at: now,
            kind,
            latency_ms,
            tester,
        });
        while self.history.len() > HISTORY_LIMIT {
            self.history.pop_front();
        }
        self.value = (INITIAL_SCORE as i16
            + self.history.iter().map(|m| m.kind.delta()).sum::<i16>())
        .clamp(0, 100) as u8;
    }
    pub fn rank_score(&self) -> f64 {
        let latency_quality = self
            .avg_latency_ms
            .map(|ms| (1.0 - (ms.min(5000) as f64 / 5000.0)).clamp(0.0, 1.0))
            .unwrap_or(0.5);
        (self.value as f64 * 0.65
            + self.bootstrap_reliability * 100.0 * 0.15
            + self.connectivity_reliability * 100.0 * 0.15
            + latency_quality * 100.0 * 0.05)
            .clamp(0.0, 100.0)
    }
    pub fn rank(&self) -> &'static str {
        match self.value {
            90..=100 => "S",
            80..=89 => "A",
            60..=79 => "B",
            40..=59 => "C",
            _ => "F",
        }
    }
    pub fn mark_rejected(&mut self, now: u64, reason: &str) {
        self.rejected_at = Some(now);
        self.rejection_reason = Some(reason.to_string());
        self.last_quarantined_at = Some(now);
        self.last_quarantine_reason = Some(reason.to_string());
        self.recovery_attempts = 0;
        self.next_recovery_epoch = 0;
    }
    pub fn recover(&mut self) {
        self.rejected_at = None;
        self.rejection_reason = None;
        self.recovery_attempts = 0;
        self.next_recovery_epoch = 0;
    }
}
fn ewma(old: f64, sample: f64, alpha: f64) -> f64 {
    (old * (1.0 - alpha) + sample * alpha).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_default_deltas_and_clamping() {
        let mut s = Score::default();
        assert_eq!(s.value, 60);
        s.record(MeasurementKind::Excellent, Some(500), 1, true);
        assert_eq!(s.value, 63);
        s.record(MeasurementKind::Acceptable, Some(1200), 2, true);
        assert_eq!(s.value, 64);
        s.record(MeasurementKind::Slow, Some(1600), 3, true);
        assert_eq!(s.value, 61);
        for n in 4..40 {
            s.record(MeasurementKind::BootstrapFailure, None, n, true);
        }
        assert_eq!(s.value, 0);
        assert!(s.history.len() <= HISTORY_LIMIT);
    }

    #[test]
    fn rolling_history_prevents_old_results_dominating() {
        let mut s = Score::default();
        for n in 0..32 {
            s.record(MeasurementKind::Excellent, Some(400), n, true);
        }
        assert_eq!(s.value, 100);
        for n in 32..64 {
            s.record(MeasurementKind::BootstrapFailure, None, n, true);
        }
        assert_eq!(s.value, 0);
        assert_eq!(
            s.history
                .iter()
                .filter(|m| m.tester && m.kind == MeasurementKind::BootstrapFailure)
                .count(),
            32
        );
    }

    #[test]
    fn score_rank_and_rejection_roundtrip_fields_are_available() {
        let mut s = Score::default();
        assert_eq!(s.rank(), "B");
        s.mark_rejected(9, "poor-bootstrap-history");
        assert_eq!(s.rejected_at, Some(9));
        s.recover();
        assert!(s.rejected_at.is_none());
    }

    #[test]
    fn serving_health_samples_do_not_advance_tester_retest_clock() {
        let mut s = Score::default();
        s.record(MeasurementKind::Excellent, Some(450), 10, true);
        s.record(MeasurementKind::Acceptable, Some(1200), 20, false);
        assert_eq!(s.last_test_epoch, 10);
        assert_eq!(s.last_tester_result, Some(MeasurementKind::Excellent));
        assert_eq!(s.tester_tests, 1);
        assert_eq!(s.last_success_epoch, 20);
    }
}
