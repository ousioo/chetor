use std::{
    fs,
    sync::{Mutex, OnceLock},
    time::Instant,
};
#[derive(Clone, Debug, Default)]
pub struct Metrics {
    pub cpu_percent: Option<f64>,
    pub memory_bytes: Option<u64>,
    pub cpu_scope: Option<MeasurementScope>,
    pub memory_scope: Option<MeasurementScope>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MeasurementScope {
    Cgroup,
    Process,
}
impl MeasurementScope {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Cgroup => "cgroup",
            Self::Process => "process",
        }
    }
}
#[derive(Default)]
struct Previous {
    usage_usec: Option<u64>,
    at: Option<Instant>,
}
static PREVIOUS: OnceLock<Mutex<Previous>> = OnceLock::new();
static MANAGEMENT_PREVIOUS: OnceLock<Mutex<Previous>> = OnceLock::new();
static MANAGEMENT_CACHE: OnceLock<Mutex<Option<(Instant, Metrics)>>> = OnceLock::new();
#[cfg(test)]
static MANAGEMENT_SAMPLE_COUNT: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);
#[cfg(test)]
pub(crate) fn reset_management_sample_count() {
    *MANAGEMENT_CACHE
        .get_or_init(|| Mutex::new(None))
        .lock()
        .unwrap() = None;
    MANAGEMENT_SAMPLE_COUNT.store(0, std::sync::atomic::Ordering::SeqCst);
}
#[cfg(test)]
pub(crate) fn management_sample_count() -> usize {
    MANAGEMENT_SAMPLE_COUNT.load(std::sync::atomic::Ordering::SeqCst)
}
pub fn sample() -> Metrics {
    sample_with(&PREVIOUS)
}
pub(crate) fn sample_management() -> Metrics {
    let mut cache = MANAGEMENT_CACHE
        .get_or_init(|| Mutex::new(None))
        .lock()
        .unwrap();
    if let Some((at, metrics)) = cache.as_ref() {
        if at.elapsed() < std::time::Duration::from_secs(5) {
            return metrics.clone();
        }
    }
    #[cfg(test)]
    MANAGEMENT_SAMPLE_COUNT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let metrics = sample_with(&MANAGEMENT_PREVIOUS);
    *cache = Some((Instant::now(), metrics.clone()));
    metrics
}
fn sample_with(previous: &'static OnceLock<Mutex<Previous>>) -> Metrics {
    let usage = fs::read_to_string("/sys/fs/cgroup/cpu.stat")
        .ok()
        .and_then(|t| {
            t.lines().find_map(|l| {
                let mut p = l.split_whitespace();
                if p.next()? == "usage_usec" {
                    p.next()?.parse::<u64>().ok()
                } else {
                    None
                }
            })
        });
    let cgroup_memory = fs::read_to_string("/sys/fs/cgroup/memory.current")
        .ok()
        .and_then(|s| s.trim().parse().ok());
    let memory = cgroup_memory.or_else(|| {
        fs::read_to_string("/proc/self/smaps_rollup")
            .ok()
            .and_then(|t| {
                t.lines().find_map(|l| {
                    l.strip_prefix("Rss:")
                        .and_then(|v| v.split_whitespace().next()?.parse::<u64>().ok())
                        .map(|kb| kb * 1024)
                })
            })
    });
    let cpu = usage.and_then(|current| {
        let lock = previous.get_or_init(|| Mutex::new(Previous::default()));
        let mut prev = lock.lock().ok()?;
        let now = Instant::now();
        let result = prev.usage_usec.zip(prev.at).and_then(|(old, at)| {
            let wall = now.duration_since(at).as_micros() as f64;
            if wall > 0.0 {
                Some((current.saturating_sub(old) as f64 / wall * 100.0).min(1000.0))
            } else {
                None
            }
        });
        prev.usage_usec = Some(current);
        prev.at = Some(now);
        result
    });
    Metrics {
        cpu_percent: cpu,
        memory_bytes: memory,
        cpu_scope: cpu.map(|_| MeasurementScope::Cgroup),
        memory_scope: memory.map(|_| {
            if cgroup_memory.is_some() {
                MeasurementScope::Cgroup
            } else {
                MeasurementScope::Process
            }
        }),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn metrics_are_optional_and_bounded() {
        let m = sample();
        assert!(m.cpu_percent.is_none_or(|v| (0.0..=1000.0).contains(&v)));
        assert!(m.memory_bytes.is_none_or(|v| v > 0));
        assert_eq!(m.cpu_percent.is_some(), m.cpu_scope.is_some());
        assert_eq!(m.memory_bytes.is_some(), m.memory_scope.is_some());
    }
}
