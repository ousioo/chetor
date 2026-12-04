#[cfg(test)]
use crate::network_health;
use crate::{
    config::Settings,
    default_worker::{self, DefaultWorkerManager, DefaultWorkerService},
    manager::Manager,
    network_health::NetworkHealthSource,
    serving::EligibleServingWorker,
};
use std::{
    io,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread::{self, JoinHandle},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

static COMBINED_SERVICE_ACTIVE: AtomicBool = AtomicBool::new(false);

/// Snapshots are collected independently and are not globally atomic.
#[derive(Clone, Debug)]
pub(crate) struct CombinedManagementSnapshot {
    pub gateway: SharedGatewaySnapshot,
    pub default_workers: Vec<DefaultManagedWorker>,
    pub custom_workers: Option<Vec<CustomManagedWorker>>,
    pub direct_network_health: crate::network_health::NetworkHealthTracker,
    pub resources: crate::metrics::Metrics,
    /// Validated metadata captured at facade creation; reachability is not measured.
    pub configured_listeners: Option<Vec<crate::xray::ConfiguredListener>>,
}

#[derive(Clone, Debug)]
pub(crate) struct DefaultManagedWorker {
    pub worker: crate::default_worker::DefaultWorkerSnapshot,
    pub reconciled_eligibility: Option<bool>,
}

#[derive(Clone, Debug)]
pub(crate) struct CustomManagedWorker {
    pub worker: crate::manager::CustomWorkerSnapshot,
    pub reconciled_eligibility: Option<bool>,
}

#[derive(Clone)]
pub(crate) struct CombinedManagementFacade {
    defaults: Arc<DefaultWorkerManager>,
    custom: Option<Arc<Manager>>,
    gateway: SharedGatewayStatus,
    vless_controller: Option<Arc<Mutex<SharedXrayController>>>,
    listeners: Option<Vec<crate::xray::ConfiguredListener>>,
    pub(crate) notifier: Arc<crate::revision::RevisionNotifier>,
    pub(crate) subscriptions: Arc<std::sync::atomic::AtomicUsize>,
}

impl CombinedManagementFacade {
    pub(crate) fn vless_client(
        &self,
        options: &serde_json::Value,
    ) -> Result<serde_json::Value, &'static str> {
        let controller = self
            .vless_controller
            .as_ref()
            .ok_or("unavailable")?
            .lock()
            .map_err(|_| "unavailable")?;
        let path = if controller.selection.is_some() {
            &controller.output
        } else {
            return Err("unavailable");
        };
        let config = crate::vless::parse_unique(&std::fs::read(path).map_err(|_| "unavailable")?)
            .map_err(|_| "unavailable")?;
        let mut result = crate::vless::client(&config, options)?;
        result["gateway_process"] = serde_json::json!(if controller.child.is_some() {
            "handle_present"
        } else {
            "stopped"
        });
        Ok(result)
    }

    pub(crate) fn rotate_vless(&self) -> Result<(), &'static str> {
        let mut controller = self
            .vless_controller
            .as_ref()
            .ok_or("unavailable")?
            .lock()
            .map_err(|_| "unavailable")?;
        controller.rotate_vless()?;
        let _ = self.notifier.notify();
        Ok(())
    }

    pub(crate) fn settings_snapshot(&self) -> Option<(Settings, Settings, Settings, Settings)> {
        let custom = self.custom.as_ref()?;
        let (live, initial_custom) = custom.settings_snapshot();
        let configured = crate::config::cached_settings(&custom.root.join("config/chetor.toml"))
            .unwrap_or_else(|| live.clone());
        Some((
            configured,
            live,
            initial_custom,
            self.defaults.initial_settings(),
        ))
    }

    pub(crate) fn update_settings(&self, body: &str) -> Result<(), String> {
        let custom = self.custom.as_ref().ok_or("custom settings unavailable")?;
        custom.update_settings(body)?;
        let _ = self.notifier.notify();
        Ok(())
    }

    pub(crate) fn set_default_power(&self, id: &str, enabled: bool) -> Result<(), String> {
        self.defaults.set_power(id, enabled)
    }

    #[cfg(test)]
    pub(crate) fn test_facade(manager: Arc<Manager>) -> Self {
        Self {
            defaults: Arc::new(DefaultWorkerManager::new(
                &manager.root,
                &Settings::default(),
            )),
            custom: Some(manager),
            gateway: SharedGatewayStatus::default(),
            vless_controller: None,
            listeners: None,
            notifier: Arc::new(crate::revision::RevisionNotifier::new()),
            subscriptions: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
        }
    }
    pub(crate) fn snapshot(&self) -> CombinedManagementSnapshot {
        self.snapshot_after_gateway(self.gateway.snapshot())
    }

    #[cfg(test)]
    pub(crate) fn snapshot_with_hook(
        &self,
        after_gateway: impl FnOnce(),
    ) -> CombinedManagementSnapshot {
        let gateway = self.gateway.snapshot();
        after_gateway();
        self.snapshot_after_gateway(gateway)
    }

    fn snapshot_after_gateway(&self, gateway: SharedGatewaySnapshot) -> CombinedManagementSnapshot {
        use crate::serving::WorkerSubsystem;
        let eligibility = |subsystem, id: &str| {
            gateway.eligible_workers.as_ref().map(|workers| {
                workers
                    .iter()
                    .any(|worker| worker.subsystem == subsystem && worker.id == id)
            })
        };
        let configured = self
            .custom
            .as_ref()
            .map(|manager| manager.configured_default_power());
        let default_workers = self
            .defaults
            .worker_snapshots()
            .into_iter()
            .enumerate()
            .map(|(i, mut worker)| {
                worker.configured_enabled = worker.configured_enabled.or_else(|| {
                    configured
                        .as_ref()
                        .and_then(|values| values.get(i).copied())
                });
                let reconciled_eligibility = eligibility(WorkerSubsystem::Default, worker.id);
                DefaultManagedWorker {
                    worker,
                    reconciled_eligibility,
                }
            })
            .collect();
        let custom_workers = self.custom.as_ref().map(|manager| {
            manager
                .worker_snapshots()
                .into_iter()
                .map(|worker| {
                    let reconciled_eligibility = if worker.role == "tester" {
                        Some(false)
                    } else {
                        eligibility(WorkerSubsystem::Custom, &worker.id.to_string())
                    };
                    CustomManagedWorker {
                        worker,
                        reconciled_eligibility,
                    }
                })
                .collect()
        });
        let direct_network_health = match &self.custom {
            Some(manager) => manager.network_health_snapshot(),
            None => self.defaults.network_health_snapshot(),
        };
        let resources = crate::metrics::sample_management();
        CombinedManagementSnapshot {
            gateway,
            default_workers,
            custom_workers,
            direct_network_health,
            resources,
            configured_listeners: self.listeners.clone(),
        }
    }
}

