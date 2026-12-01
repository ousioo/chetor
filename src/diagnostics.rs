//! Bounded, allowlisted diagnostics. Events never contain external text.
use std::{
    collections::VecDeque,
    sync::Mutex,
    time::{SystemTime, UNIX_EPOCH},
};

pub(crate) const HISTORY_LIMIT: usize = 256;

#[derive(Clone, Debug)]
pub(crate) struct Event {
    pub timestamp: Option<u64>,
    pub source: &'static str,
    pub worker: Option<String>,
    pub category: &'static str,
    pub detail: &'static str,
}

#[derive(Debug, Default)]
pub(crate) struct Diagnostics(Mutex<VecDeque<Event>>);

impl Diagnostics {
    pub fn record(
        &self,
        source: &'static str,
        worker: Option<String>,
        category: &'static str,
        detail: &'static str,
    ) {
        let worker = worker.filter(|id| {
            matches!(
                id.as_str(),
                "direct" | "obfs4" | "snowflake" | "snowflake-amp" | "meek"
            ) || id
                .strip_prefix("custom-")
                .and_then(|n| n.parse::<u8>().ok())
                .is_some_and(|n| (1..=15).contains(&n))
        });
        let event = Event {
            timestamp: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .ok()
                .map(|t| t.as_secs()),
            source,
            worker,
            category,
            detail,
        };
        if let Ok(mut events) = self.0.lock() {
            if events.len() == HISTORY_LIMIT {
                events.pop_front();
            }
            events.push_back(event);
        }
    }
    pub fn snapshot(&self) -> Vec<Event> {
        self.0
            .lock()
            .map(|events| events.iter().cloned().collect())
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn history_is_bounded_and_worker_is_sanitized() {
        let history = Diagnostics::default();
        for _ in 0..HISTORY_LIMIT + 10 {
            history.record(
                "adapter",
                Some("bad.secret.example".into()),
                "failure",
                "dns_timeout",
            );
        }
        let events = history.snapshot();
        assert_eq!(events.len(), HISTORY_LIMIT);
        assert!(events
            .iter()
            .all(|e| e.worker.is_none() && e.detail == "dns_timeout"));
    }
}
