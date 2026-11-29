use crate::{config::Settings, default_worker::DefaultWorkerService, manager::Manager};
use std::{
    io,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

static COMBINED_SERVICE_ACTIVE: AtomicBool = AtomicBool::new(false);

/// Owns both worker subsystems while keeping their state and process supervisors separate.
pub struct CombinedService {
    defaults: DefaultWorkerService,
    custom: Option<Arc<Manager>>,
    claimed: bool,
}

impl CombinedService {
    pub fn start(root: impl Into<PathBuf>, settings: &Settings) -> io::Result<Self> {
        Self::start_inner(root.into(), settings, None)
    }

    #[cfg(test)]
    fn start_with_tor_executable(
        root: impl Into<PathBuf>,
        settings: &Settings,
        executable: PathBuf,
    ) -> io::Result<Self> {
        Self::start_inner(root.into(), settings, Some(executable))
    }

    fn start_inner(
        root: PathBuf,
        settings: &Settings,
        tor_executable: Option<PathBuf>,
    ) -> io::Result<Self> {
        if COMBINED_SERVICE_ACTIVE
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "combined worker service already active",
            ));
        }

        let defaults = match tor_executable {
            #[cfg(test)]
            Some(executable) => DefaultWorkerService::start_without_xray_with_executable(
                &root, settings, executable,
            ),
            #[cfg(not(test))]
            Some(_) => {
                COMBINED_SERVICE_ACTIVE.store(false, Ordering::SeqCst);
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "custom Tor executable injection is test-only",
                ));
            }
            None => DefaultWorkerService::start_without_xray(&root, settings),
        };
        if !defaults.is_active() {
            COMBINED_SERVICE_ACTIVE.store(false, Ordering::SeqCst);
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "default worker service already active",
            ));
        }

        let custom = match Manager::load_without_xray(root) {
            Ok(manager) => {
                let manager = Arc::new(manager);
                manager.start();
                Some(manager)
            }
            Err(error) => {
                eprintln!("custom worker subsystem unavailable: {error}");
                None
            }
        };

        Ok(Self {
            defaults,
            custom,
            claimed: true,
        })
    }

    pub fn custom_manager(&self) -> Option<Arc<Manager>> {
        self.custom.as_ref().map(Arc::clone)
    }

    #[cfg(test)]
    pub fn default_manager(&self) -> &crate::default_worker::DefaultWorkerManager {
        self.defaults.manager()
    }

    pub fn shutdown(&mut self) -> io::Result<()> {
        if !self.claimed {
            return Ok(());
        }
        if let Some(manager) = &self.custom {
            manager.shutdown();
        }
        let result = self.defaults.shutdown();
        COMBINED_SERVICE_ACTIVE.store(false, Ordering::SeqCst);
        self.claimed = false;
        result
    }
}

impl Drop for CombinedService {
    fn drop(&mut self) {
        let _ = self.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::default_worker::{ConnectionMode, WorkerState, DEFAULT_SERVICE_TEST_LOCK};
    use std::fs;

    fn temp_root(label: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("chetor-combined-{label}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("config")).unwrap();
        root
    }

    fn disabled_defaults() -> Settings {
        let mut settings = Settings::default();
        settings.default_worker_direct_enabled = false;
        settings.default_worker_obfs4_enabled = false;
        settings.default_worker_snowflake_enabled = false;
        settings.default_worker_snowflake_amp_enabled = false;
        settings.default_worker_meek_enabled = false;
        settings
    }

    #[test]
    fn combined_lifecycle_is_independent_fails_over_and_persists() {
        let _guard = DEFAULT_SERVICE_TEST_LOCK.lock().unwrap();
        let root = temp_root("empty");
        let settings = disabled_defaults();
        let mut service = CombinedService::start(&root, &settings).unwrap();
        let custom = service.custom_manager().unwrap();
        assert!(custom.is_running());
        assert_eq!(custom.eligible_bridge_count(), 0);
        assert!(!custom.xray_enabled());
        assert!(!custom.xray_running());
        assert!(!service.defaults.xray_enabled());
        assert!(!service.defaults.xray_running());
        for mode in ConnectionMode::ALL {
            assert_eq!(
                service.default_manager().health(mode.id()).unwrap().state,
                WorkerState::Disabled
            );
        }
        assert!(CombinedService::start(&root, &settings).is_err());
        service.shutdown().unwrap();
        assert!(root.join("data/default-workers/rankings.tsv").exists());
        assert!(root
            .join("data/network-rankings/unknown/unknown.json")
            .exists());
        drop(custom);
        drop(service);
        let _ = fs::remove_dir_all(root);

        let root = temp_root("custom-failure");
        fs::write(
            root.join("config/chetor.toml"),
            "custom_serving_workers=4\ncustom_tester_workers=6\n",
        )
        .unwrap();
        let mut active_settings = disabled_defaults();
        active_settings.default_worker_direct_enabled = true;
        let executable = root.join("mock-tor");
        let marker = root.join("tor-started");
        fs::write(
            &executable,
            format!(
                "#!/bin/sh\necho started >> '{}'\nwhile :; do /bin/sleep 60; done\n",
                marker.display()
            ),
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&executable, fs::Permissions::from_mode(0o700)).unwrap();
        }
        let mut service =
            CombinedService::start_with_tor_executable(&root, &active_settings, executable)
                .unwrap();
        assert!(service.custom_manager().is_none());
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while !marker.exists() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(
            marker.exists(),
            "synthetic default Tor process did not start"
        );
        assert_eq!(
            service.default_manager().health("direct").unwrap().state,
            WorkerState::Starting
        );
        service.shutdown().unwrap();
        assert!(root.join("data/default-workers/rankings.tsv").exists());
        drop(service);
        let _ = fs::remove_dir_all(root);
    }
}