/// A point-in-time report produced by the existing reconciliation loop.
/// A successful selection is unknown until reconciliation has succeeded.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct SharedGatewaySnapshot {
    pub observed_at: Option<u64>,
    pub reconciliation: ReconciliationState,
    pub xray_process: XrayProcessState,
    pub eligible_workers: Option<Vec<GatewayWorkerIdentity>>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ReconciliationState {
    #[default]
    Unknown,
    Succeeded,
    Failed,
    Stopped,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum XrayProcessState {
    #[default]
    Unknown,
    Stopped,
    /// A process handle exists; liveness and listener reachability are not asserted.
    HandlePresent,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GatewayWorkerIdentity {
    pub subsystem: crate::serving::WorkerSubsystem,
    pub id: String,
}

#[derive(Clone, Default)]
pub(crate) struct SharedGatewayStatus(Arc<Mutex<SharedGatewaySnapshot>>);

impl SharedGatewayStatus {
    pub(crate) fn snapshot(&self) -> SharedGatewaySnapshot {
        self.0.lock().unwrap().clone()
    }

    fn publish(&self, controller: &SharedXrayController, state: ReconciliationState) -> bool {
        let snapshot = SharedGatewaySnapshot {
            observed_at: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .ok()
                .map(|d| d.as_secs()),
            reconciliation: state,
            xray_process: if controller.child.is_some() {
                XrayProcessState::HandlePresent
            } else {
                XrayProcessState::Stopped
            },
            eligible_workers: (if state == ReconciliationState::Succeeded {
                controller.selection.as_ref()
            } else {
                None
            })
            .map(|workers| {
                workers
                    .iter()
                    .map(|worker| GatewayWorkerIdentity {
                        subsystem: worker.subsystem,
                        id: worker.id.clone(),
                    })
                    .collect()
            }),
        };
        let mut current = self.0.lock().unwrap();
        let changed = current.reconciliation != snapshot.reconciliation
            || current.xray_process != snapshot.xray_process
            || current.eligible_workers != snapshot.eligible_workers;
        *current = snapshot;
        changed
    }
}

/// Owns both worker subsystems while keeping their state and process supervisors separate.
pub struct CombinedService {
    defaults: DefaultWorkerService,
    custom: Option<Arc<Manager>>,
    shared_xray: SharedXrayService,
    management: CombinedManagementFacade,
    notifier: Arc<crate::revision::RevisionNotifier>,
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

        let custom = match Manager::load_without_xray(root.clone()) {
            Ok(manager) => Some(Arc::new(manager)),
            Err(error) => {
                eprintln!("custom worker subsystem unavailable: {error}");
                None
            }
        };
        let health_source: Option<NetworkHealthSource> = custom.as_ref().map(|manager| {
            let manager = Arc::clone(manager);
            Arc::new(move || manager.network_health_snapshot()) as NetworkHealthSource
        });
        let defaults = match tor_executable {
            #[cfg(test)]
            Some(executable) => match health_source {
                Some(source) => {
                    DefaultWorkerService::start_without_xray_with_executable_and_network_health(
                        &root, settings, executable, source,
                    )
                }
                None => DefaultWorkerService::start_without_xray_with_executable(
                    &root, settings, executable,
                ),
            },
            #[cfg(not(test))]
            Some(_) => {
                COMBINED_SERVICE_ACTIVE.store(false, Ordering::SeqCst);
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "custom Tor executable injection is test-only",
                ));
            }
            None => match health_source {
                Some(source) => DefaultWorkerService::start_without_xray_with_network_health(
                    &root, settings, source,
                ),
                None => DefaultWorkerService::start_without_xray(&root, settings),
            },
        };
        if !defaults.is_active() {
            COMBINED_SERVICE_ACTIVE.store(false, Ordering::SeqCst);
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "default worker service already active",
            ));
        }

        if let Some(manager) = &custom {
            manager.start();
        }
        let default_manager = defaults.manager_arc();
        let xray_binary = default_manager.xray_executable().to_path_buf();
        let listeners = std::fs::read_to_string(root.join("config/xray.json"))
            .ok()
            .and_then(|text| {
                crate::xray::configured_listeners(
                    &text,
                    crate::xray::InboundValidationPolicy::from_deployment_environment(),
                )
                .ok()
            });
        let notifier = Arc::new(crate::revision::RevisionNotifier::new());
        default_manager.attach_revision_notifier(Arc::clone(&notifier));
        if let Some(manager) = &custom {
            manager.attach_revision_notifier(Arc::clone(&notifier));
        }
        let shared_xray = SharedXrayService::start(
            Arc::clone(&default_manager),
            custom.as_ref().map(Arc::clone),
            root,
            xray_binary,
            Arc::clone(&notifier),
        );

        let management = CombinedManagementFacade {
            defaults: default_manager,
            custom: custom.clone(),
            gateway: shared_xray.status.clone(),
            vless_controller: Some(Arc::clone(&shared_xray.controller)),
            listeners,
            notifier: Arc::clone(&notifier),
            subscriptions: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
        };

        Ok(Self {
            defaults,
            custom,
            shared_xray,
            management,
            notifier,
            claimed: true,
        })
    }

    pub(crate) fn management_facade(&self) -> CombinedManagementFacade {
        self.management.clone()
    }

    pub fn custom_manager(&self) -> Option<Arc<Manager>> {
        self.custom.as_ref().map(Arc::clone)
    }

    #[allow(dead_code)]
    pub(crate) fn gateway_status(&self) -> SharedGatewayStatus {
        self.shared_xray.status.clone()
    }

    #[cfg(test)]
    pub fn default_manager(&self) -> &crate::default_worker::DefaultWorkerManager {
        self.defaults.manager()
    }

    pub fn shutdown(&mut self) -> io::Result<()> {
        if !self.claimed {
            return Ok(());
        }
        self.notifier.shutdown();
        self.shared_xray.shutdown();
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

struct SharedXrayService {
    running: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    controller: Arc<Mutex<SharedXrayController>>,
    status: SharedGatewayStatus,
}

impl SharedXrayService {
    fn start(
        defaults: Arc<DefaultWorkerManager>,
        custom: Option<Arc<Manager>>,
        root: PathBuf,
        binary: PathBuf,
        notifier: Arc<crate::revision::RevisionNotifier>,
    ) -> Self {
        let controller = Arc::new(Mutex::new(SharedXrayController::new(
            root.join("config/xray.json"),
            root.join("data/combined-workers/xray.json"),
            binary,
            crate::xray::InboundValidationPolicy::from_deployment_environment(),
        )));
        let running = Arc::new(AtomicBool::new(true));
        let thread_running = Arc::clone(&running);
        let thread_controller = Arc::clone(&controller);
        let status = SharedGatewayStatus::default();
        let thread_status = status.clone();
        let monitor = thread::spawn(move || {
            let mut last_error = None;
            while thread_running.load(Ordering::SeqCst) {
                let mut workers = defaults.eligible_shared_serving_workers();
                if let Some(custom) = &custom {
                    workers.extend(custom.eligible_shared_custom_workers());
                }
                workers.sort();
                let mut controller = thread_controller.lock().unwrap();
                let result = controller.reconcile(&workers);
                let state = if result.is_ok() {
                    ReconciliationState::Succeeded
                } else {
                    ReconciliationState::Failed
                };
                let changed = thread_status.publish(&controller, state);
                drop(controller);
                if changed {
                    notifier.diagnostics.record(
                        "gateway",
                        None,
                        "reconciliation",
                        if result.is_ok() {
                            "succeeded"
                        } else {
                            "failed"
                        },
                    );
                    let _ = notifier.notify();
                }
                match result {
                    Ok(()) => last_error = None,
                    Err(error) => {
                        let message = error.to_string();
                        if last_error.as_deref() != Some(message.as_str()) {
                            eprintln!("shared Xray reconciliation failed: {message}");
                        }
                        last_error = Some(message);
                    }
                }
                for _ in 0..25 {
                    if !thread_running.load(Ordering::SeqCst) {
                        break;
                    }
                    thread::sleep(Duration::from_millis(100));
                }
            }
        });
        Self {
            running,
            thread: Some(monitor),
            controller,
            status,
        }
    }

    fn shutdown(&mut self) {
        self.running.store(false, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        let mut controller = self.controller.lock().unwrap();
        controller.shutdown();
        self.status
            .publish(&controller, ReconciliationState::Stopped);
    }
}

struct SharedXrayController {
    template: PathBuf,
    output: PathBuf,
    binary: PathBuf,
    inbound_policy: crate::xray::InboundValidationPolicy,
    child: Option<Child>,
    selection: Option<Vec<EligibleServingWorker>>,
    stopping: AtomicBool,
}

impl SharedXrayController {
    fn new(
        template: PathBuf,
        output: PathBuf,
        binary: PathBuf,
        inbound_policy: crate::xray::InboundValidationPolicy,
    ) -> Self {
        Self {
            template,
            output,
            binary,
            inbound_policy,
            child: None,
            selection: None,
            stopping: AtomicBool::new(false),
        }
    }

    fn reconcile(&mut self, workers: &[EligibleServingWorker]) -> io::Result<()> {
        if self.stopping.load(Ordering::SeqCst) {
            return Ok(());
        }
        let mut workers = workers.to_vec();
        workers.sort();
        let active = if let Some(child) = self.child.as_mut() {
            match child.try_wait() {
                Ok(None) => true,
                Ok(Some(_)) => {
                    self.child = None;
                    false
                }
                Err(error) => {
                    if let Some(child) = self.child.take() {
                        let _ = default_worker::terminate_owned(child);
                    }
                    return Err(error);
                }
            }
        } else {
            false
        };
        if self.selection.as_ref() == Some(&workers)
            && (active || (workers.is_empty() && self.output.exists()))
        {
            return Ok(());
        }
        if let Some(child) = self.child.take() {
            default_worker::terminate_owned(child)?;
        }
        self.selection = None;
        crate::xray::configure_shared_workers_with_policy(
            &self.template,
            &self.output,
            &workers,
            self.inbound_policy,
        )?;
        if workers.is_empty() {
            self.selection = Some(workers);
            return Ok(());
        }
        if !validate_xray_bounded(
            &self.binary,
            &self.output,
            Duration::from_secs(5),
            &self.stopping,
        ) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Xray rejected generated shared configuration",
            ));
        }
        self.child = Some(default_worker::spawn_owned(
            Command::new(&self.binary)
                .args(["run", "-config"])
                .arg(&self.output)
                .stdout(Stdio::null())
                .stderr(Stdio::null()),
        )?);
        self.selection = Some(workers);
        Ok(())
    }

    fn rotate_vless(&mut self) -> Result<(), &'static str> {
        use ring::rand::{SecureRandom, SystemRandom};
        use std::io::Write;
        if self.stopping.load(Ordering::Acquire) {
            return Err("unavailable");
        }
        let workers = self
            .selection
            .clone()
            .or_else(|| self.child.is_none().then(Vec::new))
            .ok_or("unavailable")?;
        let original = std::fs::read(&self.template).map_err(|_| "unavailable")?;
        let mut candidate = crate::vless::parse_unique(&original).map_err(|_| "unavailable")?;
        crate::vless::rotate(&mut candidate)?;
        let bytes = serde_json::to_vec_pretty(&candidate).map_err(|_| "unavailable")?;
        let mut random = [0u8; 16];
        SystemRandom::new()
            .fill(&mut random)
            .map_err(|_| "unavailable")?;
        let suffix = random
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        let dir = self.template.parent().ok_or("unavailable")?;
        let stage = dir.join(format!(".vless-{suffix}.json"));
        let previous = dir.join(format!(".vless-{suffix}.previous"));
        let rollback = dir.join(format!(".vless-{suffix}.rollback"));
        let candidate_output = self.output.with_file_name(format!(".vless-{suffix}.json"));
        let scratch = candidate_output.with_extension("json.tmp");
        struct Cleanup(Vec<PathBuf>);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                for path in &self.0 {
                    let _ = std::fs::remove_file(path);
                }
            }
        }
        let _cleanup = Cleanup(vec![
            stage.clone(),
            previous.clone(),
            rollback.clone(),
            candidate_output.clone(),
            scratch,
        ]);
        let write_private = |path: &Path, data: &[u8]| -> io::Result<()> {
            let mut options = std::fs::OpenOptions::new();
            options.create_new(true).write(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let mut f = options.open(path)?;
            f.write_all(data)?;
            f.sync_all()
        };
        write_private(&stage, &bytes).map_err(|_| "storage failure")?;
        write_private(&previous, &original).map_err(|_| "storage failure")?;
        write_private(&rollback, &original).map_err(|_| "storage failure")?;
        crate::xray::configure_shared_workers_with_policy(
            &stage,
            &candidate_output,
            &workers,
            self.inbound_policy,
        )
        .map_err(|_| "validation failed")?;
        if !validate_xray_bounded(
            &self.binary,
            &candidate_output,
            Duration::from_secs(5),
            &self.stopping,
        ) {
            return Err("validation failed");
        }
        let backup = dir.join("xray.json.vless-backup");
        std::fs::rename(&previous, &backup).map_err(|_| "storage failure")?;
        std::fs::rename(&stage, &self.template).map_err(|_| "storage failure")?;
        self.selection = None;
        if self.reconcile(&workers).is_err() {
            if std::fs::rename(&rollback, &self.template).is_err() {
                return Err("rollback failed");
            }
            self.selection = None;
            if self.reconcile(&workers).is_err() {
                return Err("rollback activation failed");
            }
            return Err("activation failed; previous configuration restored");
        }
        Ok(())
    }

    fn shutdown(&mut self) {
        self.stopping.store(true, Ordering::SeqCst);
        if let Some(child) = self.child.take() {
            let _ = default_worker::terminate_owned(child);
        }
    }
}

