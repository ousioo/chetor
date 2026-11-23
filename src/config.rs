use std::{fs, io, path::Path};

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
        Ok(())
    }
    pub fn as_toml(&self) -> String {
        format!("health_check_seconds = {}\nfailure_threshold = {}\nslow_latency_ms = {}\nexcellent_latency_ms = {}\nslow_checks_threshold = {}\nrecovery_success_checks = {}\nbootstrap_timeout_seconds = {}\nauto_remove_low_score = {}\nauto_remove_min_tests = {}\nauto_remove_below_score = {}\ntester_interval_seconds = {}\nbridge_cooldown_seconds = {}\nautomatic_rotation = {}\nselection_strategy = \"{}\"\n",self.health_check_seconds,self.failure_threshold,self.slow_latency_ms,self.excellent_latency_ms,self.slow_checks_threshold,self.recovery_success_checks,self.bootstrap_timeout_seconds,self.auto_remove_low_score,self.auto_remove_min_tests,self.auto_remove_below_score,self.tester_interval_seconds,self.bridge_cooldown_seconds,self.automatic_rotation,self.selection_strategy)
    }
}
pub fn save(path: &Path, s: &Settings) -> io::Result<()> {
    if let Some(p) = path.parent() {
        fs::create_dir_all(p)?;
    }
    let tmp = path.with_extension("toml.tmp");
    fs::write(&tmp, s.as_toml())?;
    fs::rename(tmp, path)
}
#[cfg(test)]
mod tests {
    use super::*;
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
}
