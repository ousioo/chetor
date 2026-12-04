use crate::destination_compatibility::parse_destinations as parse_compatibility_destinations;
use crate::network_health::parse_destinations;
use crate::network_identity::validate_explicit_id;
use std::{
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
};

// Every in-process configuration mutation uses the same lock, including mutations
// requested by different subsystem managers.
static CONFIG_WRITE_LOCK: Mutex<()> = Mutex::new(());
static CONFIG_CACHE: OnceLock<Mutex<HashMap<PathBuf, Settings>>> = OnceLock::new();

pub(crate) fn cached_settings(path: &Path) -> Option<Settings> {
    CONFIG_CACHE.get()?.lock().ok()?.get(path).cloned()
}

pub(crate) fn update_shared(path: &Path, body: &str) -> Result<Settings, String> {
    let _guard = CONFIG_WRITE_LOCK
        .lock()
        .map_err(|_| "configuration writer unavailable")?;
    let mut settings = Settings::load(path).map_err(|error| error.to_string())?;
    settings.update(body)?;
    let original = fs::read_to_string(path).map_err(|error| error.to_string())?;
    let generated = settings.as_toml();
    let mut values: Vec<(&str, &str, bool)> = generated
        .lines()
        .filter_map(|line| {
            line.split_once('=')
                .map(|(key, _)| (key.trim(), line, false))
        })
        .collect();
    let mut output = String::new();
    let mut root = true;
    for line in original.lines() {
        if line.trim_start().starts_with('[') && root {
            for (_, value, written) in &mut values {
                if !*written {
                    output.push_str(value);
                    output.push('\n');
                    *written = true;
                }
            }
            root = false;
        }
        let replacement = if root {
            line.split_once('=')
                .and_then(|(key, _)| values.iter_mut().find(|(known, _, _)| *known == key.trim()))
        } else {
            None
        };
        if let Some((_, value, written)) = replacement {
            output.push_str(value);
            *written = true;
        } else {
            output.push_str(line);
        }
        output.push('\n');
    }
    for (_, value, written) in values {
        if !written {
            output.push_str(value);
            output.push('\n');
        }
    }
    let tmp = path.with_extension("toml.tmp");
    fs::write(&tmp, output)
        .and_then(|_| fs::rename(&tmp, path))
        .map_err(|error| error.to_string())?;
    CONFIG_CACHE
        .get_or_init(Default::default)
        .lock()
        .map_err(|_| "configuration cache unavailable")?
        .insert(path.to_path_buf(), settings.clone());
    Ok(settings)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub health_check_seconds: u64,
    pub failure_threshold: u32,
    pub slow_latency_ms: u64,
    pub excellent_latency_ms: u64,
    pub slow_checks_threshold: u32,
    pub recovery_success_checks: u32,
    pub bootstrap_timeout_seconds: u64,
    pub auto_remove_low_score: bool,
    pub auto_remove_min_tests: u32,
    pub auto_remove_below_score: u8,
    pub tester_interval_seconds: u64,
    pub bridge_cooldown_seconds: u64,
    pub automatic_rotation: bool,
    pub selection_strategy: String,
    pub default_worker_direct_enabled: bool,
    pub default_worker_obfs4_enabled: bool,
    pub default_worker_snowflake_enabled: bool,
    pub default_worker_snowflake_amp_enabled: bool,
    pub default_worker_meek_enabled: bool,
    pub restart_cooldown_seconds: u64,
    pub custom_serving_workers: usize,
    pub custom_tester_workers: usize,
    pub network_identity_id: Option<String>,
    pub network_probe_destinations: String,
    pub bridge_compatibility_destinations: String,
    pub quarantine_retest_interval_seconds: u64,
    pub dns_query_timeout_seconds: u64,
    pub dns_resolution_timeout_seconds: u64,
    pub tor_socks_connect_timeout_seconds: u64,
    pub tor_socks_handshake_timeout_seconds: u64,
    pub worker_connectivity_probe_timeout_seconds: u64,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            health_check_seconds: 15,
            failure_threshold: 3,
            slow_latency_ms: 1500,
            excellent_latency_ms: 1000,
            slow_checks_threshold: 3,
            recovery_success_checks: 2,
            bootstrap_timeout_seconds: 300,
            auto_remove_low_score: true,
            auto_remove_min_tests: 5,
            auto_remove_below_score: 40,
            tester_interval_seconds: 5,
            bridge_cooldown_seconds: 1800,
            automatic_rotation: true,
            selection_strategy: "leastPing".into(),
            default_worker_direct_enabled: true,
            default_worker_obfs4_enabled: true,
            default_worker_snowflake_enabled: true,
            default_worker_snowflake_amp_enabled: true,
            default_worker_meek_enabled: true,
            restart_cooldown_seconds: 60,
            custom_serving_workers: 4,
            custom_tester_workers: 2,
            network_identity_id: None,
            network_probe_destinations: "1.1.1.1:443,8.8.8.8:443,9.9.9.9:443".into(),
            bridge_compatibility_destinations: String::new(),
            quarantine_retest_interval_seconds: 1800,
            dns_query_timeout_seconds: 30,
            dns_resolution_timeout_seconds: 60,
            tor_socks_connect_timeout_seconds: 30,
            tor_socks_handshake_timeout_seconds: 30,
            worker_connectivity_probe_timeout_seconds: 90,
        }
    }
}
impl Settings {
    pub fn load(path: &Path) -> io::Result<Self> {
        let mut s = Self::default();
        if !path.exists() {
            save(path, &s)?;
            return Ok(s);
        }
        let text = fs::read_to_string(path)?;
        for line in text.lines() {
            // Settings belong to the root table; later tables are unrelated data.
            if line.trim_start().starts_with('[') {
                break;
            }
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let v = v.trim().trim_matches('"');
            match k.trim() {
                "health_check_seconds" => {
                    if let Ok(x) = v.parse() {
                        s.health_check_seconds = x
                    }
                }
                "failure_threshold" => {
                    if let Ok(x) = v.parse() {
                        s.failure_threshold = x
                    }
                }
                "slow_latency_ms" => {
                    if let Ok(x) = v.parse() {
                        s.slow_latency_ms = x
                    }
                }
                "excellent_latency_ms" => {
                    if let Ok(x) = v.parse() {
                        s.excellent_latency_ms = x
                    }
                }
                "slow_checks_threshold" => {
                    if let Ok(x) = v.parse() {
                        s.slow_checks_threshold = x
                    }
                }
                "recovery_success_checks" => {
                    if let Ok(x) = v.parse() {
                        s.recovery_success_checks = x
                    }
                }
                "bootstrap_timeout_seconds" => {
                    if let Ok(x) = v.parse() {
                        s.bootstrap_timeout_seconds = x
                    }
                }
                "auto_remove_low_score" => {
                    if let Ok(x) = v.parse() {
                        s.auto_remove_low_score = x
                    }
                }
                "auto_remove_min_tests" => {
                    if let Ok(x) = v.parse() {
                        s.auto_remove_min_tests = x
                    }
                }
                "auto_remove_below_score" => {
                    if let Ok(x) = v.parse() {
                        s.auto_remove_below_score = x
                    }
                }
                "tester_interval_seconds" => {
                    if let Ok(x) = v.parse() {
                        s.tester_interval_seconds = x
                    }
                }
                "bridge_cooldown_seconds" => {
                    if let Ok(x) = v.parse() {
                        s.bridge_cooldown_seconds = x
                    }
                }
                "automatic_rotation" => {
                    if let Ok(x) = v.parse() {
                        s.automatic_rotation = x
                    }
                }
                "selection_strategy" => s.selection_strategy = v.into(),
                "default_worker_direct_enabled" => s.default_worker_direct_enabled = parse_bool(v)?,
                "default_worker_obfs4_enabled" => s.default_worker_obfs4_enabled = parse_bool(v)?,
                "default_worker_snowflake_enabled" => {
                    s.default_worker_snowflake_enabled = parse_bool(v)?
                }
                "default_worker_snowflake_amp_enabled" => {
                    s.default_worker_snowflake_amp_enabled = parse_bool(v)?
                }
                "default_worker_meek_enabled" => s.default_worker_meek_enabled = parse_bool(v)?,
                "restart_cooldown_seconds" => {
                    if let Ok(x) = v.parse() {
                        s.restart_cooldown_seconds = x;
                    }
                }
                "custom_serving_workers" => {
                    s.custom_serving_workers = v.parse().map_err(|_| {
                        io::Error::new(
                            io::ErrorKind::InvalidData,
                            "invalid custom serving worker count",
                        )
                    })?;
                }
                "custom_tester_workers" => {
                    s.custom_tester_workers = v.parse().map_err(|_| {
                        io::Error::new(
                            io::ErrorKind::InvalidData,
                            "invalid custom tester worker count",
                        )
                    })?;
                }
                "network_identity_id" => {
                    if v.is_empty() {
                        s.network_identity_id = None;
                    } else {
                        validate_explicit_id(v)
                            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
                        s.network_identity_id = Some(v.to_string());
                    }
                }
                "network_probe_destinations" => {
                    parse_destinations(v)
                        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
                    s.network_probe_destinations = v.to_string();
                }
                "bridge_compatibility_destinations" => {
                    parse_compatibility_destinations(v)
                        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
                    s.bridge_compatibility_destinations = v.to_string();
                }
                "quarantine_retest_interval_seconds" => {
                    s.quarantine_retest_interval_seconds = v.parse().map_err(|_| {
                        io::Error::new(
                            io::ErrorKind::InvalidData,
                            "invalid quarantine retest interval",
                        )
                    })?;
                }
                "dns_query_timeout_seconds" => {
                    s.dns_query_timeout_seconds = parse_timeout(v, "DNS query timeout")?
                }
                "dns_resolution_timeout_seconds" => {
                    s.dns_resolution_timeout_seconds = parse_timeout(v, "DNS resolution timeout")?
                }
                "tor_socks_connect_timeout_seconds" => {
                    s.tor_socks_connect_timeout_seconds =
                        parse_timeout(v, "Tor SOCKS connect timeout")?
                }
                "tor_socks_handshake_timeout_seconds" => {
                    s.tor_socks_handshake_timeout_seconds =
                        parse_timeout(v, "Tor SOCKS handshake timeout")?
                }
                "worker_connectivity_probe_timeout_seconds" => {
                    s.worker_connectivity_probe_timeout_seconds =
                        parse_timeout(v, "worker probe timeout")?
                }
                _ => {}
            }
        }
        s.validate()
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        Ok(s)
    }
    pub fn update(&mut self, body: &str) -> Result<(), String> {
        let mut next = self.clone();
        for line in body.lines() {
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let v = v.trim().trim_matches('"');
            match k.trim() {
                "health_check_seconds" => {
                    next.health_check_seconds = v.parse().map_err(|_| "invalid health interval")?
                }
                "failure_threshold" => {
                    next.failure_threshold = v.parse().map_err(|_| "invalid failure threshold")?
                }
                "slow_latency_ms" => {
                    next.slow_latency_ms = v.parse().map_err(|_| "invalid latency threshold")?
                }
                "excellent_latency_ms" => {
                    next.excellent_latency_ms = v
                        .parse()
                        .map_err(|_| "invalid excellent latency threshold")?
                }
                "slow_checks_threshold" => {
                    next.slow_checks_threshold =
                        v.parse().map_err(|_| "invalid slow-check threshold")?
                }
                "recovery_success_checks" => {
                    next.recovery_success_checks =
                        v.parse().map_err(|_| "invalid recovery-check threshold")?
                }
                "bootstrap_timeout_seconds" => {
                    next.bootstrap_timeout_seconds =
                        v.parse().map_err(|_| "invalid bootstrap timeout")?
                }
                "auto_remove_low_score" => {
                    next.auto_remove_low_score = v.parse().map_err(|_| "invalid removal toggle")?
                }
                "auto_remove_min_tests" => {
                    next.auto_remove_min_tests =
                        v.parse().map_err(|_| "invalid minimum test count")?
                }
                "auto_remove_below_score" => {
                    next.auto_remove_below_score = v.parse().map_err(|_| "invalid removal score")?
                }
                "tester_interval_seconds" => {
                    next.tester_interval_seconds =
                        v.parse().map_err(|_| "invalid tester interval")?
                }
                "bridge_cooldown_seconds" => {
                    next.bridge_cooldown_seconds = v.parse().map_err(|_| "invalid cooldown")?
                }
                "automatic_rotation" => {
                    next.automatic_rotation = v.parse().map_err(|_| "invalid rotation toggle")?
                }
                "selection_strategy" => next.selection_strategy = v.into(),
                "default_worker_direct_enabled" => {
                    next.default_worker_direct_enabled =
                        v.parse().map_err(|_| "invalid direct worker toggle")?
                }
                "default_worker_obfs4_enabled" => {
                    next.default_worker_obfs4_enabled =
                        v.parse().map_err(|_| "invalid obfs4 worker toggle")?
                }
                "default_worker_snowflake_enabled" => {
                    next.default_worker_snowflake_enabled =
                        v.parse().map_err(|_| "invalid snowflake worker toggle")?
                }
                "default_worker_snowflake_amp_enabled" => {
                    next.default_worker_snowflake_amp_enabled = v
                        .parse()
                        .map_err(|_| "invalid snowflake AMP worker toggle")?
                }
                "default_worker_meek_enabled" => {
                    next.default_worker_meek_enabled =
                        v.parse().map_err(|_| "invalid meek worker toggle")?
                }
                "restart_cooldown_seconds" => {
                    next.restart_cooldown_seconds =
                        v.parse().map_err(|_| "invalid restart cooldown")?
                }
                "custom_serving_workers" => {
                    next.custom_serving_workers = v
                        .parse()
                        .map_err(|_| "invalid custom serving worker count")?
                }
                "custom_tester_workers" => {
                    next.custom_tester_workers = v
                        .parse()
                        .map_err(|_| "invalid custom tester worker count")?
                }
                "network_identity_id" => {
                    if v.is_empty() {
                        next.network_identity_id = None;
                    } else {
                        validate_explicit_id(v)?;
                        next.network_identity_id = Some(v.to_string());
                    }
                }
                "network_probe_destinations" => {
                    parse_destinations(v)?;
                    next.network_probe_destinations = v.to_string();
                }
                "bridge_compatibility_destinations" => {
                    parse_compatibility_destinations(v)?;
                    next.bridge_compatibility_destinations = v.to_string();
                }
                "quarantine_retest_interval_seconds" => {
                    next.quarantine_retest_interval_seconds = v
                        .parse()
                        .map_err(|_| "invalid quarantine retest interval")?;
                }
                "dns_query_timeout_seconds" => {
                    next.dns_query_timeout_seconds =
                        v.parse().map_err(|_| "invalid DNS query timeout")?
                }
                "dns_resolution_timeout_seconds" => {
                    next.dns_resolution_timeout_seconds =
                        v.parse().map_err(|_| "invalid DNS resolution timeout")?
                }
                "tor_socks_connect_timeout_seconds" => {
                    next.tor_socks_connect_timeout_seconds =
                        v.parse().map_err(|_| "invalid Tor SOCKS connect timeout")?
                }
                "tor_socks_handshake_timeout_seconds" => {
                    next.tor_socks_handshake_timeout_seconds = v
                        .parse()
                        .map_err(|_| "invalid Tor SOCKS handshake timeout")?
                }
                "worker_connectivity_probe_timeout_seconds" => {
                    next.worker_connectivity_probe_timeout_seconds =
                        v.parse().map_err(|_| "invalid worker probe timeout")?
                }
                _ => return Err(format!("unknown setting: {}", k.trim())),
            }
        }
        next.validate()?;
        *self = next;
        Ok(())
    }
    fn validate(&self) -> Result<(), String> {
        if !(5..=3600).contains(&self.health_check_seconds) {
            return Err("health interval must be 5..3600 seconds".into());
        }
        if !(1..=20).contains(&self.failure_threshold) {
            return Err("failure threshold must be 1..20".into());
        }
        if !(100..=60000).contains(&self.slow_latency_ms) {
            return Err("latency threshold must be 100..60000 ms".into());
        }
        if !(100..=self.slow_latency_ms).contains(&self.excellent_latency_ms) {
            return Err("excellent latency threshold must be at least 100 ms and no greater than slow threshold".into());
        }
        if !(1..=10).contains(&self.slow_checks_threshold)
            || !(1..=10).contains(&self.recovery_success_checks)
        {
            return Err("reliability check thresholds must be 1..10".into());
        }
        if !(30..=3600).contains(&self.bootstrap_timeout_seconds) {
            return Err("bootstrap timeout must be 30..3600 seconds".into());
        }
        if !(3..=100).contains(&self.auto_remove_min_tests) || self.auto_remove_below_score > 100 {
            return Err("automatic removal requires 3..100 tests and score 0..100".into());
        }
        if !(5..=86400).contains(&self.tester_interval_seconds) {
            return Err("tester interval must be 5..86400 seconds".into());
        }
        if self.selection_strategy != "leastPing" && self.selection_strategy != "leastLoad" {
            return Err("selection strategy must be leastPing or leastLoad".into());
        }
        if !(1..=3600).contains(&self.restart_cooldown_seconds) {
            return Err("restart cooldown must be 1..3600 seconds".into());
        }
        if !(1..=10).contains(&self.custom_serving_workers) {
            return Err("custom serving workers must be 1..10".into());
        }
        if self.custom_tester_workers > 5 {
            return Err("custom tester workers must be 0..5".into());
        }
        if let Some(identity) = &self.network_identity_id {
            validate_explicit_id(identity)?;
        }
        parse_destinations(&self.network_probe_destinations)?;
        parse_compatibility_destinations(&self.bridge_compatibility_destinations)?;
        if !(1..=86_400).contains(&self.quarantine_retest_interval_seconds) {
            return Err("quarantine retest interval must be 1..=86400 seconds".into());
        }
        if !(1..=60).contains(&self.dns_query_timeout_seconds)
            || !(1..=120).contains(&self.dns_resolution_timeout_seconds)
            || self.dns_resolution_timeout_seconds < self.dns_query_timeout_seconds
            || !(1..=120).contains(&self.tor_socks_connect_timeout_seconds)
            || !(1..=120).contains(&self.tor_socks_handshake_timeout_seconds)
            || !(1..=180).contains(&self.worker_connectivity_probe_timeout_seconds)
        {
            return Err(
                "DNS, Tor SOCKS, and worker probe timeouts exceed their valid bounds".into(),
            );
        }
        Ok(())
    }
    pub fn as_toml(&self) -> String {
        format!("health_check_seconds = {}\nfailure_threshold = {}\nslow_latency_ms = {}\nexcellent_latency_ms = {}\nslow_checks_threshold = {}\nrecovery_success_checks = {}\nbootstrap_timeout_seconds = {}\nauto_remove_low_score = {}\nauto_remove_min_tests = {}\nauto_remove_below_score = {}\ntester_interval_seconds = {}\nbridge_cooldown_seconds = {}\nautomatic_rotation = {}\nselection_strategy = \"{}\"\ndefault_worker_direct_enabled = {}\ndefault_worker_obfs4_enabled = {}\ndefault_worker_snowflake_enabled = {}\ndefault_worker_snowflake_amp_enabled = {}\ndefault_worker_meek_enabled = {}\nrestart_cooldown_seconds = {}\ncustom_serving_workers = {}\ncustom_tester_workers = {}\nnetwork_identity_id = \"{}\"\nnetwork_probe_destinations = \"{}\"\nbridge_compatibility_destinations = \"{}\"\nquarantine_retest_interval_seconds = {}\ndns_query_timeout_seconds = {}\ndns_resolution_timeout_seconds = {}\ntor_socks_connect_timeout_seconds = {}\ntor_socks_handshake_timeout_seconds = {}\nworker_connectivity_probe_timeout_seconds = {}\n",self.health_check_seconds,self.failure_threshold,self.slow_latency_ms,self.excellent_latency_ms,self.slow_checks_threshold,self.recovery_success_checks,self.bootstrap_timeout_seconds,self.auto_remove_low_score,self.auto_remove_min_tests,self.auto_remove_below_score,self.tester_interval_seconds,self.bridge_cooldown_seconds,self.automatic_rotation,self.selection_strategy,self.default_worker_direct_enabled,self.default_worker_obfs4_enabled,self.default_worker_snowflake_enabled,self.default_worker_snowflake_amp_enabled,self.default_worker_meek_enabled,self.restart_cooldown_seconds,self.custom_serving_workers,self.custom_tester_workers,self.network_identity_id.as_deref().unwrap_or(""),self.network_probe_destinations,self.bridge_compatibility_destinations,self.quarantine_retest_interval_seconds,self.dns_query_timeout_seconds,self.dns_resolution_timeout_seconds,self.tor_socks_connect_timeout_seconds,self.tor_socks_handshake_timeout_seconds,self.worker_connectivity_probe_timeout_seconds)
    }
}
fn parse_timeout(value: &str, label: &str) -> io::Result<u64> {
    value
        .parse()
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, format!("invalid {label}")))
}
pub fn save(path: &Path, s: &Settings) -> io::Result<()> {
    if let Some(p) = path.parent() {
        fs::create_dir_all(p)?;
    }
    let tmp = path.with_extension("toml.tmp");
    fs::write(&tmp, s.as_toml())?;
    fs::rename(tmp, path)
}
fn parse_bool(value: &str) -> io::Result<bool> {
    value
        .parse()
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "invalid default worker toggle"))
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_writer_preserves_root_values_when_section_has_same_key() {
        let root =
            std::env::temp_dir().join(format!("chetor-settings-section-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let path = root.join("chetor.toml");
        fs::write(
            &path,
            "health_check_seconds = 15\n[unrelated]\nhealth_check_seconds = 35\n",
        )
        .unwrap();
        update_shared(&path, "default_worker_direct_enabled=false").unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("health_check_seconds = 15\n"));
        assert!(text.contains("[unrelated]\nhealth_check_seconds = 35\n"));
        assert_eq!(Settings::load(&path).unwrap().health_check_seconds, 15);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn shared_writer_preserves_unrelated_values_during_concurrent_updates() {
        use std::sync::{Arc, Barrier};
        let root =
            std::env::temp_dir().join(format!("chetor-config-shared-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let path = root.join("chetor.toml");
        fs::write(
            &path,
            "# retained\ncustom_value = \"retained\"\nhealth_check_seconds = 15\n",
        )
        .unwrap();
        let barrier = Arc::new(Barrier::new(3));
        let threads: Vec<_> = [
            "health_check_seconds=25",
            "default_worker_direct_enabled=false",
        ]
        .into_iter()
        .map(|body| {
            let barrier = Arc::clone(&barrier);
            let path = path.clone();
            std::thread::spawn(move || {
                barrier.wait();
                update_shared(&path, body).unwrap();
            })
        })
        .collect();
        barrier.wait();
        for thread in threads {
            thread.join().unwrap();
        }
        let settings = Settings::load(&path).unwrap();
        assert_eq!(settings.health_check_seconds, 25);
        assert!(!settings.default_worker_direct_enabled);
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("# retained\ncustom_value = \"retained\""));
        assert!(update_shared(&path, "health_check_seconds=0").is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), text);
        let _ = fs::remove_dir_all(root);
    }
    #[test]
    fn rejects_invalid_and_roundtrips() {
        let p = std::env::temp_dir().join(format!("chetor-settings-{}.toml", std::process::id()));
        let mut s = Settings::default();
        s.update("health_check_seconds=25\nautomatic_rotation=false")
            .unwrap();
        save(&p, &s).unwrap();
        assert_eq!(Settings::load(&p).unwrap(), s);
        assert!(s.update("failure_threshold=0").is_err());
        let _ = fs::remove_file(p);
    }

    #[test]
    fn network_deadline_defaults_validate_and_persist() {
        let path =
            std::env::temp_dir().join(format!("chetor-timeouts-{}.toml", std::process::id()));
        let mut settings = Settings::default();
        assert_eq!(settings.dns_query_timeout_seconds, 30);
        assert_eq!(settings.dns_resolution_timeout_seconds, 60);
        assert_eq!(settings.tor_socks_connect_timeout_seconds, 30);
        assert_eq!(settings.tor_socks_handshake_timeout_seconds, 30);
        assert_eq!(settings.worker_connectivity_probe_timeout_seconds, 90);
        settings.update("dns_query_timeout_seconds=45\ndns_resolution_timeout_seconds=60\ntor_socks_connect_timeout_seconds=60\ntor_socks_handshake_timeout_seconds=60\nworker_connectivity_probe_timeout_seconds=120").unwrap();
        save(&path, &settings).unwrap();
        assert_eq!(Settings::load(&path).unwrap(), settings);
        for invalid in [
            "dns_query_timeout_seconds=0",
            "dns_query_timeout_seconds=61",
            "dns_resolution_timeout_seconds=30",
            "dns_resolution_timeout_seconds=121",
            "tor_socks_connect_timeout_seconds=121",
            "tor_socks_handshake_timeout_seconds=121",
            "worker_connectivity_probe_timeout_seconds=181",
        ] {
            assert!(settings.update(invalid).is_err(), "accepted {invalid}");
        }
        fs::write(&path, "dns_query_timeout_seconds=bad\n").unwrap();
        assert_eq!(
            Settings::load(&path).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        let _ = fs::remove_file(path);
    }

    #[test]
    fn default_workers_power_settings_default_and_update_independently() {
        let mut s = Settings::default();
        assert!(
            s.default_worker_direct_enabled
                && s.default_worker_obfs4_enabled
                && s.default_worker_snowflake_enabled
                && s.default_worker_snowflake_amp_enabled
                && s.default_worker_meek_enabled
        );
        s.update("default_worker_obfs4_enabled=false\ndefault_worker_meek_enabled=false")
            .unwrap();
        assert!(!s.default_worker_obfs4_enabled && !s.default_worker_meek_enabled);
        assert!(
            s.default_worker_direct_enabled
                && s.default_worker_snowflake_enabled
                && s.default_worker_snowflake_amp_enabled
        );
        s.update("default_worker_obfs4_enabled=true").unwrap();
        assert!(s.default_worker_obfs4_enabled);
        assert!(!s.default_worker_meek_enabled);
    }

    #[test]
    fn worker_power_roundtrip_old_config_and_invalid_boolean() {
        let p =
            std::env::temp_dir().join(format!("chetor-settings-power-{}.toml", std::process::id()));
        fs::write(
            &p,
            "health_check_seconds = 25\nautomatic_rotation = false\n",
        )
        .unwrap();
        let mut settings = Settings::load(&p).unwrap();
        assert_eq!(settings.health_check_seconds, 25);
        assert!(!settings.automatic_rotation);
        assert!(settings.default_worker_direct_enabled && settings.default_worker_meek_enabled);
        settings
            .update(
                "default_worker_direct_enabled=false\ndefault_worker_snowflake_amp_enabled=false",
            )
            .unwrap();
        save(&p, &settings).unwrap();
        let loaded = Settings::load(&p).unwrap();
        assert_eq!(loaded, settings);
        assert_eq!(loaded.health_check_seconds, 25);
        assert!(!loaded.automatic_rotation);
        fs::write(&p, "default_worker_direct_enabled=perhaps\n").unwrap();
        assert_eq!(
            Settings::load(&p).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        assert!(settings
            .update("default_worker_meek_enabled=perhaps")
            .is_err());
        let _ = fs::remove_file(p);
    }

    #[test]
    fn custom_worker_counts_default_persist_and_support_legacy_configs() {
        let p =
            std::env::temp_dir().join(format!("chetor-worker-counts-{}.toml", std::process::id()));
        fs::write(&p, "health_check_seconds = 25\n").unwrap();
        let mut settings = Settings::load(&p).unwrap();
        assert_eq!(
            (
                settings.custom_serving_workers,
                settings.custom_tester_workers
            ),
            (4, 2)
        );
        settings
            .update("custom_serving_workers=1\ncustom_tester_workers=0")
            .unwrap();
        save(&p, &settings).unwrap();
        assert_eq!(Settings::load(&p).unwrap(), settings);
        settings
            .update("custom_serving_workers=10\ncustom_tester_workers=5")
            .unwrap();
        assert_eq!(
            (
                settings.custom_serving_workers,
                settings.custom_tester_workers
            ),
            (10, 5)
        );
        for invalid in [
            "custom_serving_workers=0",
            "custom_serving_workers=11",
            "custom_serving_workers=no",
            "custom_tester_workers=6",
            "custom_tester_workers=no",
        ] {
            assert!(settings.update(invalid).is_err(), "accepted {invalid}");
        }
        fs::write(&p, "custom_tester_workers=6\n").unwrap();
        assert!(Settings::load(&p).is_err());
        let _ = fs::remove_file(p);
    }

    #[test]
    fn explicit_network_identity_persists_and_legacy_files_default_to_unknown() {
        let p = std::env::temp_dir().join(format!("chetor-network-id-{}.toml", std::process::id()));
        fs::write(&p, "health_check_seconds=25\n").unwrap();
        let mut settings = Settings::load(&p).unwrap();
        assert_eq!(settings.network_identity_id, None);
        settings
            .update("network_identity_id=home-fiber-2026")
            .unwrap();
        save(&p, &settings).unwrap();
        assert_eq!(
            Settings::load(&p).unwrap().network_identity_id.as_deref(),
            Some("home-fiber-2026")
        );
        assert!(settings
            .update("network_identity_id=not a valid id")
            .is_err());
        assert_eq!(
            settings.network_identity_id.as_deref(),
            Some("home-fiber-2026")
        );
        settings.update("network_identity_id=").unwrap();
        assert_eq!(settings.network_identity_id, None);
        fs::write(&p, "network_identity_id=invalid id\n").unwrap();
        assert_eq!(
            Settings::load(&p).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        let _ = fs::remove_file(p);
    }

    #[test]
    fn network_probe_destinations_persist_and_reject_unsafe_or_ambiguous_values() {
        let p =
            std::env::temp_dir().join(format!("chetor-network-probes-{}.toml", std::process::id()));
        let mut settings = Settings::default();
        settings
            .update("network_probe_destinations=192.0.2.10:443,198.51.100.11:8443")
            .unwrap();
        save(&p, &settings).unwrap();
        assert_eq!(Settings::load(&p).unwrap(), settings);
        assert!(settings
            .update("network_probe_destinations=example.org:443,198.51.100.11:8443")
            .is_err());
        assert!(settings
            .update("network_probe_destinations=192.0.2.10:443")
            .is_err());
        fs::write(
            &p,
            "network_probe_destinations = \"example.org:443,198.51.100.11:8443\"\n",
        )
        .unwrap();
        assert_eq!(
            Settings::load(&p).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        let _ = fs::remove_file(p);
    }

    #[test]
    fn bridge_compatibility_destinations_persist_and_reject_credentials() {
        let p = std::env::temp_dir().join(format!(
            "chetor-compatibility-destinations-{}.toml",
            std::process::id()
        ));
        let mut settings = Settings::default();
        settings
            .update(
                "bridge_compatibility_destinations=https://example.net/check,http://example.org/",
            )
            .unwrap();
        save(&p, &settings).unwrap();
        assert_eq!(Settings::load(&p).unwrap(), settings);
        assert!(settings
            .update("bridge_compatibility_destinations=https://user:pass@example.net/")
            .is_err());
        let _ = fs::remove_file(p);
    }

    #[test]
    fn quarantine_retest_interval_defaults_persists_and_validates() {
        let p = std::env::temp_dir().join(format!(
            "chetor-quarantine-interval-{}.toml",
            std::process::id()
        ));
        let mut settings = Settings::default();
        assert_eq!(settings.quarantine_retest_interval_seconds, 1800);
        settings
            .update("quarantine_retest_interval_seconds=7200")
            .unwrap();
        save(&p, &settings).unwrap();
        assert_eq!(Settings::load(&p).unwrap(), settings);
        assert!(settings
            .update("quarantine_retest_interval_seconds=0")
            .is_err());
        assert!(settings
            .update("quarantine_retest_interval_seconds=86401")
            .is_err());
        let _ = fs::remove_file(p);
    }
}