fn validate_xray_bounded(
    binary: &Path,
    config: &Path,
    timeout: Duration,
    stopping: &AtomicBool,
) -> bool {
    let Ok(mut child) = default_worker::spawn_owned(
        Command::new(binary)
            .args(["run", "-test", "-config"])
            .arg(config)
            .stdout(Stdio::null())
            .stderr(Stdio::null()),
    ) else {
        return false;
    };
    let started = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.success(),
            Ok(None) if !stopping.load(Ordering::SeqCst) && started.elapsed() < timeout => {
                thread::sleep(Duration::from_millis(20));
            }
            _ => {
                let _ = default_worker::terminate_owned(child);
                return false;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combined_management_snapshot_uses_cached_membership_and_sanitized_listeners() {
        use crate::serving::WorkerSubsystem;
        let root = temp_root("management-snapshot");
        let custom = Arc::new(Manager::load_without_xray(root.clone()).unwrap());
        let defaults = Arc::new(DefaultWorkerManager::new(&root, &Settings::default()));
        let gateway = SharedGatewayStatus::default();
        let config = r#"{"inbounds":[{"tag":"private-secret","listen":"127.0.0.1","port":21080,"protocol":"http","settings":{"users":[{"user":"secret-user","pass":"secret-password"}]}}],"outbounds":[{"tag":"blocked","protocol":"blackhole"}],"routing":{"rules":[]}}"#;
        let listeners = crate::xray::configured_listeners(
            config,
            crate::xray::InboundValidationPolicy::default(),
        )
        .unwrap();
        let facade = CombinedManagementFacade {
            defaults,
            custom: Some(custom),
            gateway: gateway.clone(),
            vless_controller: None,
            listeners: Some(listeners),
            notifier: Arc::new(crate::revision::RevisionNotifier::new()),
            subscriptions: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
        };
        let unknown = facade.snapshot();
        assert!(unknown
            .default_workers
            .iter()
            .all(|w| w.reconciled_eligibility.is_none()));
        let custom = unknown.custom_workers.as_ref().unwrap();
        assert_eq!(custom[0].reconciled_eligibility, None);
        assert_eq!(custom[4].reconciled_eligibility, Some(false));
        assert_eq!(
            unknown.default_workers[0].worker.configured_enabled,
            Some(true)
        );
        assert!(!format!("{unknown:?}").contains("secret"));
        assert_eq!(
            unknown.resources.cpu_percent.is_some(),
            unknown.resources.cpu_scope.is_some()
        );
        assert_eq!(
            unknown.resources.memory_bytes.is_some(),
            unknown.resources.memory_scope.is_some()
        );
        *gateway.0.lock().unwrap() = SharedGatewaySnapshot {
            eligible_workers: Some(vec![
                GatewayWorkerIdentity {
                    subsystem: WorkerSubsystem::Default,
                    id: "direct".into(),
                },
                GatewayWorkerIdentity {
                    subsystem: WorkerSubsystem::Custom,
                    id: "1".into(),
                },
                GatewayWorkerIdentity {
                    subsystem: WorkerSubsystem::Custom,
                    id: "5".into(),
                },
            ]),
            ..Default::default()
        };
        let known = facade.snapshot();
        assert_eq!(known.default_workers[0].reconciled_eligibility, Some(true));
        assert_eq!(known.default_workers[1].reconciled_eligibility, Some(false));
        assert_eq!(
            known.custom_workers.as_ref().unwrap()[0].reconciled_eligibility,
            Some(true)
        );
        assert_eq!(
            known.custom_workers.as_ref().unwrap()[4].reconciled_eligibility,
            Some(false)
        );
        gateway.0.lock().unwrap().eligible_workers = Some(vec![]);
        assert!(facade
            .snapshot()
            .default_workers
            .iter()
            .all(|w| w.reconciled_eligibility == Some(false)));
        let handles: Vec<_> = (0..4)
            .map(|_| {
                let facade = facade.clone();
                thread::spawn(move || {
                    for _ in 0..50 {
                        assert_eq!(facade.snapshot().default_workers.len(), 5);
                    }
                })
            })
            .collect();
        for handle in handles {
            handle.join().unwrap();
        }
        let no_custom = CombinedManagementFacade {
            custom: None,
            ..facade
        };
        assert_eq!(
            no_custom.snapshot().default_workers[0]
                .worker
                .configured_enabled,
            None
        );
        let _ = fs::remove_dir_all(root);
    }
    use crate::default_worker::{ConnectionMode, WorkerState, DEFAULT_SERVICE_TEST_LOCK};
    use crate::serving::WorkerSubsystem;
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
        assert!(service
            .default_manager()
            .has_revision_notifier(&service.notifier));
        let custom = service.custom_manager().unwrap();
        assert!(custom.has_revision_notifier(&service.notifier));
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
        let notifier = Arc::clone(&service.notifier);
        let revision = notifier.revision();
        let waiter = thread::spawn(move || {
            let mut revision = revision;
            loop {
                match notifier.wait_after(revision, Duration::from_secs(3)) {
                    crate::revision::WaitResult::Changed(next) => revision = next,
                    result => break result,
                }
            }
        });
        service.shutdown().unwrap();
        assert!(matches!(
            waiter.join().unwrap(),
            crate::revision::WaitResult::Shutdown(_)
        ));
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
        assert!(matches!(
            service.default_manager().health("direct").unwrap().state,
            WorkerState::Starting | WorkerState::Failed(_)
        ));
        assert!(service
            .default_manager()
            .has_revision_notifier(&service.notifier));
        let revision = service.notifier.revision();
        service.default_manager().stop("direct").unwrap();
        assert!(service.notifier.revision() > revision);
        service.shutdown().unwrap();
        assert!(root.join("data/default-workers/rankings.tsv").exists());
        drop(service);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn combined_default_workers_share_custom_network_health_assessment() {
        let _guard = DEFAULT_SERVICE_TEST_LOCK.lock().unwrap();
        let root = temp_root("shared-network-health");
        let mut service = CombinedService::start(&root, &disabled_defaults()).unwrap();
        let custom = service.custom_manager().unwrap();
        let defaults = service.default_manager();
        assert!(defaults.uses_network_health_source());

        for _ in 0..network_health::FAILURE_THRESHOLD {
            custom.observe_network_health_round(network_health::ProbeRound {
                succeeded: 0,
                failed: 2,
            });
        }
        defaults.refresh_network_health();
        assert_eq!(
            defaults.network_health_snapshot().state,
            network_health::NetworkHealthState::Unavailable
        );
        assert_eq!(
            defaults.network_health_snapshot().generation,
            custom.network_health_snapshot().generation
        );

        for _ in 0..network_health::RECOVERY_THRESHOLD {
            custom.observe_network_health_round(network_health::ProbeRound {
                succeeded: 2,
                failed: 0,
            });
        }
        defaults.refresh_network_health();
        assert_eq!(
            defaults.network_health_snapshot().state,
            network_health::NetworkHealthState::Available
        );
        service.shutdown().unwrap();
        drop(custom);
        drop(service);
        let _ = fs::remove_dir_all(root);
    }

    #[cfg(unix)]
    fn write_mock_xray(root: &Path, fail_validation: bool) -> (PathBuf, PathBuf) {
        use std::os::unix::fs::PermissionsExt;
        let binary = root.join("mock-xray");
        let marker = root.join("xray-starts");
        let validation = if fail_validation {
            "if [ \"$2\" = \"-test\" ]; then exit 1; fi\n"
        } else {
            "if [ \"$2\" = \"-test\" ]; then exit 0; fi\n"
        };
        fs::write(
            &binary,
            format!(
                "#!/bin/sh\n{validation}echo started >> '{}'\n/bin/sleep 60\n",
                marker.display()
            ),
        )
        .unwrap();
        fs::set_permissions(&binary, fs::Permissions::from_mode(0o700)).unwrap();
        (binary, marker)
    }

    #[cfg(unix)]
    fn wait_for_launches(marker: &Path, expected: usize) {
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while std::time::Instant::now() < deadline {
            if fs::read_to_string(marker)
                .map(|contents| contents.lines().count() >= expected)
                .unwrap_or(false)
            {
                return;
            }
            thread::sleep(Duration::from_millis(10));
        }
        panic!("shared Xray launch count did not reach {expected}");
    }

    #[cfg(unix)]
    #[test]
    fn vless_rotation_validates_preserves_configuration_and_backup() {
        let root = temp_root("vless-rotation");
        let template = root.join("config/xray.json");
        let original = r#"{"inbounds":[{"tag":"vless","listen":"127.0.0.1","port":21446,"protocol":"vless","settings":{"clients":[{"id":"00000000-0000-4000-8000-000000000001","email":"keep"}],"decryption":"none"},"streamSettings":{"network":"tcp","security":"tls","tlsSettings":{"certificates":[{"certificateFile":"fixture","keyFile":"fixture"}]}}}],"outbounds":[{"tag":"blocked","protocol":"blackhole"}],"routing":{"rules":[]}}"#;
        fs::write(&template, original).unwrap();
        let (binary, _) = write_mock_xray(&root, false);
        let mut controller = SharedXrayController::new(
            template.clone(),
            root.join("data/combined-workers/xray.json"),
            binary,
            crate::xray::InboundValidationPolicy::default(),
        );
        controller.reconcile(&[]).unwrap();
        controller.rotate_vless().unwrap();
        let before: serde_json::Value = serde_json::from_str(original).unwrap();
        let mut after: serde_json::Value =
            serde_json::from_slice(&fs::read(&template).unwrap()).unwrap();
        assert_ne!(
            before["inbounds"][0]["settings"]["clients"][0]["id"],
            after["inbounds"][0]["settings"]["clients"][0]["id"]
        );
        after["inbounds"][0]["settings"]["clients"][0]["id"] =
            before["inbounds"][0]["settings"]["clients"][0]["id"].clone();
        assert_eq!(before, after);
        assert_eq!(
            fs::read(template.with_file_name("xray.json.vless-backup")).unwrap(),
            original.as_bytes()
        );
        controller.shutdown();
        let _ = fs::remove_dir_all(root);
    }

    #[cfg(unix)]
    #[test]
    fn vless_creation_from_empty_client_list_validates_before_install() {
        let root = temp_root("vless-create");
        let template = root.join("config/xray.json");
        let original = r#"{"inbounds":[{"tag":"vless","listen":"127.0.0.1","port":21446,"protocol":"vless","settings":{"clients":[],"decryption":"none"},"streamSettings":{"network":"tcp","security":"tls","tlsSettings":{"certificates":[{"certificateFile":"fixture","keyFile":"fixture"}]}}}],"outbounds":[{"tag":"blocked","protocol":"blackhole"}],"routing":{"rules":[]}}"#;
        fs::write(&template, original).unwrap();
        let (binary, _) = write_mock_xray(&root, false);
        let mut controller = SharedXrayController::new(
            template.clone(),
            root.join("data/combined-workers/xray.json"),
            binary,
            crate::xray::InboundValidationPolicy::default(),
        );
        assert!(controller.selection.is_none());
        controller.rotate_vless().unwrap();
        let candidate = crate::vless::parse_unique(&fs::read(&template).unwrap()).unwrap();
        assert!(crate::vless::client(&candidate, &serde_json::json!({})).is_ok());
        assert_eq!(
            fs::read(template.with_file_name("xray.json.vless-backup")).unwrap(),
            original.as_bytes()
        );
        controller.shutdown();
        let _ = fs::remove_dir_all(root);
    }

    #[cfg(unix)]
    #[test]
    fn vless_rotation_activation_failure_restores_previous_configuration() {
        use std::os::unix::fs::PermissionsExt;
        let root = temp_root("vless-activation-fail");
        let template = root.join("config/xray.json");
        let original = r#"{"inbounds":[{"tag":"vless","listen":"127.0.0.1","port":21446,"protocol":"vless","settings":{"clients":[{"id":"00000000-0000-4000-8000-000000000001"}],"decryption":"none"},"streamSettings":{"network":"tcp","security":"tls","tlsSettings":{"certificates":[{"certificateFile":"fixture","keyFile":"fixture"}]}}}],"outbounds":[{"tag":"blocked","protocol":"blackhole"}],"routing":{"rules":[]}}"#;
        fs::write(&template, original).unwrap();
        let binary = root.join("mock-activation-xray");
        let counter = root.join("validation-count");
        fs::write(&binary,format!("#!/bin/sh\nif [ \"$2\" = \"-test\" ]; then n=0; [ ! -f '{}' ] || n=$(cat '{}'); n=$((n+1)); echo $n > '{}'; [ $n -ne 3 ]; exit $?; fi\nexec /bin/sleep 60\n",counter.display(),counter.display(),counter.display())).unwrap();
        fs::set_permissions(&binary, fs::Permissions::from_mode(0o700)).unwrap();
        let mut controller = SharedXrayController::new(
            template.clone(),
            root.join("data/combined-workers/xray.json"),
            binary,
            crate::xray::InboundValidationPolicy::default(),
        );
        let worker = EligibleServingWorker {
            subsystem: WorkerSubsystem::Default,
            id: "direct".into(),
            socks_port: 20000,
        };
        controller.reconcile(std::slice::from_ref(&worker)).unwrap();
        assert_eq!(
            controller.rotate_vless(),
            Err("activation failed; previous configuration restored")
        );
        assert_eq!(fs::read(&template).unwrap(), original.as_bytes());
        assert!(controller.child.is_some());
        assert_eq!(controller.selection.as_ref().unwrap(), &vec![worker]);
        controller.shutdown();
        let _ = fs::remove_dir_all(root);
    }

    #[cfg(unix)]
    #[test]
    fn vless_rotation_validation_failure_leaves_template_unchanged() {
        let root = temp_root("vless-validate-fail");
        let template = root.join("config/xray.json");
        let original = r#"{"inbounds":[{"tag":"vless","listen":"127.0.0.1","port":21446,"protocol":"vless","settings":{"clients":[{"id":"00000000-0000-4000-8000-000000000001"}],"decryption":"none"},"streamSettings":{"network":"tcp","security":"tls","tlsSettings":{"certificates":[{"certificateFile":"fixture","keyFile":"fixture"}]}}}],"outbounds":[{"tag":"blocked","protocol":"blackhole"}],"routing":{"rules":[]}}"#;
        fs::write(&template, original).unwrap();
        let (binary, _) = write_mock_xray(&root, true);
        let mut controller = SharedXrayController::new(
            template.clone(),
            root.join("data/combined-workers/xray.json"),
            binary,
            crate::xray::InboundValidationPolicy::default(),
        );
        controller.reconcile(&[]).unwrap();
        assert_eq!(controller.rotate_vless(), Err("validation failed"));
        assert_eq!(fs::read(&template).unwrap(), original.as_bytes());
        assert!(!template.with_file_name("xray.json.vless-backup").exists());
        controller.shutdown();
        let _ = fs::remove_dir_all(root);
    }

    #[cfg(unix)]
    #[test]
    fn shared_xray_reconciles_changes_skips_unchanged_and_reaps_process() {
        let root = temp_root("xray-lifecycle");
        let template = root.join("config/xray.json");
        fs::write(
            &template,
            r#"{"inbounds":[{"tag":"custom-in","listen":"127.0.0.1","port":21080,"protocol":"http","settings":{"users":[{"user":"synthetic","pass":"synthetic-password"}]}},{"tag":"default-in","listen":"127.0.0.1","port":21081,"protocol":"socks","settings":{"auth":"password","users":[{"user":"synthetic","pass":"synthetic-password"}]}}],"outbounds":[{"tag":"tor-1","protocol":"socks"},{"tag":"tor-default-direct","protocol":"socks"},{"tag":"blocked","protocol":"blackhole"},{"tag":"freedom","protocol":"freedom"}],"routing":{"balancers":[{"tag":"tor-pool","selector":["tor-1"]},{"tag":"default-pool","selector":["tor-default-direct"]}],"rules":[{"inboundTag":["custom-in"],"balancerTag":"tor-pool"},{"inboundTag":["default-in"],"balancerTag":"default-pool"}]}}"#,
        )
        .unwrap();
        let (binary, marker) = write_mock_xray(&root, false);
        let output = root.join("data/combined-workers/xray.json");
        let mut controller = SharedXrayController::new(
            template,
            output.clone(),
            binary,
            crate::xray::InboundValidationPolicy::default(),
        );
        let direct = EligibleServingWorker {
            subsystem: WorkerSubsystem::Default,
            id: "direct".into(),
            socks_port: 20000,
        };
        controller.reconcile(std::slice::from_ref(&direct)).unwrap();
        wait_for_launches(&marker, 1);
        controller.reconcile(std::slice::from_ref(&direct)).unwrap();
        assert_eq!(fs::read_to_string(&marker).unwrap().lines().count(), 1);

        let custom = EligibleServingWorker {
            subsystem: WorkerSubsystem::Custom,
            id: "1".into(),
            socks_port: 19060,
        };
        controller
            .reconcile(&[direct.clone(), custom.clone()])
            .unwrap();
        wait_for_launches(&marker, 2);
        let mixed = fs::read_to_string(&output).unwrap();
        assert!(mixed.contains("tor-shared-default-direct"));
        assert!(mixed.contains("tor-shared-custom-1"));
        assert!(mixed.contains("tor-shared-pool"));

        controller.reconcile(&[]).unwrap();
        assert!(controller.child.is_none());
        let closed = fs::read_to_string(&output).unwrap();
        assert!(closed.contains("\"outboundTag\":\"blocked\""));
        assert!(!closed.contains("tor-shared-custom-1"));

        controller.reconcile(std::slice::from_ref(&custom)).unwrap();
        wait_for_launches(&marker, 3);
        let custom_only = fs::read_to_string(&output).unwrap();
        assert!(custom_only.contains("tor-shared-custom-1"));
        assert!(!custom_only.contains("tor-shared-default-direct"));
        assert!(!custom_only.contains("tor-shared-pool"));
        controller.shutdown();
        assert!(controller.child.is_none());
        drop(controller);
        let _ = fs::remove_dir_all(root);
    }

    #[cfg(unix)]
    #[test]
    fn shared_xray_validation_failure_never_activates_process() {
        let root = temp_root("xray-invalid");
        let template = root.join("config/xray.json");
        fs::write(
            &template,
            r#"{"inbounds":[{"tag":"proxy-in","listen":"127.0.0.1","port":21080,"protocol":"http","settings":{"users":[{"user":"synthetic","pass":"synthetic-password"}]}}],"outbounds":[{"tag":"blocked","protocol":"blackhole"}],"routing":{"rules":[{"inboundTag":["proxy-in"],"outboundTag":"blocked"}]}}"#,
        )
        .unwrap();
        let (binary, marker) = write_mock_xray(&root, true);
        let mut controller = SharedXrayController::new(
            template,
            root.join("data/combined-workers/xray.json"),
            binary,
            crate::xray::InboundValidationPolicy::default(),
        );
        let worker = EligibleServingWorker {
            subsystem: WorkerSubsystem::Default,
            id: "direct".into(),
            socks_port: 20000,
        };
        assert!(controller.reconcile(&[worker]).is_err());
        assert!(controller.child.is_none());
        assert!(!marker.exists());
        controller.shutdown();
        let _ = fs::remove_dir_all(root);
    }

    #[cfg(unix)]
    #[test]
    fn gateway_snapshot_tracks_selection_without_read_side_effects() {
        let root = temp_root("gateway-snapshot");
        let template = root.join("config/xray.json");
        fs::write(&template, r#"{"inbounds":[{"tag":"proxy","listen":"127.0.0.1","port":21080,"protocol":"http","settings":{"users":[{"user":"secret-user","pass":"secret-password"}]}}],"outbounds":[{"tag":"blocked","protocol":"blackhole"}],"routing":{"rules":[{"inboundTag":["proxy"],"outboundTag":"blocked"}]}}"#).unwrap();
        let (binary, marker) = write_mock_xray(&root, false);
        let output = root.join("data/combined-workers/xray.json");
        let mut controller = SharedXrayController::new(
            template,
            output.clone(),
            binary,
            crate::xray::InboundValidationPolicy::default(),
        );
        let status = SharedGatewayStatus::default();
        assert_eq!(status.snapshot(), SharedGatewaySnapshot::default());
        controller.reconcile(&[]).unwrap();
        assert!(status.publish(&controller, ReconciliationState::Succeeded));
        assert!(!status.publish(&controller, ReconciliationState::Succeeded));
        let empty = status.snapshot();
        assert_eq!(empty.eligible_workers, Some(vec![]));
        assert_eq!(empty.xray_process, XrayProcessState::Stopped);
        assert!(empty.observed_at.is_some());
        let worker = EligibleServingWorker {
            subsystem: WorkerSubsystem::Default,
            id: "direct".into(),
            socks_port: 20000,
        };
        controller.reconcile(&[worker]).unwrap();
        status.publish(&controller, ReconciliationState::Succeeded);
        let current = status.snapshot();
        assert_eq!(
            current.eligible_workers.unwrap(),
            vec![GatewayWorkerIdentity {
                subsystem: WorkerSubsystem::Default,
                id: "direct".into()
            }]
        );
        assert_eq!(current.xray_process, XrayProcessState::HandlePresent);
        wait_for_launches(&marker, 1);
        let before = fs::read(&output).unwrap();
        for _ in 0..20 {
            let _ = status.snapshot();
        }
        assert_eq!(fs::read(&output).unwrap(), before);
        assert_eq!(fs::read_to_string(&marker).unwrap().lines().count(), 1);
        status.publish(&controller, ReconciliationState::Failed);
        assert_eq!(status.snapshot().eligible_workers, None);
        controller.shutdown();
        status.publish(&controller, ReconciliationState::Stopped);
        assert_eq!(status.snapshot().xray_process, XrayProcessState::Stopped);
        let _ = fs::remove_dir_all(root);
    }
}
