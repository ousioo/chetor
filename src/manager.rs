use crate::{
    bridge::{self, Bridge},
    config::{self, Settings},
    custom_worker::CustomWorkerSupervisor,
    destination_compatibility::DestinationResult,
    network_health::{self, NetworkHealthState, NetworkHealthTracker},
    network_identity::{IdentityStatus, NetworkIdentity, NetworkMetadata},
    scoring::{MeasurementKind, Score, HISTORY_LIMIT},
    serving::{EligibleServingWorker, WorkerSubsystem},
    worker::{self, ProbeSummary, Worker},
};
use std::{
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    fs, io,
    path::{Path, PathBuf},
    process::Child,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Condvar, Mutex,
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImportCounts {
    pub added: usize,
    pub duplicate: usize,
    pub rejected: usize,
    pub invalid: usize,
}

#[allow(dead_code)]
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CustomWorkerSnapshot {
    pub id: usize,
    pub role: &'static str,
    pub bridge_id: Option<String>,
    pub process_handle_present: bool,
    pub bootstrap_percent: u8,
    pub connectivity: &'static str,
    pub latency_ms: Option<u64>,
    pub consecutive_failures: u32,
    pub reliability: &'static str,
    pub adapter_ready: Option<bool>,
    /// Testers are never eligible; serving eligibility belongs to the gateway snapshot.
    pub serving_eligibility: Option<bool>,
}
struct Inner {
    bridges: Vec<Bridge>,
    scores: HashMap<String, Score>,
    inherited_scores: HashMap<String, InheritedEstimate>,
    score_path: PathBuf,
    network_identity: NetworkIdentity,
    network_generation: u64,
    network_health: NetworkHealthTracker,
    workers: Vec<Worker>,
    queue: VecDeque<String>,
    active_tests: HashSet<String>,
    active_recovery_tests: HashSet<String>,
    tester_paused: bool,
    settings: Settings,
    events: Vec<String>,
    started: u64,
}
#[derive(Clone, Copy, Debug, PartialEq)]
struct InheritedEstimate {
    score: f64,
    samples: usize,
}
pub struct Manager {
    pub root: PathBuf,
    initial_settings: Settings,
    serving_workers: usize,
    tester_workers: usize,
    inner: Mutex<Inner>,
    supervisor: CustomWorkerSupervisor,
    xray_enabled: bool,
    xray: Mutex<Option<Child>>,
    xray_workers: Mutex<Vec<usize>>,
    xray_reconcile: Mutex<()>,
    operations: Mutex<()>,
    running: AtomicBool,
    stopping: AtomicBool,
    token: String,
    pub(crate) web_auth: crate::web_auth::WebAuth,
    updates: Mutex<u64>,
    updates_changed: Condvar,
    stream_id: String,
    network_health_clock: Instant,
    pending_rotations: Mutex<BTreeMap<usize, &'static str>>,
    revision_observer: Mutex<Option<CustomRevisionObserver>>,
}

struct CustomRevisionObserver {
    notifier: Arc<crate::revision::RevisionNotifier>,
    last: Vec<CustomWorkerSnapshot>,
    last_scores: Vec<String>,
    last_network_health: NetworkHealthTracker,
}
impl Manager {
    #[cfg(test)]
    pub(crate) fn has_revision_notifier(
        &self,
        notifier: &Arc<crate::revision::RevisionNotifier>,
    ) -> bool {
        let attached = self
            .revision_observer
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|observer| Arc::ptr_eq(&observer.notifier, notifier));
        attached && self.supervisor.has_revision_notifier(notifier)
    }
    pub(crate) fn attach_revision_notifier(
        &self,
        notifier: Arc<crate::revision::RevisionNotifier>,
    ) {
        let last = self.revision_worker_snapshots();
        let last_scores = self.revision_scores();
        let last_network_health = self.network_health_snapshot();
        self.supervisor
            .attach_revision_notifier(Arc::clone(&notifier));
        *self.revision_observer.lock().unwrap() = Some(CustomRevisionObserver {
            notifier,
            last,
            last_scores,
            last_network_health,
        });
    }

    fn revision_worker_snapshots(&self) -> Vec<CustomWorkerSnapshot> {
        let mut workers = self.worker_snapshots();
        for worker in &mut workers {
            worker.process_handle_present = false;
            worker.adapter_ready = None;
        }
        workers
    }

    fn revision_scores(&self) -> Vec<String> {
        let state = self.inner.lock().unwrap();
        let mut scores: Vec<_> = state
            .scores
            .iter()
            .map(|(id, score)| {
                let history: Vec<_> = score
                    .history
                    .iter()
                    .map(|item| (item.kind.as_str(), item.latency_ms, item.tester))
                    .collect();
                format!(
                    "{:?}",
                    (
                        (
                            id,
                            score.value,
                            score.successes,
                            score.connection_failures,
                            score.bootstrap_failures,
                            score.circuit_failures,
                            score.completed_tests,
                            score.tester_tests
                        ),
                        (
                            score.avg_latency_ms,
                            score.bootstrap_reliability.to_bits(),
                            score.connectivity_reliability.to_bits(),
                            score.failure_streak,
                            score.rejected_at.is_some(),
                            score.recovery_attempts,
                            score
                                .destination_compatibility
                                .iter()
                                .map(|result| (
                                    &result.url,
                                    result.outcome.as_str(),
                                    result.status_code,
                                    result.observed_at
                                ))
                                .collect::<Vec<_>>(),
                            history
                        )
                    )
                )
            })
            .collect();
        scores.sort();
        scores
    }

    fn notify_worker_changes(&self) {
        if self.revision_observer.lock().unwrap().is_none() {
            return;
        }
        let snapshots = self.revision_worker_snapshots();
        let scores = self.revision_scores();
        let mut network_health = self.network_health_snapshot();
        network_health.last_transition_ms = 0;
        let notifier = {
            let mut observer = self.revision_observer.lock().unwrap();
            observer.as_mut().and_then(|observer| {
                let mut previous_health = observer.last_network_health.clone();
                previous_health.last_transition_ms = 0;
                if observer.last == snapshots
                    && observer.last_scores == scores
                    && previous_health == network_health
                {
                    None
                } else {
                    if observer.last_network_health.state != network_health.state {
                        observer.notifier.diagnostics.record(
                            "network_health",
                            None,
                            "transition",
                            network_health_name(network_health.state),
                        );
                    }
                    for (before, after) in observer.last.iter().zip(&snapshots) {
                        if before.connectivity == "disconnected"
                            && after.connectivity == "connected"
                        {
                            observer.notifier.diagnostics.record(
                                "custom_worker",
                                Some(format!("custom-{}", after.id)),
                                "recovery",
                                "connected",
                            );
                        }
                        if before.connectivity != after.connectivity {
                            observer.notifier.diagnostics.record(
                                "custom_worker",
                                Some(format!("custom-{}", after.id)),
                                "connectivity",
                                after.connectivity,
                            );
                        }
                    }
                    observer.last = snapshots;
                    observer.last_scores = scores;
                    observer.last_network_health = network_health;
                    Some(Arc::clone(&observer.notifier))
                }
            })
        };
        if let Some(notifier) = notifier {
            let _ = notifier.notify();
        }
    }
    pub(crate) fn settings_snapshot(&self) -> (Settings, Settings) {
        (
            self.inner.lock().unwrap().settings.clone(),
            self.initial_settings.clone(),
        )
    }

    pub(crate) fn configured_default_power(&self) -> [bool; 5] {
        let state = self.inner.lock().unwrap();
        let settings = &state.settings;
        [
            settings.default_worker_direct_enabled,
            settings.default_worker_obfs4_enabled,
            settings.default_worker_snowflake_enabled,
            settings.default_worker_snowflake_amp_enabled,
            settings.default_worker_meek_enabled,
        ]
    }
    pub(crate) fn worker_snapshots(&self) -> Vec<CustomWorkerSnapshot> {
        let workers = self.inner.lock().unwrap().workers.clone();
        let (handles, adapters) = self.supervisor.snapshot_handles();
        workers
            .iter()
            .enumerate()
            .map(|(i, worker)| {
                let reliability = match worker.reliability_state.as_str() {
                    "healthy" => "healthy",
                    "acceptable" => "acceptable",
                    "slow" => "slow",
                    "disconnected" => "disconnected",
                    "bootstrapping" => "bootstrapping",
                    "bootstrap-failed" => "bootstrap-failed",
                    "idle" => "idle",
                    "rotating" => "rotating",
                    "stopped" => "stopped",
                    "testing" => "testing",
                    "tester-queued" => "tester-queued",
                    "tester-complete" => "tester-complete",
                    "starting" => "starting",
                    "suspect" => "suspect",
                    _ => "unknown",
                };
                let connectivity = match reliability {
                    "healthy" | "acceptable" | "slow" => "connected",
                    "disconnected" => "disconnected",
                    _ => "unknown",
                };
                CustomWorkerSnapshot {
                    id: worker.id,
                    role: if worker.is_tester {
                        "tester"
                    } else {
                        "serving"
                    },
                    bridge_id: worker
                        .bridge_id
                        .as_deref()
                        .filter(|id| {
                            id.split_once(':').is_some_and(|(transport, hash)| {
                                matches!(transport, "obfs4" | "webtunnel")
                                    && hash.len() == 16
                                    && hash.bytes().all(|b| b.is_ascii_hexdigit())
                            })
                        })
                        .map(str::to_owned),
                    process_handle_present: handles.get(i).copied().unwrap_or(false),
                    bootstrap_percent: worker.bootstrap,
                    connectivity,
                    latency_ms: worker.latency_ms,
                    consecutive_failures: worker.connection_failures,
                    reliability,
                    adapter_ready: (!worker.is_tester)
                        .then(|| adapters.get(i).copied().unwrap_or(false)),
                    serving_eligibility: if worker.is_tester { Some(false) } else { None },
                }
            })
            .collect()
    }
    pub fn load(root: PathBuf) -> io::Result<Self> {
        Self::load_with_xray(root, true)
    }
    pub fn load_without_xray(root: PathBuf) -> io::Result<Self> {
        Self::load_with_xray(root, false)
    }
    fn load_with_xray(root: PathBuf, xray_enabled: bool) -> io::Result<Self> {
        fs::create_dir_all(root.join("data/instances"))?;
        fs::create_dir_all(root.join("data"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(root.join("data"), fs::Permissions::from_mode(0o700))?;
        }
        fs::create_dir_all(root.join("config"))?;
        let path = root.join("config/bridges.txt");
        if !path.exists() {
            fs::write(&path, "")?;
        }
        let bridges = bridge::load(&path)?;
        let settings = Settings::load(&root.join("config/chetor.toml"))?;
        let network_metadata = match std::env::var_os("CHETOR_NETWORK_IDENTITY_FILE") {
            Some(path) => match NetworkIdentity::read_host_metadata(&PathBuf::from(path)) {
                Ok(metadata) => metadata,
                Err(error) => {
                    eprintln!("host network identity metadata unavailable: {error}");
                    NetworkMetadata::default()
                }
            },
            None => NetworkMetadata::default(),
        };
        let network_identity =
            NetworkIdentity::new(settings.network_identity_id.as_deref(), network_metadata)
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        let score_path = network_scores_path(&root, &network_identity);
        let mut scores = load_network_scores(&root, &network_identity, &score_path);
        let inherited_scores = load_inherited_estimates(&root, &score_path);
        for b in &bridges {
            scores.entry(b.safe_id()).or_default();
        }
        let mut queue = bridges
            .iter()
            .filter(|b| {
                !scores
                    .get(&b.safe_id())
                    .is_some_and(|score| score.rejected_at.is_some())
            })
            .map(Bridge::safe_id)
            .collect();
        sort_testing_queue(&mut queue, &scores, &inherited_scores);
        let serving_workers = settings.custom_serving_workers;
        let tester_workers = settings.custom_tester_workers;
        let adapter_timeouts = crate::dns_adapter::AdapterTimeouts {
            dns_query: Duration::from_secs(settings.dns_query_timeout_seconds),
            dns_resolution: Duration::from_secs(settings.dns_resolution_timeout_seconds),
            tor_socks_connect: Duration::from_secs(settings.tor_socks_connect_timeout_seconds),
            tor_socks_handshake: Duration::from_secs(settings.tor_socks_handshake_timeout_seconds),
        };
        let workers = (1..=serving_workers + tester_workers)
            .map(|id| Worker::new_with_role(id, id > serving_workers))
            .collect();
        let token_path = root.join("config/admin.token");
        let token = if token_path.exists() {
            fs::read_to_string(token_path)?
        } else {
            use std::io::Read;
            let mut random = [0u8; 32];
            fs::File::open("/dev/urandom")?.read_exact(&mut random)?;
            let x = random
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>();
            fs::write(&token_path, &x)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(token_path, fs::Permissions::from_mode(0o600))?;
            }
            x
        };
        save_scores(&score_path, &scores)?;
        let started = now();
        let supervisor = CustomWorkerSupervisor::with_timeouts(
            root.clone(),
            serving_workers + tester_workers,
            adapter_timeouts,
        );
        Ok(Self {
            web_auth: crate::web_auth::WebAuth::new(&root),
            root,
            initial_settings: settings.clone(),
            serving_workers,
            tester_workers,
            inner: Mutex::new(Inner {
                bridges,
                scores,
                inherited_scores,
                score_path,
                network_identity,
                network_generation: 0,
                network_health: NetworkHealthTracker::default(),
                workers,
                queue,
                active_tests: HashSet::new(),
                active_recovery_tests: HashSet::new(),
                tester_paused: false,
                settings,
                events: vec!["manager loaded".into()],
                started: now(),
            }),
            supervisor,
            xray_enabled,
            xray: Mutex::new(None),
            xray_workers: Mutex::new(Vec::new()),
            xray_reconcile: Mutex::new(()),
            operations: Mutex::new(()),
            running: AtomicBool::new(false),
            stopping: AtomicBool::new(false),
            token,
            updates: Mutex::new(0),
            updates_changed: Condvar::new(),
            stream_id: format!("{}-{started}", std::process::id()),
            network_health_clock: Instant::now(),
            pending_rotations: Mutex::new(BTreeMap::new()),
            revision_observer: Mutex::new(None),
        })
    }
    pub fn token(&self) -> &str {
        self.token.trim()
    }
    pub fn stream_id(&self) -> &str {
        &self.stream_id
    }
    pub fn serving_worker_count(&self) -> usize {
        self.serving_workers
    }
    pub(crate) fn network_health_snapshot(&self) -> NetworkHealthTracker {
        self.inner.lock().unwrap().network_health.clone()
    }
    pub fn revision(&self) -> u64 {
        *self.updates.lock().unwrap()
    }
    pub fn publish_update(&self) {
        let mut revision = self.updates.lock().unwrap();
        *revision = revision.saturating_add(1);
        self.updates_changed.notify_all();
        drop(revision);
        self.notify_worker_changes();
    }
    pub fn wait_for_update(&self, after: u64, timeout: Duration) -> u64 {
        let revision = self.updates.lock().unwrap();
        let (revision, _) = self
            .updates_changed
            .wait_timeout_while(revision, timeout, |value| *value <= after)
            .unwrap();
        *revision
    }
    pub fn start(self: &Arc<Self>) {
        if self.eligible_bridge_count() == 0 {
            self.event("no eligible custom bridges; serving slots remain idle".into());
        }
        let _ = self.initialize_pool();
    }
    pub fn initialize_pool(self: &Arc<Self>) -> Result<(), String> {
        let _operation = self.operations.lock().unwrap();
        if self.stopping.load(Ordering::SeqCst) {
            return Err("manager is shutting down".into());
        }
        if self.running.load(Ordering::SeqCst) {
            return Ok(());
        }
        let assignments = {
            let s = self.inner.lock().unwrap();
            initial_assignments(&s.bridges, &s.scores, self.serving_workers)
        };
        if self.running.swap(true, Ordering::SeqCst) {
            return Ok(());
        }
        {
            let assigned = assignments
                .iter()
                .flatten()
                .cloned()
                .collect::<HashSet<_>>();
            self.inner
                .lock()
                .unwrap()
                .queue
                .retain(|id| !assigned.contains(id));
        }
        for (id, bridge_id) in assignments.into_iter().enumerate() {
            if let Some(bridge_id) = bridge_id {
                self.launch(id + 1, &bridge_id, false);
            } else {
                let mut state = self.inner.lock().unwrap();
                let worker = &mut state.workers[id];
                worker.status = "idle".into();
                worker.stage = "idle".into();
                worker.reliability_state = "idle".into();
            }
        }
        self.launch_xray();
        let manager = Arc::clone(self);
        thread::spawn(move || manager.monitor());
        for id in self.serving_workers + 1..self.serving_workers + self.tester_workers + 1 {
            let manager = Arc::clone(self);
            thread::spawn(move || manager.tester_loop(id));
        }
        self.event("worker pool initialization started".into());
        Ok(())
    }
    fn eligible_bridge_count_locked(state: &Inner) -> usize {
        state
            .bridges
            .iter()
            .filter(|bridge| {
                bridge.enabled
                    && !state
                        .scores
                        .get(&bridge.safe_id())
                        .is_some_and(|score| score.rejected_at.is_some())
            })
            .count()
    }
    pub fn eligible_bridge_count(&self) -> usize {
        Self::eligible_bridge_count_locked(&self.inner.lock().unwrap())
    }
    fn eligible_custom_xray_workers(&self) -> Vec<(usize, u16)> {
        let state = self.inner.lock().unwrap();
        state.workers[..self.serving_workers]
            .iter()
            .filter(|worker| {
                worker.bridge_id.as_ref().is_some_and(|bridge_id| {
                    state.bridges.iter().any(|bridge| {
                        bridge.safe_id() == *bridge_id
                            && bridge.enabled
                            && !state
                                .scores
                                .get(bridge_id)
                                .is_some_and(|score| score.rejected_at.is_some())
                    })
                }) && matches!(worker.reliability_state.as_str(), "healthy" | "acceptable")
            })
            .map(|worker| (worker.id, worker.port))
            .collect()
    }
    pub(crate) fn eligible_shared_custom_workers(&self) -> Vec<EligibleServingWorker> {
        let candidates = {
            let state = self.inner.lock().unwrap();
            state.workers[..self.serving_workers]
                .iter()
                .filter_map(|worker| {
                    let id = worker.bridge_id.as_ref()?;
                    let bridge = state
                        .bridges
                        .iter()
                        .find(|bridge| bridge.safe_id() == *id)?;
                    let score = state.scores.get(id)?;
                    (bridge.enabled
                        && score.rejected_at.is_none()
                        && score.value >= 40
                        && score
                            .last_tester_result
                            .is_some_and(MeasurementKind::successful)
                        && matches!(worker.reliability_state.as_str(), "healthy" | "acceptable"))
                    .then(|| EligibleServingWorker {
                        subsystem: WorkerSubsystem::Custom,
                        id: worker.id.to_string(),
                        socks_port: worker.port,
                    })
                })
                .collect::<Vec<_>>()
        };
        candidates
            .into_iter()
            .filter(|candidate| {
                let Ok(id) = candidate.id.parse::<usize>() else {
                    return false;
                };
                let record = Worker::new_with_role(id, false);
                let (Some(dns_port), Some(adapter_port)) = (record.dns_port, record.adapter_port)
                else {
                    return false;
                };
                self.supervisor.ensure_serving_adapter(
                    id,
                    candidate.socks_port,
                    dns_port,
                    adapter_port,
                ) && self.supervisor.adapter_port(id) == Some(adapter_port)
            })
            .collect()
    }
    fn launch_xray(&self) {
        if !self.xray_enabled {
            return;
        }
        let _reconcile = self.xray_reconcile.lock().unwrap();
        let workers = self.eligible_custom_xray_workers();
        let ids = workers.iter().map(|(id, _)| *id).collect::<Vec<_>>();
        let source = self.root.join("config/xray.json");
        let config = self.root.join("data/custom-workers/xray.json");
        let child_running = {
            let mut xray = self.xray.lock().unwrap();
            match xray.as_mut().map(Child::try_wait) {
                Some(Ok(None)) => true,
                Some(_) => {
                    *xray = None;
                    false
                }
                None => false,
            }
        };
        if child_running && *self.xray_workers.lock().unwrap() == ids {
            return;
        }
        if let Some(mut old) = self.xray.lock().unwrap().take() {
            let _ = old.kill();
            let _ = old.wait();
        }
        if !source.exists() {
            eprintln!("Xray template missing");
            return;
        }
        if let Err(e) =
            crate::xray::configure_custom_workers(&source, &config, self.serving_workers, &workers)
        {
            eprintln!("Xray custom-worker config generation failed: {e}");
            return;
        }
        let strategy = self
            .inner
            .lock()
            .unwrap()
            .settings
            .selection_strategy
            .clone();
        if !workers.is_empty() {
            if let Err(e) = crate::xray::set_strategy(&config, &strategy) {
                eprintln!("Xray strategy setup failed: {e}");
                return;
            }
        }
        if let Err(e) = crate::xray::enable_local_api(&config) {
            eprintln!("Xray API setup failed: {e}");
            return;
        }
        if !crate::xray::validate(&config) {
            eprintln!("generated custom-worker Xray config validation failed");
            return;
        }
        match std::process::Command::new("xray")
            .args(["run", "-config"])
            .arg(config)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
        {
            Ok(child) => {
                *self.xray.lock().unwrap() = Some(child);
                *self.xray_workers.lock().unwrap() = ids;
            }
            Err(error) => {
                eprintln!("Xray startup failed: {error}");
            }
        }
    }
    fn launch(&self, id: usize, bridge_id: &str, testing: bool) -> bool {
        if self.stopping.load(Ordering::SeqCst) {
            return false;
        }
        let bridge = {
            let state = self.inner.lock().unwrap();
            state
                .bridges
                .iter()
                .find(|b| b.safe_id() == bridge_id)
                .cloned()
        };
        let Some(bridge) = bridge else { return false };
        let worker = Worker::new_with_role(id, id > self.serving_workers);
        let result =
            if let (Some(dns_port), Some(adapter_port)) = (worker.dns_port, worker.adapter_port) {
                self.supervisor
                    .start_serving(id, worker.port, dns_port, adapter_port, &bridge)
            } else {
                self.supervisor.start(id, worker.port, &bridge)
            };
        if matches!(&result, Ok(false)) {
            return true;
        }
        let launched = matches!(&result, Ok(true));
        {
            let mut state = self.inner.lock().unwrap();
            let w = &mut state.workers[id - 1];
            let replacing = w.bridge_id.is_some() && id <= self.serving_workers;
            w.bridge_id = Some(bridge_id.to_string());
            w.bridge_type = Some(bridge.transport.clone());
            w.status = if launched {
                if testing {
                    "testing"
                } else {
                    "bootstrapping"
                }
            } else {
                "disconnected"
            }
            .into();
            w.reliability_state = if launched {
                if testing {
                    "testing"
                } else {
                    "bootstrapping"
                }
            } else {
                "disconnected"
            }
            .into();
            w.bootstrap = 0;
            w.last_progress_epoch = now();
            w.bootstrap_started_epoch = now();
            w.bootstrap_failure_recorded = false;
            w.failures = 0;
            w.connection_failures = 0;
            w.slow_checks = 0;
            w.recovery_checks = 0;
            w.rotation_reason = None;
            if replacing {
                w.rotations = w.rotations.saturating_add(1);
                w.last_rotation_epoch = now();
            }
            state
                .events
                .push(format!("Tor {id} assigned {} bridge", bridge.transport));
        }
        self.publish_update();
        launched
    }
    pub fn refresh(self: &Arc<Self>, id: Option<usize>) {
        let manager = Arc::clone(self);
        thread::spawn(move || {
            if let Some(id) = id {
                manager.refresh_worker(id, "manual-refresh", false);
            } else {
                for n in 1..=manager.serving_workers {
                    manager.refresh_worker(n, "manual-refresh-all", false);
                }
            }
        });
    }
    pub fn rotate_worker(self: &Arc<Self>, id: usize) {
        let manager = Arc::clone(self);
        thread::spawn(move || {
            manager.refresh_worker(id, "manual-rotate", false);
        });
    }
    fn refresh_worker(&self, id: usize, reason: &str, require_better: bool) -> bool {
        if !(1..=self.serving_workers).contains(&id) {
            return false;
        }
        let _serial = self.operations.lock().unwrap();
        let (old_id, candidate) = {
            let state = self.inner.lock().unwrap();
            let current = &state.workers[id - 1];
            let candidate = select_bridge(&state, id, true);
            (current.bridge_id.clone(), candidate)
        };
        let Some(candidate) = candidate else {
            self.event(format!(
                "Tor {id} refresh skipped: no verified eligible bridge"
            ));
            return false;
        };
        if require_better {
            let state = self.inner.lock().unwrap();
            let old_score = old_id
                .as_ref()
                .and_then(|key| state.scores.get(key))
                .map(Score::rank_score)
                .unwrap_or(0.0);
            let new_score = state
                .scores
                .get(&candidate)
                .map(Score::rank_score)
                .unwrap_or(0.0);
            if new_score <= old_score {
                drop(state);
                self.event(format!(
                    "Tor {id} recovery retained; no better verified bridge"
                ));
                return false;
            }
        }
        let old_bridge = {
            let state = self.inner.lock().unwrap();
            old_id
                .as_ref()
                .filter(|key| {
                    !state
                        .scores
                        .get(*key)
                        .is_some_and(|score| score.rejected_at.is_some())
                })
                .and_then(|key| state.bridges.iter().find(|b| b.safe_id() == *key).cloned())
        };
        self.stop(id, reason);
        if !self.launch(id, &candidate, false) {
            if let Some(old) = old_bridge {
                let old_id = old.safe_id();
                let _ = self.launch(id, &old_id, false);
            }
            return false;
        }
        self.wait_for_worker(id, 180);
        self.event(format!("Tor {id} refresh completed"));
        true
    }
    fn wait_for_worker(&self, id: usize, timeout_seconds: u64) {
        let deadline = now() + timeout_seconds;
        while now() < deadline {
            let status = self.inner.lock().unwrap().workers[id - 1].status.clone();
            if status == "healthy"
                || status == "acceptable"
                || status == "slow"
                || status == "disconnected"
            {
                break;
            }
            thread::sleep(Duration::from_secs(1));
        }
    }
    fn stop(&self, id: usize, reason: &str) {
        let _ = self.supervisor.stop(id);
        if let Some(worker) = self.inner.lock().unwrap().workers.get_mut(id - 1) {
            worker.status = "rotating".into();
            worker.reliability_state = "rotating".into();
            worker.rotation_reason = Some(reason.to_string());
        }
        self.publish_update();
    }
    pub fn shutdown(&self) {
        self.stopping.store(true, Ordering::SeqCst);
        self.running.store(false, Ordering::SeqCst);
        self.supervisor.shutdown();
        if let Some(mut child) = self.xray.lock().unwrap().take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        let state = self.inner.lock().unwrap();
        if let Err(error) = save_scores(&state.score_path, &state.scores) {
            eprintln!("custom worker state persistence failed: {error}");
        }
    }
    #[cfg(test)]
    pub(crate) fn xray_enabled(&self) -> bool {
        self.xray_enabled
    }
    #[cfg(test)]
    pub(crate) fn xray_running(&self) -> bool {
        self.xray.lock().unwrap().is_some()
    }
    #[cfg(test)]
    pub(crate) fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }
    fn event(&self, event: String) {
        let mut state = self.inner.lock().unwrap();
        state.events.push(event);
        state.events.truncate(40);
        drop(state);
        self.publish_update();
    }
    pub fn add_bridges(&self, text: &str) -> Result<ImportCounts, String> {
        let mut state = self.inner.lock().unwrap();
        let mut counts = ImportCounts::default();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let bridge = match Bridge::parse(line) {
                Ok(bridge) => bridge,
                Err(error) if error == "unsupported bridge transport" => {
                    counts.rejected += 1;
                    continue;
                }
                Err(_) => {
                    counts.invalid += 1;
                    continue;
                }
            };
            let id = bridge.safe_id();
            if state
                .scores
                .get(&id)
                .is_some_and(|s| s.rejected_at.is_some())
            {
                counts.rejected += 1;
            } else if state.bridges.iter().any(|b| b.safe_id() == id) {
                counts.duplicate += 1;
            } else {
                state.bridges.push(bridge);
                state.queue.push_back(id.clone());
                state.scores.entry(id).or_default();
                counts.added += 1;
            }
        }
        if counts.added > 0 {
            bridge::save(&self.root.join("config/bridges.txt"), &state.bridges)
                .map_err(|e| e.to_string())?;
        }
        sort_inner_queue(&mut state);
        save_scores(&state.score_path, &state.scores).map_err(|e| e.to_string())?;
        state.events.push(format!(
            "bridge import: {} added, {} duplicate, {} rejected, {} invalid",
            counts.added, counts.duplicate, counts.rejected, counts.invalid
        ));
        drop(state);
        self.publish_update();
        Ok(counts)
    }
    pub fn release_bridge_from_quarantine(&self, id: &str) -> Result<(), String> {
        let mut state = self.inner.lock().unwrap();
        if !state.bridges.iter().any(|bridge| bridge.safe_id() == id) {
            return Err("bridge identifier not found".into());
        }
        let score = state
            .scores
            .get_mut(id)
            .ok_or("bridge has no rejection history")?;
        if score.rejected_at.is_none() {
            return Err("bridge is not quarantined".into());
        }
        score.recover();
        if !state.queue.iter().any(|queued| queued == id) && !state.active_tests.contains(id) {
            state.queue.push_back(id.to_string());
        }
        save_scores(&state.score_path, &state.scores).map_err(|e| e.to_string())?;
        state.events.push("owner released bridge quarantine".into());
        drop(state);
        self.publish_update();
        Ok(())
    }
    pub fn recover_bridge(&self, line: &str) -> Result<(), String> {
        let bridge = Bridge::parse(line)?;
        let id = bridge.safe_id();
        if self
            .inner
            .lock()
            .unwrap()
            .bridges
            .iter()
            .any(|entry| entry.safe_id() == id)
        {
            return self.release_bridge_from_quarantine(&id);
        }
        let mut state = self.inner.lock().unwrap();
        let score = state
            .scores
            .get_mut(&id)
            .ok_or("bridge has no rejection history")?;
        if score.rejected_at.is_none() {
            return Err("bridge is not quarantined".into());
        }
        score.recover();
        if !state.bridges.iter().any(|entry| entry.safe_id() == id) {
            state.bridges.push(bridge);
            bridge::save(&self.root.join("config/bridges.txt"), &state.bridges)
                .map_err(|e| e.to_string())?;
        }
        if !state.queue.iter().any(|queued| queued == &id) && !state.active_tests.contains(&id) {
            state.queue.push_back(id);
        }
        save_scores(&state.score_path, &state.scores).map_err(|e| e.to_string())?;
        state.events.push("owner released bridge quarantine".into());
        drop(state);
        self.publish_update();
        Ok(())
    }
    pub fn remove_bridge(&self, id: &str) -> Result<(), String> {
        self.remove_bridge_with_confirmation(id, false)
    }
    pub fn remove_bridge_with_confirmation(
        &self,
        id: &str,
        confirm_empty: bool,
    ) -> Result<(), String> {
        let mut state = self.inner.lock().unwrap();
        if state.active_tests.contains(id)
            || state
                .workers
                .iter()
                .any(|w| w.bridge_id.as_deref() == Some(id))
        {
            return Err("bridge is assigned to a worker or being tested".into());
        }
        let Some(index) = state.bridges.iter().position(|b| b.safe_id() == id) else {
            return Err("bridge identifier not found".into());
        };
        if Self::eligible_bridge_count_locked(&state) <= 1 && !confirm_empty {
            return Err("explicit confirmation required to remove final eligible bridge".into());
        }
        state.bridges.remove(index);
        state.queue.retain(|candidate| candidate != id);
        bridge::save(&self.root.join("config/bridges.txt"), &state.bridges)
            .map_err(|e| e.to_string())?;
        drop(state);
        self.publish_update();
        Ok(())
    }
    pub fn test_all(&self) {
        let mut state = self.inner.lock().unwrap();
        let ids = state
            .bridges
            .iter()
            .filter(|bridge| {
                !state
                    .scores
                    .get(&bridge.safe_id())
                    .is_some_and(|score| score.rejected_at.is_some())
            })
            .map(Bridge::safe_id)
            .collect::<Vec<_>>();
        for id in ids {
            if !state.active_tests.contains(&id) && !state.queue.contains(&id) {
                state.queue.push_back(id);
            }
        }
        state
            .events
            .push("eligible bridge inventory queued for retest".into());
        drop(state);
        self.publish_update();
    }
    pub fn queue_tests(&self, ids: &[String]) -> Result<usize, String> {
        let mut state = self.inner.lock().unwrap();
        if ids.is_empty() {
            return Err("no bridge candidates selected".into());
        }
        let mut added = 0;
        for id in ids {
            if state
                .scores
                .get(id)
                .is_some_and(|score| score.rejected_at.is_some())
            {
                return Err("bridge is quarantined".into());
            }
            if !state.bridges.iter().any(|b| b.safe_id() == *id) {
                return Err("bridge identifier not found".into());
            }
            if !state.active_tests.contains(id) && !state.queue.contains(id) {
                state.queue.push_back(id.clone());
                added += 1;
            }
        }
        drop(state);
        self.publish_update();
        Ok(added)
    }
    pub fn queue_test(&self, id: &str) -> Result<(), String> {
        self.queue_tests(&[id.to_string()]).map(|_| ())
    }
    pub fn update_settings(&self, body: &str) -> Result<(), String> {
        let _operation = self.operations.lock().unwrap();
        let mut state = self.inner.lock().unwrap();
        let next = config::update_shared(&self.root.join("config/chetor.toml"), body)?;
        let strategy_changed = next.selection_strategy != state.settings.selection_strategy;
        state.settings = next;
        state.events.push("settings updated".into());
        drop(state);
        self.publish_update();
        if strategy_changed {
            if let Some(mut old) = self.xray.lock().unwrap().take() {
                let _ = old.kill();
                let _ = old.wait();
            }
            self.launch_xray();
        }
        Ok(())
    }
    pub fn toggle_tester(&self) {
        let mut state = self.inner.lock().unwrap();
        state.tester_paused = !state.tester_paused;
        let event = if state.tester_paused {
            "testers paused"
        } else {
            "testers resumed"
        };
        state.events.push(event.into());
        drop(state);
        self.publish_update();
    }
    fn monitor(self: Arc<Self>) {
        while self.running.load(Ordering::SeqCst) {
            self.refresh_network_identity();
            let interval = self.inner.lock().unwrap().settings.health_check_seconds;
            thread::sleep(Duration::from_secs(interval));
            if !self.running.load(Ordering::SeqCst) {
                break;
            }
            self.refresh_network_identity();
            self.assess_network_health();
            let exits = self.supervisor.reap_exited(1..=self.serving_workers);
            if !exits.is_empty() {
                let mut state = self.inner.lock().unwrap();
                for id in &exits {
                    let worker = &mut state.workers[id - 1];
                    worker.status = "disconnected".into();
                    worker.reliability_state = "disconnected".into();
                    worker.bootstrap = 0;
                    worker.stage = "process-exited".into();
                    state.events.push(format!("Tor {id} process exited"));
                    if state.settings.automatic_rotation {
                        self.pending_rotations
                            .lock()
                            .unwrap()
                            .insert(*id, "process-exit");
                    }
                }
                drop(state);
                self.publish_update();
            }
            let assigned = {
                let state = self.inner.lock().unwrap();
                (1..=self.serving_workers)
                    .filter(|id| state.workers[id - 1].bridge_id.is_some())
                    .collect::<Vec<_>>()
            };
            let alive_assigned = assigned
                .into_iter()
                .filter(|id| self.supervisor.process_alive(*id).unwrap_or(false))
                .collect::<Vec<_>>();
            let probes = alive_assigned
                .into_iter()
                .map(|id| {
                    let root = self.root.clone();
                    let manager = Arc::clone(&self);
                    thread::spawn(move || {
                        let (network_generation, health_generation) = {
                            let state = manager.inner.lock().unwrap();
                            (state.network_generation, state.network_health.generation)
                        };
                        let (pct, circuit) = worker::control_status(&root, id);
                        let timeout = manager
                            .inner
                            .lock()
                            .unwrap()
                            .settings
                            .worker_connectivity_probe_timeout_seconds;
                        let result = worker::probe_many_cancellable(
                            Path::new("curl"),
                            19059 + id as u16,
                            1,
                            Duration::from_secs(timeout),
                            &manager.running,
                        );
                        manager.record_health(
                            id,
                            pct,
                            circuit,
                            result,
                            network_generation,
                            health_generation,
                        );
                    })
                })
                .collect::<Vec<_>>();
            for probe in probes {
                let _ = probe.join();
            }
            let quarantined_workers = {
                let state = self.inner.lock().unwrap();
                let ids = if state.network_health.state == NetworkHealthState::Available {
                    state.workers[..self.serving_workers]
                        .iter()
                        .filter(|w| {
                            w.bridge_id.as_ref().is_some_and(|id| {
                                state
                                    .scores
                                    .get(id)
                                    .is_some_and(|score| score.rejected_at.is_some())
                            })
                        })
                        .map(|w| w.id)
                        .collect::<Vec<_>>()
                } else {
                    Vec::new()
                };
                (ids, state.settings.automatic_rotation)
            };
            for id in quarantined_workers.0.iter().copied().take(1) {
                let replaced =
                    quarantined_workers.1 && self.refresh_worker(id, "bridge-quarantined", false);
                if !replaced {
                    let still_quarantined = {
                        let state = self.inner.lock().unwrap();
                        state.workers[id - 1]
                            .bridge_id
                            .as_ref()
                            .is_some_and(|bridge_id| {
                                state
                                    .scores
                                    .get(bridge_id)
                                    .is_some_and(|score| score.rejected_at.is_some())
                            })
                    };
                    if still_quarantined {
                        self.stop(id, "bridge-quarantined-no-eligible-replacement");
                        let mut state = self.inner.lock().unwrap();
                        state.workers[id - 1].bridge_id = None;
                        state.workers[id - 1].bridge_type = None;
                        state.workers[id - 1].status = "stopped: bridge quarantined".into();
                        state.workers[id - 1].reliability_state = "stopped".into();
                        drop(state);
                        self.publish_update();
                    }
                }
            }
            if quarantined_workers.0.is_empty() {
                self.process_pending_rotation();
            }
            self.launch_xray();
        }
    }
    fn refresh_network_identity(&self) {
        let explicit_id = self
            .inner
            .lock()
            .unwrap()
            .settings
            .network_identity_id
            .clone();
        let metadata = match std::env::var_os("CHETOR_NETWORK_IDENTITY_FILE") {
            Some(path) => match NetworkIdentity::read_host_metadata(&PathBuf::from(path)) {
                Ok(metadata) => metadata,
                Err(error) => {
                    eprintln!("host network identity metadata unavailable: {error}");
                    NetworkMetadata::default()
                }
            },
            None => NetworkMetadata::default(),
        };
        let Ok(identity) = NetworkIdentity::new(explicit_id.as_deref(), metadata) else {
            return;
        };
        let mut state = self.inner.lock().unwrap();
        let same_identity = state.network_identity.status == identity.status
            && (state.network_identity.compare(&identity)
                == crate::network_identity::IdentityComparison::Same
                || (state.network_identity.status == IdentityStatus::Unknown
                    && identity.status == IdentityStatus::Unknown));
        if same_identity {
            return;
        }
        let score_path = network_scores_path(&self.root, &identity);
        let mut scores = load_network_scores(&self.root, &identity, &score_path);
        let inherited_scores = load_inherited_estimates(&self.root, &score_path);
        for bridge in &state.bridges {
            scores.entry(bridge.safe_id()).or_default();
        }
        let mut queue = state
            .bridges
            .iter()
            .filter(|bridge| {
                !state.active_tests.contains(&bridge.safe_id())
                    && !scores
                        .get(&bridge.safe_id())
                        .is_some_and(|score| score.rejected_at.is_some())
            })
            .map(Bridge::safe_id)
            .collect();
        sort_testing_queue(&mut queue, &scores, &inherited_scores);
        state.queue = queue;
        state.scores = scores;
        state.inherited_scores = inherited_scores;
        state.score_path = score_path;
        state.network_identity = identity;
        state.network_generation = state.network_generation.wrapping_add(1);
        state
            .events
            .push("network identity changed; restored isolated bridge history".into());
        let _ = save_scores(&state.score_path, &state.scores);
        drop(state);
        self.publish_update();
    }
    fn assess_network_health(&self) {
        #[cfg(not(test))]
        let destinations = self
            .inner
            .lock()
            .unwrap()
            .settings
            .network_probe_destinations
            .clone();
        #[cfg(test)]
        let round = network_health::ProbeRound {
            succeeded: network_health::RECOVERY_THRESHOLD as usize,
            failed: 0,
        };
        #[cfg(not(test))]
        let round =
            network_health::probe_destinations(&destinations, network_health::PROBE_TIMEOUT);
        self.observe_network_health_round(round);
    }
    pub(crate) fn observe_network_health_round(&self, round: network_health::ProbeRound) {
        let now_ms = self
            .network_health_clock
            .elapsed()
            .as_millis()
            .min(u128::from(u64::MAX)) as u64;
        self.publish_network_round(round, now_ms);
    }

    fn publish_network_round(&self, round: network_health::ProbeRound, now_ms: u64) {
        let mut state = self.inner.lock().unwrap();
        let before = state.network_health.clone();
        let previous = state.network_health.state;
        let transition = state.network_health.observe(round, now_ms);
        if transition {
            let current = state.network_health.state;
            state.events.push(format!(
                "independent network health: {} -> {} ({}/{} probe endpoints reachable)",
                network_health_name(previous),
                network_health_name(current),
                round.succeeded,
                round.total()
            ));
        }
        let changed = before.state != state.network_health.state
            || before.last_round != state.network_health.last_round
            || before.consecutive_failures != state.network_health.consecutive_failures
            || before.consecutive_successes != state.network_health.consecutive_successes
            || before.generation != state.network_health.generation;
        drop(state);
        if changed {
            self.publish_update();
        }
    }
    fn process_pending_rotation(&self) {
        let candidate = {
            let state = self.inner.lock().unwrap();
            if state.network_health.state != NetworkHealthState::Available {
                return;
            }
            if !state.settings.automatic_rotation {
                self.pending_rotations.lock().unwrap().clear();
                return;
            }
            let mut pending = self.pending_rotations.lock().unwrap();
            take_pending_rotation(&state, &mut pending)
        };
        if let Some((id, reason)) = candidate {
            self.refresh_worker(id, reason, true);
        }
    }
    fn record_health(
        &self,
        id: usize,
        pct: u8,
        circuit: bool,
        probe: ProbeSummary,
        network_generation: u64,
        health_generation: u64,
    ) {
        if self.stopping.load(Ordering::SeqCst) || !(1..=self.serving_workers).contains(&id) {
            return;
        }
        self.refresh_network_identity();
        let now = now();
        let (bridge_id, effect, score_permitted) = {
            let mut state = self.inner.lock().unwrap();
            if state.network_generation != network_generation
                || state.network_health.generation != health_generation
            {
                return;
            }
            let score_permitted = state.network_health.permits_measurements(health_generation);
            let settings = state.settings.clone();
            let worker = &mut state.workers[id - 1];
            let old_pct = worker.bootstrap;
            worker.bootstrap = pct;
            worker.last_check = now;
            if pct > old_pct {
                worker.last_progress_epoch = now;
            }
            let effect = apply_health_sample(
                worker,
                pct,
                circuit,
                probe.representative_latency_ms(),
                now,
                &settings,
            );
            (worker.bridge_id.clone(), effect, score_permitted)
        };
        if score_permitted {
            if let (Some(key), Some(kind)) = (bridge_id.as_ref(), effect.score) {
                let mut state = self.inner.lock().unwrap();
                if state.network_generation == network_generation
                    && state.network_health.generation == health_generation
                    && state.network_health.permits_measurements(health_generation)
                {
                    if let Some(score) = state.scores.get_mut(key) {
                        score.record(kind, effect.latency_ms, now, false);
                        let _ = save_scores(&state.score_path, &state.scores);
                    }
                }
            }
        }
        let automatic_rotation = self.inner.lock().unwrap().settings.automatic_rotation;
        if score_permitted && effect.rotate && automatic_rotation {
            self.pending_rotations
                .lock()
                .unwrap()
                .insert(id, effect.reason.unwrap_or("reliability-failure"));
        }
        let still_permitted = {
            let state = self.inner.lock().unwrap();
            state.network_generation == network_generation
                && state.network_health.permits_measurements(health_generation)
        };
        if !still_permitted {
            self.publish_update();
            return;
        }
        self.publish_update();
    }
    fn tester_loop(self: Arc<Self>, id: usize) {
        while self.running.load(Ordering::SeqCst) {
            let interval = self.inner.lock().unwrap().settings.tester_interval_seconds;
            if let Some((bridge_id, network_generation, health_generation)) = self.claim_test(id) {
                self.run_bridge_test(id, &bridge_id, network_generation, health_generation);
                thread::sleep(Duration::from_secs(interval));
            } else {
                thread::sleep(Duration::from_secs(interval.min(5)));
            }
        }
    }
    fn claim_test(&self, worker_id: usize) -> Option<(String, u64, u64)> {
        let mut state = self.inner.lock().unwrap();
        if state.tester_paused
            || state.network_health.state != NetworkHealthState::Available
            || !(self.serving_workers + 1..=self.serving_workers + self.tester_workers)
                .contains(&worker_id)
        {
            return None;
        }
        let now = now();
        let mut chosen = recovery_candidate(
            &state.bridges,
            &state.scores,
            &state.active_tests,
            now,
            state.settings.quarantine_retest_interval_seconds,
        );
        let is_recovery = chosen.is_some();
        if chosen.is_none() {
            let queued = state.queue.len();
            for _ in 0..queued {
                let Some(id) = state.queue.pop_front() else {
                    break;
                };
                if state.active_tests.contains(&id) {
                    state.queue.push_back(id);
                } else if state.bridges.iter().any(|b| b.safe_id() == id)
                    && !state
                        .scores
                        .get(&id)
                        .is_some_and(|score| score.rejected_at.is_some())
                {
                    chosen = Some(id);
                    break;
                }
            }
        }
        if chosen.is_none() {
            let cooldown = state.settings.bridge_cooldown_seconds;
            chosen = state
                .bridges
                .iter()
                .filter(|b| b.enabled && !state.active_tests.contains(&b.safe_id()))
                .filter(|b| {
                    state.scores.get(&b.safe_id()).is_none_or(|s| {
                        s.rejected_at.is_none()
                            && (s.last_test_epoch == 0
                                || now.saturating_sub(s.last_test_epoch) >= cooldown)
                    })
                })
                .min_by_key(|b| {
                    state
                        .scores
                        .get(&b.safe_id())
                        .map(|s| s.last_test_epoch)
                        .unwrap_or(0)
                })
                .map(Bridge::safe_id);
        }
        if let Some(id) = &chosen {
            let network_generation = state.network_generation;
            let health_generation = state.network_health.generation;
            state.active_tests.insert(id.clone());
            if is_recovery {
                state.active_recovery_tests.insert(id.clone());
            }
            let w = &mut state.workers[worker_id - 1];
            w.bridge_id = Some(id.clone());
            w.stage = "queued".into();
            w.status = "tester queued".into();
            w.reliability_state = "tester-queued".into();
            drop(state);
            self.publish_update();
            return Some((id.clone(), network_generation, health_generation));
        }
        None
    }
    fn run_bridge_test(
        &self,
        worker_id: usize,
        bridge_id: &str,
        network_generation: u64,
        health_generation: u64,
    ) {
        self.refresh_network_identity();
        let settings = {
            let mut state = self.inner.lock().unwrap();
            if state.network_generation != network_generation
                || state.network_health.generation != health_generation
            {
                state.active_tests.remove(bridge_id);
                state.active_recovery_tests.remove(bridge_id);
                if state
                    .scores
                    .get(bridge_id)
                    .is_none_or(|score| score.rejected_at.is_none())
                    && !state.queue.iter().any(|queued| queued == bridge_id)
                {
                    state.queue.push_back(bridge_id.to_string());
                }
                sort_inner_queue(&mut state);
                None
            } else {
                Some(state.settings.clone())
            }
        };
        let Some(settings) = settings else {
            self.publish_update();
            return;
        };
        self.stop(worker_id, "next-test");
        if !self.launch(worker_id, bridge_id, true) {
            self.finish_tester(
                worker_id,
                bridge_id,
                MeasurementKind::BootstrapFailure,
                None,
                "tor-start-failed",
                network_generation,
                health_generation,
            );
            return;
        }
        let start = now();
        let timeout = settings.bootstrap_timeout_seconds;
        let mut bootstrapped = false;
        let mut last_bootstrap = 0;
        let mut last_circuit = false;
        while now().saturating_sub(start) < timeout {
            thread::sleep(Duration::from_secs(2));
            let (pct, circuit) = worker::control_status(&self.root, worker_id);
            last_bootstrap = pct;
            last_circuit = circuit;
            {
                let mut state = self.inner.lock().unwrap();
                let w = &mut state.workers[worker_id - 1];
                w.bootstrap = pct;
                w.stage = "bootstrap".into();
                if pct > 0 {
                    w.status = format!("tester bootstrap {pct}%");
                }
            }
            self.publish_update();
            if pct >= 100 && circuit {
                bootstrapped = true;
                break;
            }
            let exited = !self.supervisor.is_running(worker_id).unwrap_or(false);
            if exited {
                break;
            }
        }
        if !bootstrapped {
            let (kind, stage) = classify_tester_start_failure(last_bootstrap, last_circuit);
            self.finish_tester(
                worker_id,
                bridge_id,
                kind,
                None,
                stage,
                network_generation,
                health_generation,
            );
            return;
        }
        {
            let mut state = self.inner.lock().unwrap();
            state.workers[worker_id - 1].stage = "connectivity-probes".into();
            drop(state);
            self.publish_update();
        }
        let summary = worker::probe_many_cancellable(
            Path::new("curl"),
            19059 + worker_id as u16,
            3,
            Duration::from_secs(settings.worker_connectivity_probe_timeout_seconds),
            &self.running,
        );
        let destinations = crate::destination_compatibility::parse_destinations(
            &settings.bridge_compatibility_destinations,
        )
        .unwrap_or_default();
        let compatibility = worker::probe_compatibility_destinations(
            Path::new("curl"),
            19059 + worker_id as u16,
            &destinations,
            Duration::from_secs(settings.worker_connectivity_probe_timeout_seconds),
            &self.running,
        );
        let latency = summary.representative_latency_ms();
        let kind = if !summary.connected(2) {
            MeasurementKind::ConnectionFailure
        } else if latency.is_some_and(|ms| ms < settings.excellent_latency_ms) {
            MeasurementKind::Excellent
        } else if latency.is_some_and(|ms| ms <= settings.slow_latency_ms) {
            MeasurementKind::Acceptable
        } else {
            MeasurementKind::Slow
        };
        self.finish_tester_with_compatibility(
            worker_id,
            bridge_id,
            kind,
            latency,
            kind.as_str(),
            network_generation,
            health_generation,
            compatibility,
        );
    }
    fn finish_tester(
        &self,
        worker_id: usize,
        bridge_id: &str,
        kind: MeasurementKind,
        latency: Option<u64>,
        stage: &str,
        network_generation: u64,
        health_generation: u64,
    ) {
        self.finish_tester_with_compatibility(
            worker_id,
            bridge_id,
            kind,
            latency,
            stage,
            network_generation,
            health_generation,
            Vec::new(),
        );
    }

    fn finish_tester_with_compatibility(
        &self,
        worker_id: usize,
        bridge_id: &str,
        kind: MeasurementKind,
        latency: Option<u64>,
        stage: &str,
        network_generation: u64,
        health_generation: u64,
        destination_results: Vec<DestinationResult>,
    ) {
        self.refresh_network_identity();
        let now = now();
        let mut state = self.inner.lock().unwrap();
        let score_permitted = !self.stopping.load(Ordering::SeqCst)
            && state.network_generation == network_generation
            && state.network_health.permits_measurements(health_generation);
        let was_recovery_test = state.active_recovery_tests.remove(bridge_id);
        let recovery_still_quarantined = score_permitted
            && was_recovery_test
            && state
                .scores
                .get(bridge_id)
                .is_some_and(|score| score.rejected_at.is_some());
        if score_permitted {
            if let Some(score) = state.scores.get_mut(bridge_id) {
                score.record(kind, latency, now, true);
                if !destination_results.is_empty() {
                    score.destination_compatibility = destination_results;
                }
            }
        }
        let worker = &mut state.workers[worker_id - 1];
        worker.status = if kind.successful() {
            "test passed"
        } else {
            kind.as_str()
        }
        .into();
        worker.reliability_state = "tester-complete".into();
        worker.stage = stage.into();
        worker.latency_ms = latency;
        worker.last_check = now;
        state.active_tests.remove(bridge_id);
        if !score_permitted
            && state
                .scores
                .get(bridge_id)
                .is_none_or(|score| score.rejected_at.is_none())
            && !state.queue.iter().any(|queued| queued == bridge_id)
        {
            state.queue.push_back(bridge_id.to_string());
        }
        if !score_permitted {
            sort_inner_queue(&mut state);
        }
        state
            .events
            .push(format!("Tor {worker_id} bridge test {stage}"));
        if score_permitted {
            if recovery_still_quarantined {
                let eligible = state
                    .bridges
                    .iter()
                    .find(|bridge| bridge.safe_id() == bridge_id)
                    .zip(state.scores.get(bridge_id))
                    .is_some_and(|(bridge, score)| recovery_eligible(bridge, score));
                if eligible {
                    if let Some(score) = state.scores.get_mut(bridge_id) {
                        score.recover();
                    }
                    state.events.push(
                        "quarantined bridge recovered after successful local tester verification"
                            .into(),
                    );
                } else {
                    let interval = state.settings.quarantine_retest_interval_seconds;
                    if let Some(score) = state.scores.get_mut(bridge_id) {
                        schedule_recovery_retry(score, now, interval, !kind.successful());
                    }
                    state.events.push("quarantined bridge recovery did not meet serving eligibility; retry scheduled".into());
                }
            } else if let Some(reason) = quarantine_reason(&state, bridge_id, now) {
                let interval = state.settings.quarantine_retest_interval_seconds;
                if let Some(score) = state.scores.get_mut(bridge_id) {
                    score.mark_rejected(now, &reason);
                    score.next_recovery_epoch = now.saturating_add(interval.min(86_400));
                }
                state.queue.retain(|id| id != bridge_id);
                state.events.push(format!("bridge quarantined: {reason}"));
            }
            let _ = save_scores(&state.score_path, &state.scores);
        }
        drop(state);
        self.publish_update();
    }
    pub fn status_json(&self) -> String {
        let state = self.inner.lock().unwrap();
        let revision = self.revision();
        let workers = state.workers.iter().map(|w| format!(
            "{{\"id\":{},\"port\":{},\"status\":\"{}\",\"bridge_id\":{},\"bridge_key\":{},\"bridge_type\":{},\"latency_ms\":{},\"bootstrap\":{},\"failures\":{},\"connection_failures\":{},\"last_check\":{},\"rotations\":{},\"last_rotation\":{},\"stage\":\"{}\",\"reliability_state\":\"{}\",\"slow_checks\":{},\"recovery_checks\":{},\"recovery_required\":{},\"rotation_reason\":{}}}",
            w.id, w.port, esc(&w.status), optstr(&w.bridge_id.as_deref().map(short_id)), optstr(&w.bridge_id), optstr(&w.bridge_type), optnum(w.latency_ms), w.bootstrap, w.failures, w.connection_failures, w.last_check, w.rotations, w.last_rotation_epoch, esc(&w.stage), esc(&w.reliability_state), w.slow_checks, w.recovery_checks, state.settings.recovery_success_checks, optstr(&w.rotation_reason)
        )).collect::<Vec<_>>().join(",");
        let bridges = state.bridges.iter().map(|b| {
            let score = state.scores.get(&b.safe_id()).cloned().unwrap_or_default();
            let assigned = state.workers.iter().find(|w| w.bridge_id.as_deref() == Some(b.safe_id().as_str())).map(|w| w.id);
            let history = score.history.iter().map(|m| format!("{{\"at\":{},\"latency_ms\":{},\"result\":\"{}\",\"tester\":{}}}", m.at, optnum(m.latency_ms), m.kind.as_str(), m.tester)).collect::<Vec<_>>().join(",");
            let compatibility = score.destination_compatibility.iter().map(|result| format!("{{\"destination\":\"{}\",\"outcome\":\"{}\",\"status_code\":{},\"latency_ms\":{},\"observed_at\":{}}}", esc(&result.url), result.outcome.as_str(), optnum(result.status_code), optnum(result.latency_ms), result.observed_at)).collect::<Vec<_>>().join(",");
            format!("{{\"id\":\"{}\",\"short_id\":\"{}\",\"type\":\"{}\",\"endpoint_host\":\"{}\",\"endpoint_port\":{},\"webtunnel_host\":{},\"transport_mode\":{},\"score\":{},\"rank\":\"{}\",\"rank_score\":{:.2},\"last_test\":{},\"last_tester_result\":{},\"last_success\":{},\"last_failure\":{},\"successes\":{},\"connection_failures\":{},\"bootstrap_failures\":{},\"circuit_failures\":{},\"failure_streak\":{},\"bootstrap_reliability\":{:.3},\"connectivity_reliability\":{:.3},\"completed_tests\":{},\"tester_tests\":{},\"avg_latency_ms\":{},\"latency_history\":[{}],\"destination_compatibility\":[{}],\"result\":\"{}\",\"assigned_worker\":{},\"rejected\":{}}}",
                b.safe_id(), b.short_id(), b.transport, esc(&b.endpoint_host), b.endpoint_port, optstr(&b.webtunnel_host), optstr(&b.transport_mode), score.value, score.rank(), score.rank_score(), score.last_test_epoch, optstr(&score.last_tester_result.map(|k| k.as_str().to_string())), score.last_success_epoch, score.last_failure_epoch, score.successes, score.connection_failures, score.bootstrap_failures, score.circuit_failures, score.failure_streak, score.bootstrap_reliability, score.connectivity_reliability, score.completed_tests, score.tester_tests, optnum(score.avg_latency_ms), history, compatibility, score.last_tester_result.map(MeasurementKind::as_str).unwrap_or("untested"), optnum(assigned.map(|n| n as u64)), score.rejected_at.is_some())
        }).collect::<Vec<_>>().join(",");
        let rejected = state.scores.iter().filter(|(_,s)| s.rejected_at.is_some()).map(|(id,s)| format!("{{\"id\":\"{}\",\"score\":{},\"rank\":\"{}\",\"rejected_at\":{},\"reason\":{}}}", esc(&short_id(id)),s.value,s.rank(),optnum(s.rejected_at),optstr(&s.rejection_reason)).to_string()).collect::<Vec<_>>().join(",");
        let xray_selected = crate::xray::selected_backend(self.serving_workers);
        let xray_running = self
            .xray
            .lock()
            .unwrap()
            .as_mut()
            .is_some_and(|c| c.try_wait().ok().flatten().is_none());
        let metrics = crate::metrics::sample();
        let cpu = metrics
            .cpu_percent
            .map(|v| format!("{v:.1}"))
            .unwrap_or("null".into());
        let memory = metrics
            .memory_bytes
            .map(|v| v.to_string())
            .unwrap_or("null".into());
        let healthy_workers = state.workers[..self.serving_workers]
            .iter()
            .filter(|w| matches!(w.reliability_state.as_str(), "healthy" | "acceptable"))
            .count();
        let eligible = Self::eligible_bridge_count_locked(&state);
        let pool_state = if self.running.load(Ordering::SeqCst) {
            "running"
        } else if eligible >= self.serving_workers {
            "ready"
        } else {
            "setup-required"
        };
        let identity_status = match state.network_identity.status {
            IdentityStatus::Verified => "verified",
            IdentityStatus::Incomplete => "incomplete",
            IdentityStatus::Unknown => "unknown",
        };
        let network_health = &state.network_health;
        let network_health_state = network_health_name(network_health.state);
        format!("{{\"stream_id\":\"{}\",\"revision\":{revision},\"pool_state\":\"{pool_state}\",\"network_identity\":{{\"status\":\"{identity_status}\",\"stable_id\":{}}},\"network_health\":{{\"state\":\"{network_health_state}\",\"consecutive_failures\":{},\"consecutive_successes\":{},\"generation\":{},\"last_transition_ms\":{},\"probe_successes\":{},\"probe_failures\":{}}},\"eligible_bridge_count\":{eligible},\"pool_required\":{},\"pool_can_initialize\":{},\"workers\":[{workers}],\"bridges\":[{bridges}],\"rejected_bridges\":[{rejected}],\"bridge_count\":{},\"healthy_workers\":{},\"tester_queue\":{},\"active_tests\":{},\"uptime_seconds\":{},\"tester_paused\":{},\"xray_running\":{},\"xray_selected\":{},\"metrics\":{{\"cpu_percent\":{cpu},\"memory_bytes\":{memory}}},\"settings\":{},\"events\":[{}]}}",
            self.stream_id, optstr(&state.network_identity.stable_id), network_health.consecutive_failures, network_health.consecutive_successes, network_health.generation, network_health.last_transition_ms, network_health.last_round.succeeded, network_health.last_round.failed, self.serving_workers, !self.running.load(Ordering::SeqCst), state.bridges.len(), healthy_workers, state.queue.len(), state.active_tests.len(), now()-state.started, state.tester_paused, xray_running, optstr(&xray_selected), settings_json(&state.settings), state.events.iter().rev().take(8).map(|e|format!("\"{}\"",esc(e))).collect::<Vec<_>>().join(","))
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct HealthEffect {
    score: Option<MeasurementKind>,
    latency_ms: Option<u64>,
    rotate: bool,
    reason: Option<&'static str>,
}
pub fn apply_health_sample(
    worker: &mut Worker,
    bootstrap: u8,
    circuit: bool,
    latency: Option<u64>,
    now: u64,
    settings: &Settings,
) -> HealthEffect {
    let mut effect = HealthEffect {
        latency_ms: latency,
        ..HealthEffect::default()
    };
    if bootstrap < 100 || !circuit {
        if now.saturating_sub(worker.bootstrap_started_epoch) >= settings.bootstrap_timeout_seconds
            && !worker.bootstrap_failure_recorded
        {
            worker.bootstrap_failure_recorded = true;
            worker.failures = worker.failures.saturating_add(1);
            worker.status = "bootstrap-timeout".into();
            worker.reliability_state = "bootstrap-failed".into();
            effect.score = Some(MeasurementKind::BootstrapFailure);
            effect.rotate = true;
            effect.reason = Some("repeated-bootstrap-failure");
        } else if !worker.bootstrap_failure_recorded {
            worker.status = "bootstrapping".into();
            worker.reliability_state = "bootstrapping".into();
            effect.score = None;
        }
        return effect;
    }
    worker.bootstrap = 100;
    let Some(ms) = latency else {
        worker.connection_failures = worker.connection_failures.saturating_add(1);
        worker.failures = worker.failures.saturating_add(1);
        effect.score = Some(MeasurementKind::ConnectionFailure);
        if worker.connection_failures >= settings.failure_threshold {
            worker.status = "disconnected".into();
            worker.reliability_state = "disconnected".into();
            effect.rotate = true;
            effect.reason = Some("connection-failure-threshold");
        } else {
            // Keep a previously serving worker eligible through transient failures.
            worker.status = "suspect".into();
        }
        return effect;
    };
    worker.connection_failures = 0;
    worker.failures = 0;
    worker.slow_checks = 0;
    worker.recovery_checks = 0;
    worker.status = if ms > settings.slow_latency_ms {
        "slow"
    } else if ms < settings.excellent_latency_ms {
        "healthy"
    } else {
        "acceptable"
    }
    .into();
    // Slow success remains serving-eligible; latency informs ranking only.
    worker.reliability_state = if ms < settings.excellent_latency_ms {
        "healthy".into()
    } else {
        "acceptable".into()
    };
    effect.score = Some(if ms > settings.slow_latency_ms {
        MeasurementKind::Slow
    } else if ms < settings.excellent_latency_ms {
        MeasurementKind::Excellent
    } else {
        MeasurementKind::Acceptable
    });
    effect
}
fn initial_assignments(
    bridges: &[Bridge],
    scores: &HashMap<String, Score>,
    serving_workers: usize,
) -> Vec<Option<String>> {
    let mut used = HashSet::new();
    (1..=serving_workers)
        .map(|_| {
            let chosen = bridges
                .iter()
                .filter(|b| {
                    b.enabled
                        && !scores
                            .get(&b.safe_id())
                            .is_some_and(|s| s.rejected_at.is_some())
                })
                .filter(|b| !used.contains(&b.safe_id()))
                .max_by(|a, b| compare_bridges(a, b, scores))
                .map(Bridge::safe_id);
            if let Some(id) = &chosen {
                used.insert(id.clone());
            }
            chosen
        })
        .collect()
}
fn select_bridge(state: &Inner, worker_id: usize, verified_only: bool) -> Option<String> {
    let current = state
        .workers
        .get(worker_id - 1)
        .and_then(|w| w.bridge_id.as_deref());
    let used = state
        .workers
        .iter()
        .filter(|w| w.id != worker_id && !w.is_tester)
        .filter_map(|w| w.bridge_id.as_deref())
        .collect::<HashSet<_>>();
    state
        .bridges
        .iter()
        .filter(|b| {
            b.enabled
                && Some(b.safe_id().as_str()) != current
                && !used.contains(b.safe_id().as_str())
        })
        .filter(|b| {
            let score = state.scores.get(&b.safe_id()).cloned().unwrap_or_default();
            score.rejected_at.is_none()
                && score.value >= 40
                && (!verified_only
                    || score
                        .last_tester_result
                        .is_some_and(MeasurementKind::successful))
        })
        .max_by(|a, b| compare_bridges(a, b, &state.scores))
        .map(Bridge::safe_id)
}
fn compare_bridges(a: &Bridge, b: &Bridge, scores: &HashMap<String, Score>) -> std::cmp::Ordering {
    let sa = scores.get(&a.safe_id()).cloned().unwrap_or_default();
    let sb = scores.get(&b.safe_id()).cloned().unwrap_or_default();
    let age_a = now().saturating_sub(sa.last_test_epoch);
    let age_b = now().saturating_sub(sb.last_test_epoch);
    sa.rank_score()
        .total_cmp(&sb.rank_score())
        .then_with(|| freshness(age_a).cmp(&freshness(age_b)))
        .then_with(|| b.priority.cmp(&a.priority))
}
fn freshness(age: u64) -> i32 {
    if age == 0 {
        3
    } else if age < 3600 {
        2
    } else if age < 86400 {
        1
    } else {
        0
    }
}
fn recovery_due_at(score: &Score, interval_seconds: u64) -> Option<u64> {
    let quarantined_at = score.rejected_at?;
    Some(if score.next_recovery_epoch == 0 {
        quarantined_at.saturating_add(interval_seconds)
    } else {
        score.next_recovery_epoch
    })
}
fn recovery_candidate(
    bridges: &[Bridge],
    scores: &HashMap<String, Score>,
    active_tests: &HashSet<String>,
    now: u64,
    interval_seconds: u64,
) -> Option<String> {
    bridges
        .iter()
        .filter(|bridge| bridge.enabled)
        .filter_map(|bridge| {
            let id = bridge.safe_id();
            if active_tests.contains(&id) {
                return None;
            }
            let score = scores.get(&id)?;
            let rejected_at = score.rejected_at?;
            let due_at = recovery_due_at(score, interval_seconds)?;
            (due_at <= now).then_some((rejected_at, id))
        })
        .min_by(|(left_at, left_id), (right_at, right_id)| {
            left_at.cmp(right_at).then_with(|| left_id.cmp(right_id))
        })
        .map(|(_, id)| id)
}
fn recovery_eligible(bridge: &Bridge, score: &Score) -> bool {
    bridge.enabled
        && score.value >= 40
        && score
            .last_tester_result
            .is_some_and(MeasurementKind::successful)
}
fn recovery_backoff_seconds(interval_seconds: u64, attempts: u32) -> u64 {
    let multiplier = 1u64
        .checked_shl(attempts.saturating_sub(1).min(31))
        .unwrap_or(u64::MAX);
    interval_seconds.saturating_mul(multiplier).min(86_400)
}
fn schedule_recovery_retry(score: &mut Score, now: u64, interval_seconds: u64, failed: bool) {
    if failed {
        score.recovery_attempts = score.recovery_attempts.saturating_add(1);
    }
    let delay = if failed {
        recovery_backoff_seconds(interval_seconds, score.recovery_attempts.max(1))
    } else {
        interval_seconds.min(86_400)
    };
    score.next_recovery_epoch = now.saturating_add(delay);
}
fn quarantine_reason(state: &Inner, bridge_id: &str, now: u64) -> Option<String> {
    let settings = &state.settings;
    if !settings.auto_remove_low_score {
        return None;
    }
    let Some(score) = state.scores.get(bridge_id) else {
        return None;
    };
    if score.tester_tests < settings.auto_remove_min_tests as u64
        || score.value >= settings.auto_remove_below_score
    {
        return None;
    }
    let recent = state
        .scores
        .values()
        .flat_map(|s| s.history.iter())
        .filter(|m| m.tester && now.saturating_sub(m.at) <= 600)
        .collect::<Vec<_>>();
    let successes = recent.iter().filter(|m| m.kind.successful()).count();
    let outages = recent
        .iter()
        .filter(|m| {
            matches!(
                m.kind,
                MeasurementKind::BootstrapFailure
                    | MeasurementKind::CircuitFailure
                    | MeasurementKind::ConnectionFailure
            )
        })
        .count();
    if outages >= 6 && successes == 0 {
        return None;
    }
    let recent_pool_success = state
        .scores
        .values()
        .any(|s| s.last_success_epoch > 0 && now.saturating_sub(s.last_success_epoch) <= 3600);
    recent_pool_success.then(|| {
        format!(
            "score {} below threshold {} after {} tester checks; recent pool success within 3600 seconds",
            score.value, settings.auto_remove_below_score, score.tester_tests
        )
    })
}
fn settings_json(s: &Settings) -> String {
    format!("{{\"health_check_seconds\":{},\"failure_threshold\":{},\"slow_latency_ms\":{},\"excellent_latency_ms\":{},\"slow_checks_threshold\":{},\"recovery_success_checks\":{},\"bootstrap_timeout_seconds\":{},\"auto_remove_low_score\":{},\"auto_remove_min_tests\":{},\"auto_remove_below_score\":{},\"tester_interval_seconds\":{},\"bridge_cooldown_seconds\":{},\"automatic_rotation\":{},\"selection_strategy\":\"{}\",\"custom_serving_workers\":{},\"custom_tester_workers\":{},\"network_probe_destinations\":\"{}\",\"bridge_compatibility_destinations\":\"{}\",\"quarantine_retest_interval_seconds\":{},\"dns_query_timeout_seconds\":{},\"dns_resolution_timeout_seconds\":{},\"tor_socks_connect_timeout_seconds\":{},\"tor_socks_handshake_timeout_seconds\":{},\"worker_connectivity_probe_timeout_seconds\":{}}}", s.health_check_seconds,s.failure_threshold,s.slow_latency_ms,s.excellent_latency_ms,s.slow_checks_threshold,s.recovery_success_checks,s.bootstrap_timeout_seconds,s.auto_remove_low_score,s.auto_remove_min_tests,s.auto_remove_below_score,s.tester_interval_seconds,s.bridge_cooldown_seconds,s.automatic_rotation,esc(&s.selection_strategy),s.custom_serving_workers,s.custom_tester_workers,esc(&s.network_probe_destinations),esc(&s.bridge_compatibility_destinations),s.quarantine_retest_interval_seconds,s.dns_query_timeout_seconds,s.dns_resolution_timeout_seconds,s.tor_socks_connect_timeout_seconds,s.tor_socks_handshake_timeout_seconds,s.worker_connectivity_probe_timeout_seconds)
}
fn network_health_name(state: NetworkHealthState) -> &'static str {
    match state {
        NetworkHealthState::Available => "available",
        NetworkHealthState::Degraded => "degraded",
        NetworkHealthState::Unavailable => "unavailable",
        NetworkHealthState::Unknown => "unknown",
        NetworkHealthState::Recovering => "recovering",
    }
}
fn take_pending_rotation(
    state: &Inner,
    pending: &mut BTreeMap<usize, &'static str>,
) -> Option<(usize, &'static str)> {
    while let Some((&id, &reason)) = pending.iter().next() {
        let healthy = state
            .workers
            .get(id.saturating_sub(1))
            .is_some_and(|worker| {
                matches!(worker.reliability_state.as_str(), "healthy" | "acceptable")
            });
        pending.remove(&id);
        if !healthy {
            return Some((id, reason));
        }
    }
    None
}
fn network_scores_path(root: &std::path::Path, identity: &NetworkIdentity) -> PathBuf {
    let (namespace, id) = match identity.status {
        IdentityStatus::Verified => (
            "verified",
            identity.stable_id.as_deref().unwrap_or("unknown"),
        ),
        IdentityStatus::Incomplete => (
            "incomplete",
            identity.stable_id.as_deref().unwrap_or("unknown"),
        ),
        IdentityStatus::Unknown => ("unknown", "unknown"),
    };
    root.join("data/network-rankings")
        .join(namespace)
        .join(format!("{id}.json"))
}
fn load_inherited_estimates(
    root: &std::path::Path,
    active_path: &std::path::Path,
) -> HashMap<String, InheritedEstimate> {
    const PRIOR_SAMPLES: f64 = 4.0;
    const PRIOR_SCORE: f64 = 60.0;
    let directory = root.join("data/network-rankings/verified");
    let Ok(entries) = fs::read_dir(directory) else {
        return HashMap::new();
    };
    let mut paths = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            entry
                .file_type()
                .ok()
                .filter(|kind| kind.is_file())
                .map(|_| entry.path())
        })
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "json")
        })
        .filter(|path| path != active_path)
        .collect::<Vec<_>>();
    paths.sort();
    let mut totals = HashMap::<String, (f64, usize)>::new();
    for path in paths {
        for (id, score) in load_valid_history_scores(&path) {
            let samples = score.history.len();
            let total = totals.entry(id).or_default();
            total.0 += score.rank_score() * samples as f64;
            total.1 = total.1.saturating_add(samples);
        }
    }
    totals
        .into_iter()
        .map(|(id, (weighted_score, samples))| {
            let estimate =
                (weighted_score + PRIOR_SCORE * PRIOR_SAMPLES) / (samples as f64 + PRIOR_SAMPLES);
            (
                id,
                InheritedEstimate {
                    score: estimate,
                    samples,
                },
            )
        })
        .collect()
}
fn load_valid_history_scores(path: &std::path::Path) -> HashMap<String, Score> {
    let Ok(text) = fs::read_to_string(path) else {
        return HashMap::new();
    };
    if !text.trim_start().starts_with("{\"entries\":[") || !text.trim_end().ends_with("]}") {
        return HashMap::new();
    }
    let parsed = load_scores(path);
    parsed
        .into_iter()
        .filter(|(id, score)| {
            if score.history.is_empty() || score.history.len() > HISTORY_LIMIT {
                return false;
            }
            let Some(line) = text
                .lines()
                .find(|line| field(line, "id").as_deref() == Some(id.as_str()))
            else {
                return false;
            };
            if !line.contains("\"value\":")
                || !line.contains("\"bootstrap_reliability\":")
                || !line.contains("\"connectivity_reliability\":")
            {
                return false;
            }
            let Some(history) = field(line, "history") else {
                return false;
            };
            let items = history.split(';').collect::<Vec<_>>();
            items.len() == score.history.len()
                && items.iter().all(|item| {
                    let fields = item.split(':').collect::<Vec<_>>();
                    fields.len() == 4
                        && fields[0].parse::<u64>().is_ok()
                        && MeasurementKind::parse(fields[1]).is_some()
                        && (fields[2] == "-" || fields[2].parse::<u64>().is_ok())
                        && matches!(fields[3], "0" | "1")
                })
        })
        .collect()
}
fn testing_priority(
    id: &str,
    scores: &HashMap<String, Score>,
    inherited: &HashMap<String, InheritedEstimate>,
) -> f64 {
    if let Some(local) = scores.get(id).filter(|score| !score.history.is_empty()) {
        local.rank_score()
    } else {
        inherited
            .get(id)
            .map(|estimate| estimate.score)
            .unwrap_or(60.0)
    }
}
fn testing_sample_count(
    id: &str,
    scores: &HashMap<String, Score>,
    inherited: &HashMap<String, InheritedEstimate>,
) -> usize {
    scores
        .get(id)
        .filter(|score| !score.history.is_empty())
        .map(|score| score.history.len())
        .or_else(|| inherited.get(id).map(|estimate| estimate.samples))
        .unwrap_or(0)
}
fn sort_testing_queue(
    queue: &mut VecDeque<String>,
    scores: &HashMap<String, Score>,
    inherited: &HashMap<String, InheritedEstimate>,
) {
    let mut queued = queue.drain(..).collect::<Vec<_>>();
    queued.sort_by(|left, right| {
        testing_priority(right, scores, inherited)
            .total_cmp(&testing_priority(left, scores, inherited))
            .then_with(|| {
                testing_sample_count(right, scores, inherited)
                    .cmp(&testing_sample_count(left, scores, inherited))
            })
            .then_with(|| left.cmp(right))
    });
    queue.extend(queued);
}
fn sort_inner_queue(state: &mut Inner) {
    let mut queue = std::mem::take(&mut state.queue);
    sort_testing_queue(&mut queue, &state.scores, &state.inherited_scores);
    state.queue = queue;
}
fn load_network_scores(
    root: &std::path::Path,
    identity: &NetworkIdentity,
    path: &std::path::Path,
) -> HashMap<String, Score> {
    if path.exists() {
        return load_scores(path);
    }
    match identity.status {
        IdentityStatus::Unknown => {
            // Keep old, unattributed history only in the shared unknown context.
            load_scores(&root.join("data/bridge-scores.json"))
        }
        IdentityStatus::Verified | IdentityStatus::Incomplete => HashMap::new(),
    }
}
fn save_scores(path: &std::path::Path, scores: &HashMap<String, Score>) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(parent, fs::Permissions::from_mode(0o700))?;
        }
    }
    let tmp = path.with_extension("json.tmp");
    let mut entries = scores
        .iter()
        .map(|(id, s)| score_entry(id, s))
        .collect::<Vec<_>>();
    entries.sort();
    let text = format!("{{\"entries\":[\n{}\n]}}\n", entries.join(",\n"));
    fs::write(&tmp, text)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600))?;
    }
    fs::rename(tmp, path)
}
fn score_entry(id: &str, s: &Score) -> String {
    let history = s
        .history
        .iter()
        .map(|m| {
            format!(
                "{}:{}:{}:{}",
                m.at,
                m.kind.as_str(),
                m.latency_ms
                    .map(|x| x.to_string())
                    .unwrap_or_else(|| "-".into()),
                u8::from(m.tester)
            )
        })
        .collect::<Vec<_>>()
        .join(";");
    let destinations = s
        .destination_compatibility
        .iter()
        .map(|result| {
            format!(
                "{}:{}:{}:{}:{}",
                hex_encode(result.url.as_bytes()),
                result.outcome.as_str(),
                result
                    .status_code
                    .map(|code| code.to_string())
                    .unwrap_or_else(|| "-".into()),
                result
                    .latency_ms
                    .map(|latency| latency.to_string())
                    .unwrap_or_else(|| "-".into()),
                result.observed_at
            )
        })
        .collect::<Vec<_>>()
        .join(";");
    format!("{{\"id\":\"{}\",\"value\":{},\"successes\":{},\"connection_failures\":{},\"bootstrap_failures\":{},\"circuit_failures\":{},\"completed_tests\":{},\"tester_tests\":{},\"avg_latency_ms\":{},\"bootstrap_reliability\":{:.4},\"connectivity_reliability\":{:.4},\"last_test_epoch\":{},\"last_tester_result\":{},\"last_success_epoch\":{},\"last_failure_epoch\":{},\"failure_streak\":{},\"rejected_at\":{},\"rejection_reason\":{},\"last_quarantined_at\":{},\"last_quarantine_reason\":{},\"recovery_attempts\":{},\"next_recovery_epoch\":{},\"history\":\"{}\",\"destination_compatibility\":\"{}\"}}", esc(id),s.value,s.successes,s.connection_failures,s.bootstrap_failures,s.circuit_failures,s.completed_tests,s.tester_tests,optnum(s.avg_latency_ms),s.bootstrap_reliability,s.connectivity_reliability,s.last_test_epoch,optstr(&s.last_tester_result.map(|k|k.as_str().to_string())),s.last_success_epoch,s.last_failure_epoch,s.failure_streak,optnum(s.rejected_at),optstr(&s.rejection_reason),optnum(s.last_quarantined_at),optstr(&s.last_quarantine_reason),s.recovery_attempts,s.next_recovery_epoch,history,destinations)
}
fn hex_encode(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn hex_decode(value: &str) -> Option<String> {
    if value.len() % 2 != 0 {
        return None;
    }
    let bytes = (0..value.len())
        .step_by(2)
        .map(|index| u8::from_str_radix(&value[index..index + 2], 16).ok())
        .collect::<Option<Vec<_>>>()?;
    String::from_utf8(bytes).ok()
}

fn load_scores(path: &std::path::Path) -> HashMap<String, Score> {
    let Ok(text) = fs::read_to_string(path) else {
        return HashMap::new();
    };
    let mut out = HashMap::new();
    for line in text.lines() {
        if let Some(id) = field(line, "id") {
            let mut score = Score::default();
            score.value = number(line, "value").min(100) as u8;
            score.successes = number(line, "successes");
            score.connection_failures =
                number(line, "connection_failures").max(number(line, "checks_bad"));
            score.bootstrap_failures =
                number(line, "bootstrap_failures").max(number(line, "failures"));
            score.circuit_failures = number(line, "circuit_failures");
            score.completed_tests = number(line, "completed_tests");
            score.tester_tests = number(line, "tester_tests");
            score.avg_latency_ms = optional_number(line, "avg_latency_ms");
            score.bootstrap_reliability = float_number(line, "bootstrap_reliability")
                .unwrap_or(0.5)
                .clamp(0.0, 1.0);
            score.connectivity_reliability = float_number(line, "connectivity_reliability")
                .unwrap_or(0.5)
                .clamp(0.0, 1.0);
            score.last_test_epoch = number(line, "last_test_epoch");
            score.last_tester_result = field(line, "last_tester_result")
                .and_then(|result| MeasurementKind::parse(&result));
            score.last_success_epoch = number(line, "last_success_epoch");
            score.last_failure_epoch = number(line, "last_failure_epoch");
            score.failure_streak = number(line, "failure_streak").min(u32::MAX as u64) as u32;
            score.rejected_at = optional_number(line, "rejected_at");
            score.rejection_reason = field(line, "rejection_reason");
            score.last_quarantined_at =
                optional_number(line, "last_quarantined_at").or(score.rejected_at);
            score.last_quarantine_reason =
                field(line, "last_quarantine_reason").or_else(|| score.rejection_reason.clone());
            score.recovery_attempts = number(line, "recovery_attempts").min(u32::MAX as u64) as u32;
            score.next_recovery_epoch = number(line, "next_recovery_epoch");
            if let Some(destinations) = field(line, "destination_compatibility") {
                for item in destinations.split(';').filter(|item| !item.is_empty()) {
                    let parts = item.split(':').collect::<Vec<_>>();
                    if parts.len() != 5 {
                        continue;
                    }
                    let (Some(url), Some(outcome), Ok(observed_at)) = (
                        hex_decode(parts[0]),
                        crate::destination_compatibility::DestinationOutcome::parse(parts[1]),
                        parts[4].parse(),
                    ) else {
                        continue;
                    };
                    score.destination_compatibility.push(DestinationResult {
                        url,
                        outcome,
                        status_code: if parts[2] == "-" {
                            None
                        } else {
                            parts[2].parse().ok()
                        },
                        latency_ms: if parts[3] == "-" {
                            None
                        } else {
                            parts[3].parse().ok()
                        },
                        observed_at,
                    });
                }
            }
            if let Some(history) = field(line, "history") {
                for item in history.split(';').filter(|v| !v.is_empty()) {
                    let p = item.split(':').collect::<Vec<_>>();
                    if p.len() != 4 {
                        continue;
                    }
                    let (Ok(at), Some(kind)) = (p[0].parse(), MeasurementKind::parse(p[1])) else {
                        continue;
                    };
                    let latency_ms = if p[2] == "-" { None } else { p[2].parse().ok() };
                    score.history.push_back(crate::scoring::Measurement {
                        at,
                        kind,
                        latency_ms,
                        tester: p[3] == "1",
                    });
                }
                while score.history.len() > HISTORY_LIMIT {
                    score.history.pop_front();
                }
            }
            if score.history.is_empty() && score.value == 60 {
                score.value = (60i64 + score.successes as i64 * 3
                    - score.connection_failures as i64 * 8
                    - score.bootstrap_failures as i64 * 12)
                    .clamp(0, 100) as u8;
            }
            out.insert(id, score);
        }
    }
    out
}
fn field(line: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\":\"");
    let start = line.find(&needle)? + needle.len();
    let end = line[start..].find('"')? + start;
    Some(line[start..end].to_string())
}
fn number(line: &str, key: &str) -> u64 {
    let needle = format!("\"{key}\":");
    let Some(start) = line.find(&needle) else {
        return 0;
    };
    let Some(rest) = line.get(start + needle.len()..) else {
        return 0;
    };
    if rest.starts_with("null") {
        return 0;
    }
    rest.chars()
        .take_while(|c| c.is_ascii_digit())
        .collect::<String>()
        .parse()
        .unwrap_or(0)
}
fn optional_number(line: &str, key: &str) -> Option<u64> {
    let needle = format!("\"{key}\":");
    let rest = line.get(line.find(&needle)? + needle.len()..)?;
    if rest.starts_with("null") {
        None
    } else {
        rest.chars()
            .take_while(|c| c.is_ascii_digit())
            .collect::<String>()
            .parse()
            .ok()
    }
}
fn float_number(line: &str, key: &str) -> Option<f64> {
    let needle = format!("\"{key}\":");
    let rest = line.get(line.find(&needle)? + needle.len()..)?;
    rest.chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.' || *c == '-')
        .collect::<String>()
        .parse()
        .ok()
}
fn short_id(id: &str) -> String {
    let s = id.rsplit(':').next().unwrap_or(id);
    format!(
        "{}:{}",
        id.split(':').next().unwrap_or("bridge"),
        &s[..8.min(s.len())]
    )
}
fn esc(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', " ")
}
fn optstr(s: &Option<String>) -> String {
    s.as_ref()
        .map(|x| format!("\"{}\"", esc(x)))
        .unwrap_or_else(|| "null".into())
}
fn optnum<T: ToString>(n: Option<T>) -> String {
    n.map(|x| x.to_string()).unwrap_or_else(|| "null".into())
}
pub(crate) fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn classify_tester_start_failure(
    bootstrap_percent: u8,
    circuit_established: bool,
) -> (MeasurementKind, &'static str) {
    if bootstrap_percent >= 100 && !circuit_established {
        (MeasurementKind::CircuitFailure, "tor-circuit-failed")
    } else {
        (
            MeasurementKind::BootstrapFailure,
            "bridge-connection-failed",
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn network_health_revision_tracks_counters_and_transitions() {
        let root =
            std::env::temp_dir().join(format!("chetor-network-revision-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let manager = Manager::load(root.clone()).unwrap();
        let notifier = Arc::new(crate::revision::RevisionNotifier::new());
        manager.attach_revision_notifier(Arc::clone(&notifier));
        manager.publish_network_round(network_health::ProbeRound::default(), 0);
        assert_eq!(notifier.revision(), 0);
        let round = network_health::ProbeRound {
            succeeded: 2,
            failed: 0,
        };
        manager.publish_network_round(round, 1);
        let first = notifier.revision();
        assert!(first > 0);
        manager.publish_network_round(round, 2);
        assert!(notifier.revision() > first);
        manager.publish_network_round(round, 3);
        assert_eq!(
            manager.network_health_snapshot().state,
            NetworkHealthState::Available
        );
        assert!(notifier
            .diagnostics
            .snapshot()
            .iter()
            .any(|event| event.source == "network_health" && event.detail == "available"));
        let before = notifier.revision();
        manager
            .inner
            .lock()
            .unwrap()
            .network_health
            .last_transition_ms += 1;
        manager.notify_worker_changes();
        assert_eq!(notifier.revision(), before);
        notifier.shutdown();
        manager.publish_network_round(
            network_health::ProbeRound {
                succeeded: 0,
                failed: 2,
            },
            4,
        );
        manager.shutdown();
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn custom_revision_tracks_published_worker_changes() {
        let root =
            std::env::temp_dir().join(format!("chetor-custom-revision-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let manager = Manager::load(root.clone()).unwrap();
        let notifier = Arc::new(crate::revision::RevisionNotifier::new());
        manager.attach_revision_notifier(Arc::clone(&notifier));
        manager.publish_update();
        assert_eq!(notifier.revision(), 0);
        manager.inner.lock().unwrap().workers[0].bootstrap = 45;
        manager.publish_update();
        let first = notifier.revision();
        assert!(first > 0);
        manager.inner.lock().unwrap().workers[0].last_progress_epoch += 1;
        manager.publish_update();
        assert_eq!(notifier.revision(), first);
        manager.inner.lock().unwrap().workers[4].bootstrap = 12;
        manager.publish_update();
        let tester = notifier.revision();
        assert!(tester > first);
        {
            let mut state = manager.inner.lock().unwrap();
            state.scores.entry("synthetic".into()).or_default().record(
                MeasurementKind::Acceptable,
                Some(2300),
                10,
                true,
            );
        }
        manager.publish_update();
        let measured = notifier.revision();
        assert!(measured > tester);
        manager
            .inner
            .lock()
            .unwrap()
            .scores
            .get_mut("synthetic")
            .unwrap()
            .last_test_epoch += 1;
        manager.publish_update();
        assert_eq!(notifier.revision(), measured);
        notifier.shutdown();
        manager.shutdown();
        let _ = fs::remove_dir_all(root);
    }

    fn mark_network_available(tracker: &mut NetworkHealthTracker) {
        let success = network_health::ProbeRound {
            succeeded: 3,
            failed: 0,
        };
        for tick in 1..=network_health::RECOVERY_THRESHOLD {
            tracker.observe(success, tick as u64);
        }
    }

    #[test]
    fn custom_snapshots_are_sanitized_read_only_and_concurrent() {
        let root =
            std::env::temp_dir().join(format!("chetor-snapshot-custom-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let manager = Arc::new(Manager::load(root.clone()).unwrap());
        {
            let mut state = manager.inner.lock().unwrap();
            state.workers[0].bridge_id = Some("obfs4:0123456789abcdef".into());
            state.workers[1].bridge_id = Some("secret bridge line".into());
            state.workers[1].reliability_state = "secret error".into();
        }
        let snapshot = manager.worker_snapshots();
        assert_eq!(snapshot.len(), 6);
        assert_eq!(snapshot[0].role, "serving");
        assert_eq!(
            snapshot[0].bridge_id.as_deref(),
            Some("obfs4:0123456789abcdef")
        );
        assert_eq!(snapshot[1].bridge_id, None);
        assert_eq!(snapshot[2].bridge_id, None);
        assert_eq!(snapshot[2].latency_ms, None);
        assert_eq!(snapshot[4].role, "tester");
        assert_eq!(snapshot[4].serving_eligibility, Some(false));
        assert_eq!(snapshot[4].adapter_ready, None);
        assert!(!format!("{snapshot:?}").contains("secret"));
        assert!(snapshot.iter().all(|worker| !worker.process_handle_present));
        let threads: Vec<_> = (0..4)
            .map(|_| {
                let manager = Arc::clone(&manager);
                std::thread::spawn(move || {
                    for _ in 0..100 {
                        assert_eq!(manager.worker_snapshots().len(), 6);
                    }
                })
            })
            .collect();
        for thread in threads {
            thread.join().unwrap();
        }
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn configured_worker_allocations_cover_minimum_default_and_maximum() {
        for (serving, testers) in [(1, 0), (4, 2), (10, 5)] {
            let root = std::env::temp_dir().join(format!(
                "chetor-workers-{}-{serving}-{testers}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&root);
            fs::create_dir_all(root.join("config")).unwrap();
            fs::write(
                root.join("config/chetor.toml"),
                format!("custom_serving_workers={serving}\ncustom_tester_workers={testers}\n"),
            )
            .unwrap();
            let manager = Manager::load(root.clone()).unwrap();
            let workers = &manager.inner.lock().unwrap().workers;
            assert_eq!(manager.serving_workers, serving);
            assert_eq!(manager.tester_workers, testers);
            assert_eq!(workers.len(), serving + testers);
            let directories = (1..=workers.len())
                .map(|id| root.join(format!("data/instances/tor{id}")))
                .collect::<HashSet<_>>();
            assert_eq!(directories.len(), workers.len());
            assert!(directories
                .iter()
                .all(|path| !path.starts_with(root.join("data/default-workers"))));
            for (index, worker) in workers.iter().enumerate() {
                assert_eq!(worker.id, index + 1);
                assert_eq!(worker.port, 19060 + index as u16);
                assert_eq!(worker.is_tester, index >= serving);
                assert!((19060..=19074).contains(&worker.port));
                assert_ne!(worker.port, 21080);
            }
            if serving == 4 && testers == 2 {
                assert_eq!(workers[4].id, 5);
                assert_eq!(workers[5].id, 6);
                assert_eq!(workers[4].port, 19064);
                assert_eq!(workers[5].port, 19065);
            }
            let _ = fs::remove_dir_all(root);
        }
    }

    #[test]
    fn empty_inventory_can_initialize_idle_serving_slots() {
        let root = std::env::temp_dir().join(format!("chetor-empty-start-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("config")).unwrap();
        fs::write(root.join("config/bridges.txt"), "").unwrap();
        fs::write(
            root.join("config/chetor.toml"),
            "custom_serving_workers=1\ncustom_tester_workers=0\n",
        )
        .unwrap();
        let manager = Arc::new(Manager::load(root.clone()).unwrap());
        manager.start();
        assert!(manager.running.load(Ordering::SeqCst));
        let workers = manager.inner.lock().unwrap();
        assert_eq!(workers.workers.len(), 1);
        assert_eq!(workers.workers[0].status, "idle");
        assert!(!workers.workers[0].is_tester);
        drop(workers);
        assert_eq!(manager.eligible_bridge_count(), 0);
        manager.shutdown();
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn initial_assignments_leave_unfilled_serving_slots_idle() {
        let bridge = Bridge::parse("obfs4 one.example:443 cert=fixture").unwrap();
        let scores = HashMap::new();
        let assignments = initial_assignments(&[bridge], &scores, 4);
        assert_eq!(assignments.len(), 4);
        assert_eq!(assignments.iter().flatten().count(), 1);
    }

    #[test]
    fn custom_xray_eligibility_includes_only_healthy_assigned_serving_workers() {
        let _adapter_test = crate::dns_adapter::ADAPTER_TEST_LOCK.lock().unwrap();
        let root =
            std::env::temp_dir().join(format!("chetor-xray-eligible-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("config")).unwrap();
        fs::write(
            root.join("config/bridges.txt"),
            "obfs4 one.example:443 cert=fixture\n",
        )
        .unwrap();
        let manager = Manager::load(root.clone()).unwrap();
        let mock_child =
            crate::default_worker::spawn_owned(std::process::Command::new("/bin/sleep").arg("60"))
                .unwrap();
        manager.supervisor.attach_child_for_test(1, mock_child);
        let bridge_id = manager.inner.lock().unwrap().bridges[0].safe_id();
        {
            let mut state = manager.inner.lock().unwrap();
            state.workers[0].bridge_id = Some(bridge_id.clone());
            state.workers[0].reliability_state = "healthy".into();
            state.workers[1].bridge_id = Some(bridge_id.clone());
            state.workers[1].reliability_state = "bootstrapping".into();
            state.workers[4].bridge_id = Some(bridge_id.clone());
            state.workers[4].reliability_state = "healthy".into();
        }
        assert_eq!(manager.eligible_custom_xray_workers(), vec![(1, 19060)]);
        assert!(manager.eligible_shared_custom_workers().is_empty());
        assert!(manager
            .supervisor
            .ensure_serving_adapter(1, 19060, 23005, 22005));
        {
            let mut state = manager.inner.lock().unwrap();
            state.scores.get_mut(&bridge_id).unwrap().record(
                MeasurementKind::Excellent,
                Some(500),
                now(),
                true,
            );
        }
        let shared = manager.eligible_shared_custom_workers();
        assert_eq!(shared.len(), 1, "tester slot must not enter shared pool");
        assert_eq!(shared[0].id, "1");
        assert_eq!(shared[0].socks_port, 19060);
        manager
            .inner
            .lock()
            .unwrap()
            .scores
            .get_mut(&bridge_id)
            .unwrap()
            .mark_rejected(now(), "quarantine fixture");
        assert!(manager.eligible_shared_custom_workers().is_empty());
        manager.supervisor.shutdown();
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn final_candidate_removal_requires_confirmation_and_keeps_score_history() {
        let root = std::env::temp_dir().join(format!("chetor-remove-last-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("config")).unwrap();
        fs::write(
            root.join("config/bridges.txt"),
            "obfs4 only.example:443 cert=fixture\n",
        )
        .unwrap();
        let manager = Manager::load(root.clone()).unwrap();
        let bridge = Bridge::parse("obfs4 only.example:443 cert=fixture").unwrap();
        let id = bridge.safe_id();
        assert!(manager.remove_bridge(&id).is_err());
        assert_eq!(manager.eligible_bridge_count(), 1);
        manager.remove_bridge_with_confirmation(&id, true).unwrap();
        assert_eq!(manager.eligible_bridge_count(), 0);
        assert!(manager.inner.lock().unwrap().scores.contains_key(&id));
        assert!(manager
            .status_json()
            .contains("\"pool_state\":\"setup-required\""));
        let _ = fs::remove_dir_all(root);
    }

    fn started_worker(id: usize) -> Worker {
        let mut w = Worker::new(id);
        w.bootstrap_started_epoch = 100;
        w
    }

    fn sample(w: &mut Worker, latency: Option<u64>, time: u64) -> HealthEffect {
        apply_health_sample(w, 100, true, latency, time, &Settings::default())
    }

    #[test]
    fn high_latency_success_stays_eligible_and_only_affects_ranking() {
        let mut w = started_worker(1);
        for t in 1..=3 {
            let effect = sample(&mut w, Some(30_000), 100 + t);
            assert!(!effect.rotate);
            assert_eq!(effect.score, Some(MeasurementKind::Slow));
        }
        assert_eq!(w.reliability_state, "acceptable");
    }

    #[test]
    fn successful_latency_never_rotates_but_three_failures_can_rotate() {
        let mut slow = started_worker(1);
        for t in 1..=3 {
            assert!(!sample(&mut slow, Some(30_000), 100 + t).rotate);
        }
        assert_eq!(slow.reliability_state, "acceptable");

        let mut disconnected = started_worker(2);
        assert!(!sample(&mut disconnected, None, 101).rotate);
        assert!(!sample(&mut disconnected, None, 102).rotate);
        let third = sample(&mut disconnected, None, 103);
        assert!(third.rotate);
        assert_eq!(disconnected.connection_failures, 3);
    }

    #[test]
    fn bootstrap_wait_is_not_failure_and_timeout_records_once() {
        let mut w = started_worker(1);
        let pending = apply_health_sample(&mut w, 35, false, None, 110, &Settings::default());
        assert_eq!(pending.score, None);
        let timeout = apply_health_sample(&mut w, 35, false, None, 401, &Settings::default());
        assert_eq!(timeout.score, Some(MeasurementKind::BootstrapFailure));
        let repeated = apply_health_sample(&mut w, 35, false, None, 402, &Settings::default());
        assert_eq!(repeated.score, None);
        assert_eq!(w.failures, 1);
    }

    #[test]
    fn both_testers_claim_distinct_candidates_and_ports() {
        let root = std::env::temp_dir().join(format!("chetor-queue-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("config")).unwrap();
        fs::write(
            root.join("config/bridges.txt"),
            (0..4)
                .map(|n| format!("obfs4 relay{n}.example:443 cert=fixture{n} iat-mode=0\n"))
                .collect::<String>(),
        )
        .unwrap();
        let m = Manager::load(root.clone()).unwrap();
        mark_network_available(&mut m.inner.lock().unwrap().network_health);
        let first = m.claim_test(5).unwrap();
        let second = m.claim_test(6).unwrap();
        assert_ne!(first.0, second.0);
        assert_eq!(Worker::new(5).port, 19064);
        assert_eq!(Worker::new(6).port, 19065);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn recovery_scheduler_chooses_oldest_due_quarantine_and_skips_active() {
        assert_eq!(recovery_backoff_seconds(1800, 1), 1800);
        assert_eq!(recovery_backoff_seconds(1800, 2), 3600);
        assert_eq!(recovery_backoff_seconds(1800, 20), 86_400);
        let bridges = ["old", "new", "future"]
            .into_iter()
            .map(|name| {
                Bridge::parse(&format!("obfs4 {name}.example:443 cert=x iat-mode=0")).unwrap()
            })
            .collect::<Vec<_>>();
        let mut scores = HashMap::new();
        for (bridge, quarantined_at, due) in [
            (&bridges[0], 100, 200),
            (&bridges[1], 150, 200),
            (&bridges[2], 50, 201),
        ] {
            let mut score = Score::default();
            score.mark_rejected(quarantined_at, "fixture");
            score.next_recovery_epoch = due;
            scores.insert(bridge.safe_id(), score);
        }
        let active = HashSet::new();
        assert_eq!(
            recovery_candidate(&bridges, &scores, &active, 200, 1800),
            Some(bridges[0].safe_id())
        );
        let active = HashSet::from([bridges[0].safe_id()]);
        assert_eq!(
            recovery_candidate(&bridges, &scores, &active, 200, 1800),
            Some(bridges[1].safe_id())
        );
    }

    #[test]
    fn quarantined_bridge_recovery_requires_success_and_persists_retry_state() {
        let root = std::env::temp_dir().join(format!("chetor-recovery-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("config")).unwrap();
        let line = "obfs4 recovery.example:443 cert=fixture iat-mode=0";
        fs::write(root.join("config/bridges.txt"), format!("{line}\n")).unwrap();
        fs::write(
            root.join("config/chetor.toml"),
            "quarantine_retest_interval_seconds=60\n",
        )
        .unwrap();
        let bridge = Bridge::parse(line).unwrap();
        let id = bridge.safe_id();
        let manager = Manager::load(root.clone()).unwrap();
        {
            let mut state = manager.inner.lock().unwrap();
            mark_network_available(&mut state.network_health);
            let score = state.scores.get_mut(&id).unwrap();
            score.mark_rejected(now().saturating_sub(3600), "prior failure");
            score.next_recovery_epoch = now().saturating_sub(1);
        }
        let claimed = manager
            .claim_test(5)
            .expect("due quarantine should claim tester");
        assert_eq!(claimed.0, id);
        assert!(
            manager.claim_test(6).is_none(),
            "same quarantined bridge cannot be tested twice"
        );
        manager.finish_tester(
            5,
            &id,
            MeasurementKind::ConnectionFailure,
            None,
            "synthetic failure",
            claimed.1,
            claimed.2,
        );
        {
            let state = manager.inner.lock().unwrap();
            let score = &state.scores[&id];
            assert!(score.rejected_at.is_some());
            assert_eq!(score.last_quarantined_at, score.rejected_at);
            assert_eq!(score.recovery_attempts, 1);
            assert!(score.next_recovery_epoch >= now() + 60);
            assert!(score.history.back().unwrap().kind == MeasurementKind::ConnectionFailure);
        }
        let score_path = manager.inner.lock().unwrap().score_path.clone();
        drop(manager);
        let unknown = NetworkIdentity::new(None, NetworkMetadata::default()).unwrap();
        let restored = load_network_scores(&root, &unknown, &score_path);
        assert_eq!(restored[&id].recovery_attempts, 1);
        assert!(restored[&id].rejected_at.is_some());
        assert!(restored[&id].next_recovery_epoch > now());

        let restarted = Manager::load(root.clone()).unwrap();
        {
            let mut state = restarted.inner.lock().unwrap();
            mark_network_available(&mut state.network_health);
            state.scores.get_mut(&id).unwrap().next_recovery_epoch = now().saturating_sub(1);
            save_scores(&state.score_path, &state.scores).unwrap();
        }
        let claimed = restarted.claim_test(5).unwrap();
        assert_eq!(claimed.0, id);
        restarted.finish_tester(
            5,
            &id,
            MeasurementKind::Excellent,
            Some(400),
            "synthetic success",
            claimed.1,
            claimed.2,
        );
        let state = restarted.inner.lock().unwrap();
        let score = &state.scores[&id];
        assert!(
            score.rejected_at.is_none(),
            "successful eligible test releases quarantine"
        );
        assert!(
            score.last_quarantined_at.is_some(),
            "historical quarantine remains"
        );
        assert_eq!(
            score.last_quarantine_reason.as_deref(),
            Some("prior failure")
        );
        assert!(!state.active_tests.contains(&id));
        drop(state);
        drop(restarted);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn recovery_waits_for_available_network_and_existing_tester_workers() {
        let root =
            std::env::temp_dir().join(format!("chetor-recovery-gates-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("config")).unwrap();
        let line = "obfs4 gate.example:443 cert=fixture iat-mode=0";
        fs::write(root.join("config/bridges.txt"), format!("{line}\n")).unwrap();
        let manager = Manager::load(root.clone()).unwrap();
        let id = Bridge::parse(line).unwrap().safe_id();
        {
            let mut state = manager.inner.lock().unwrap();
            let score = state.scores.get_mut(&id).unwrap();
            score.mark_rejected(now().saturating_sub(3600), "fixture");
            score.next_recovery_epoch = now().saturating_sub(1);
            assert_eq!(state.network_health.state, NetworkHealthState::Unknown);
        }
        assert!(manager.claim_test(5).is_none());
        assert!(
            manager.claim_test(1).is_none(),
            "serving workers cannot claim tester work"
        );
        drop(manager);

        fs::write(
            root.join("config/chetor.toml"),
            "custom_serving_workers=1\ncustom_tester_workers=0\n",
        )
        .unwrap();
        let no_testers = Manager::load(root.clone()).unwrap();
        mark_network_available(&mut no_testers.inner.lock().unwrap().network_health);
        assert_eq!(no_testers.claim_test(2), None);
        assert_eq!(no_testers.tester_workers, 0);
        drop(no_testers);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn recovery_result_crossing_health_transition_is_discarded() {
        let root =
            std::env::temp_dir().join(format!("chetor-recovery-stale-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("config")).unwrap();
        let line = "obfs4 stale-recovery.example:443 cert=fixture iat-mode=0";
        fs::write(root.join("config/bridges.txt"), format!("{line}\n")).unwrap();
        let manager = Manager::load(root.clone()).unwrap();
        let id = Bridge::parse(line).unwrap().safe_id();
        {
            let mut state = manager.inner.lock().unwrap();
            mark_network_available(&mut state.network_health);
            let score = state.scores.get_mut(&id).unwrap();
            score.mark_rejected(now().saturating_sub(3600), "fixture");
            score.next_recovery_epoch = now().saturating_sub(1);
        }
        let claimed = manager.claim_test(5).unwrap();
        {
            let mut state = manager.inner.lock().unwrap();
            state.network_health.generation = state.network_health.generation.wrapping_add(1);
        }
        manager.finish_tester(
            5,
            &id,
            MeasurementKind::Excellent,
            Some(100),
            "stale success",
            claimed.1,
            claimed.2,
        );
        let state = manager.inner.lock().unwrap();
        let score = &state.scores[&id];
        assert!(score.rejected_at.is_some());
        assert_eq!(score.recovery_attempts, 0);
        assert!(score.history.is_empty());
        assert!(!state.active_tests.contains(&id));
        assert!(!state.active_recovery_tests.contains(&id));
        drop(state);
        drop(manager);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn recovery_scheduling_and_quarantine_are_network_specific() {
        let root =
            std::env::temp_dir().join(format!("chetor-recovery-network-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let bridge = Bridge::parse("obfs4 network.example:443 cert=fixture iat-mode=0").unwrap();
        let id = bridge.safe_id();
        let network_a =
            NetworkIdentity::new(Some("network-a"), NetworkMetadata::default()).unwrap();
        let network_b =
            NetworkIdentity::new(Some("network-b"), NetworkMetadata::default()).unwrap();
        let mut score = Score::default();
        score.mark_rejected(100, "network-a only");
        score.next_recovery_epoch = 200;
        let path_a = network_scores_path(&root, &network_a);
        save_scores(&path_a, &HashMap::from([(id.clone(), score)])).unwrap();
        let scores_a = load_network_scores(&root, &network_a, &path_a);
        let path_b = network_scores_path(&root, &network_b);
        let scores_b = load_network_scores(&root, &network_b, &path_b);
        assert_eq!(
            recovery_candidate(
                std::slice::from_ref(&bridge),
                &scores_a,
                &HashSet::new(),
                200,
                1800
            ),
            Some(id)
        );
        assert_eq!(
            recovery_candidate(
                std::slice::from_ref(&bridge),
                &scores_b,
                &HashSet::new(),
                200,
                1800
            ),
            None
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn bridge_import_counts_canonical_duplicates_and_persists_scores() {
        let root = std::env::temp_dir().join(format!("chetor-import-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("config")).unwrap();
        fs::write(
            root.join("config/bridges.txt"),
            (0..4)
                .map(|n| format!("obfs4 relay{n}.example:443 cert=fixture{n} iat-mode=0\n"))
                .collect::<String>(),
        )
        .unwrap();
        let m = Manager::load(root.clone()).unwrap();
        let counts = m.add_bridges("obfs4 relay4.example:443 cert=fixture4 iat-mode=0\nBridge obfs4 RELAY4.example:443 iat-mode=0 cert=fixture4\nsnowflake example:443\nobfs4 broken cert=x").unwrap();
        assert_eq!(
            counts,
            ImportCounts {
                added: 1,
                duplicate: 1,
                rejected: 1,
                invalid: 1
            }
        );
        let id = Bridge::parse("obfs4 relay4.example:443 cert=fixture4 iat-mode=0")
            .unwrap()
            .safe_id();
        {
            let mut state = m.inner.lock().unwrap();
            let score = state.scores.get_mut(&id).unwrap();
            score.record(MeasurementKind::Excellent, Some(500), 1234, true);
            save_scores(&root.join("data/bridge-scores.json"), &state.scores).unwrap();
        }
        let loaded = load_scores(&root.join("data/bridge-scores.json"));
        assert_eq!(loaded[&id].value, 63);
        assert_eq!(loaded[&id].history.len(), 1);
        assert_eq!(
            loaded[&id].last_tester_result,
            Some(MeasurementKind::Excellent)
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn quarantine_requires_independent_failures_and_recent_pool_success() {
        let mut state = Inner {
            bridges: Vec::new(),
            scores: HashMap::new(),
            inherited_scores: HashMap::new(),
            score_path: PathBuf::new(),
            network_identity: NetworkIdentity::new(None, NetworkMetadata::default()).unwrap(),
            network_generation: 0,
            network_health: NetworkHealthTracker::default(),
            workers: (1..=6).map(Worker::new).collect(),
            queue: VecDeque::new(),
            active_tests: HashSet::new(),
            active_recovery_tests: HashSet::new(),
            tester_paused: false,
            settings: Settings::default(),
            events: Vec::new(),
            started: 1,
        };
        let id = "obfs4:failed".to_string();
        let mut poor = Score::default();
        for n in 1..=5 {
            poor.record(MeasurementKind::BootstrapFailure, None, n, true);
        }
        poor.value = 0;
        state.scores.insert(id.clone(), poor);
        let mut pool = Score::default();
        pool.record(MeasurementKind::Excellent, Some(700), 300, true);
        state.scores.insert("obfs4:good".into(), pool);
        assert!(quarantine_reason(&state, &id, 1000).is_some());

        for n in 1000..1006 {
            state.scores.get_mut("obfs4:good").unwrap().record(
                MeasurementKind::ConnectionFailure,
                None,
                n,
                true,
            );
        }
        assert!(quarantine_reason(&state, &id, 1006).is_none());
    }

    #[test]
    fn sufficiently_tested_f_rank_is_quarantined_with_healthy_pool_evidence() {
        let mut state = Inner {
            bridges: Vec::new(),
            scores: HashMap::new(),
            inherited_scores: HashMap::new(),
            score_path: PathBuf::new(),
            network_identity: NetworkIdentity::new(None, NetworkMetadata::default()).unwrap(),
            network_generation: 0,
            network_health: NetworkHealthTracker::default(),
            workers: (1..=6).map(Worker::new).collect(),
            queue: VecDeque::new(),
            active_tests: HashSet::new(),
            active_recovery_tests: HashSet::new(),
            tester_paused: false,
            settings: Settings::default(),
            events: Vec::new(),
            started: 1,
        };
        let id = "webtunnel:poor".to_string();
        let mut poor = Score::default();
        for n in 1..=10 {
            poor.record(MeasurementKind::Slow, Some(2500), n, true);
        }
        state.scores.insert(id.clone(), poor);
        let mut pool = Score::default();
        pool.record(MeasurementKind::Excellent, Some(700), 990, true);
        state.scores.insert("obfs4:good".into(), pool);
        assert_eq!(state.scores[&id].rank(), "F");
        assert!(quarantine_reason(&state, &id, 1000).is_some());
    }

    #[test]
    fn automatic_quarantine_preserves_inventory_and_history_across_restarts() {
        let root = std::env::temp_dir().join(format!(
            "chetor-quarantine-persistence-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("config")).unwrap();
        let bad_line = "obfs4 poor.example:443 cert=fixture-poor iat-mode=0";
        let good_line = "obfs4 good.example:443 cert=fixture-good iat-mode=0";
        fs::write(
            root.join("config/bridges.txt"),
            format!("{bad_line}\n{good_line}\n"),
        )
        .unwrap();

        let bad = Bridge::parse(bad_line).unwrap();
        let good = Bridge::parse(good_line).unwrap();
        let now = now();
        let mut bad_score = Score::default();
        for age in (1..=4).rev() {
            bad_score.record(
                MeasurementKind::BootstrapFailure,
                None,
                now.saturating_sub(age),
                true,
            );
        }
        bad_score.value = 0;
        let mut good_score = Score::default();
        good_score.record(MeasurementKind::Excellent, Some(500), now, true);
        let mut scores = HashMap::new();
        scores.insert(bad.safe_id(), bad_score);
        scores.insert(good.safe_id(), good_score);
        save_scores(&root.join("data/bridge-scores.json"), &scores).unwrap();

        let manager = Manager::load(root.clone()).unwrap();
        let health_generation = {
            let mut state = manager.inner.lock().unwrap();
            mark_network_available(&mut state.network_health);
            state.network_health.generation
        };
        manager.finish_tester(
            5,
            &bad.safe_id(),
            MeasurementKind::BootstrapFailure,
            None,
            "bootstrap failure",
            0,
            health_generation,
        );
        let id = bad.safe_id();
        {
            let state = manager.inner.lock().unwrap();
            assert_eq!(state.bridges.len(), 2);
            assert!(state.scores[&id].rejected_at.is_some());
            assert_eq!(state.scores[&id].history.len(), 5);
            let reason = state.scores[&id].rejection_reason.as_deref().unwrap();
            assert!(reason.contains("score 0 below threshold 40"));
            assert!(reason.contains("after 5 tester checks"));
            assert!(state.scores[&id].rejected_at.unwrap() >= now);
            assert_eq!(select_bridge(&state, 1, true), Some(good.safe_id()));
        }
        assert_eq!(
            fs::read_to_string(root.join("config/bridges.txt")).unwrap(),
            format!("{bad_line}\n{good_line}\n")
        );

        manager
            .add_bridges("obfs4 extra.example:443 cert=fixture-extra iat-mode=0")
            .unwrap();
        assert_eq!(
            bridge::load(&root.join("config/bridges.txt"))
                .unwrap()
                .len(),
            3
        );
        drop(manager);

        let restarted = Manager::load(root.clone()).unwrap();
        mark_network_available(&mut restarted.inner.lock().unwrap().network_health);
        assert_eq!(restarted.inner.lock().unwrap().bridges.len(), 3);
        assert_eq!(restarted.eligible_bridge_count(), 2);
        assert_eq!(restarted.inner.lock().unwrap().scores[&id].history.len(), 5);
        assert_ne!(
            restarted.claim_test(5).map(|(bridge, _, _)| bridge),
            Some(id.clone())
        );
        restarted.inner.lock().unwrap().queue.clear();
        restarted.release_bridge_from_quarantine(&id).unwrap();
        assert_eq!(restarted.eligible_bridge_count(), 3);
        assert!(restarted.inner.lock().unwrap().scores[&id]
            .rejected_at
            .is_none());
        assert_eq!(
            restarted.claim_test(5).map(|(bridge, _, _)| bridge),
            Some(id)
        );

        drop(restarted);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn selection_prefers_recently_verified_and_avoids_duplicate_assignments() {
        let bridges = (0..5)
            .map(|n| {
                Bridge::parse(&format!(
                    "obfs4 relay{n}.example:443 cert=fixture{n} iat-mode=0"
                ))
                .unwrap()
            })
            .collect::<Vec<_>>();
        let mut scores = HashMap::new();
        for (index, b) in bridges.iter().enumerate() {
            let mut score = Score::default();
            score.record(
                MeasurementKind::Excellent,
                Some(400 + index as u64),
                if index == 0 { now() } else { now() - 7200 },
                true,
            );
            scores.insert(b.safe_id(), score);
        }
        let mut workers = (1..=6).map(Worker::new).collect::<Vec<_>>();
        workers[1].bridge_id = Some(bridges[1].safe_id());
        workers[2].bridge_id = Some(bridges[2].safe_id());
        workers[3].bridge_id = Some(bridges[3].safe_id());
        let state = Inner {
            bridges,
            scores,
            inherited_scores: HashMap::new(),
            score_path: PathBuf::new(),
            network_identity: NetworkIdentity::new(None, NetworkMetadata::default()).unwrap(),
            network_generation: 0,
            network_health: NetworkHealthTracker::default(),
            workers,
            queue: VecDeque::new(),
            active_tests: HashSet::new(),
            active_recovery_tests: HashSet::new(),
            tester_paused: false,
            settings: Settings::default(),
            events: Vec::new(),
            started: now(),
        };
        assert_eq!(
            select_bridge(&state, 1, true).as_deref(),
            Some(state.bridges[0].safe_id().as_str())
        );
    }

    #[test]
    fn verified_network_score_files_isolate_same_bridge_and_quarantine() {
        let root =
            std::env::temp_dir().join(format!("chetor-network-scores-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let bridge_id = "obfs4:shared".to_string();
        let network_a =
            NetworkIdentity::new(Some("network-a"), NetworkMetadata::default()).unwrap();
        let network_b =
            NetworkIdentity::new(Some("network-b"), NetworkMetadata::default()).unwrap();
        let path_a = network_scores_path(&root, &network_a);
        let path_b = network_scores_path(&root, &network_b);
        let mut score_a = Score::default();
        score_a.record(MeasurementKind::Excellent, Some(300), 10, true);
        score_a.mark_rejected(11, "network-a only");
        let mut score_b = Score::default();
        score_b.record(MeasurementKind::Slow, Some(2800), 20, true);
        save_scores(&path_a, &HashMap::from([(bridge_id.clone(), score_a)])).unwrap();
        save_scores(&path_b, &HashMap::from([(bridge_id.clone(), score_b)])).unwrap();
        let loaded_a = load_scores(&path_a);
        let loaded_b = load_scores(&path_b);
        assert_eq!(loaded_a[&bridge_id].rejected_at, Some(11));
        assert_eq!(loaded_a[&bridge_id].history[0].latency_ms, Some(300));
        assert_eq!(loaded_b[&bridge_id].rejected_at, None);
        assert_eq!(loaded_b[&bridge_id].history[0].latency_ms, Some(2800));
        assert_ne!(path_a, path_b);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn switching_networks_restores_each_history_and_quarantine() {
        let root =
            std::env::temp_dir().join(format!("chetor-network-switch-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("config")).unwrap();
        fs::write(
            root.join("config/bridges.txt"),
            "obfs4 shared.example:443 cert=fixture iat-mode=0\n",
        )
        .unwrap();
        let manager = Manager::load(root.clone()).unwrap();
        let bridge_id = manager.inner.lock().unwrap().bridges[0].safe_id();
        manager.inner.lock().unwrap().settings.network_identity_id = Some("network-a".into());
        manager.refresh_network_identity();
        {
            let mut state = manager.inner.lock().unwrap();
            let score = state.scores.get_mut(&bridge_id).unwrap();
            score.record(MeasurementKind::Excellent, Some(400), 101, true);
            score.mark_rejected(102, "isolated quarantine");
            save_scores(&state.score_path, &state.scores).unwrap();
            state.settings.network_identity_id = Some("network-b".into());
        }
        manager.refresh_network_identity();
        {
            let state = manager.inner.lock().unwrap();
            assert_eq!(state.scores[&bridge_id].history.len(), 0);
            assert_eq!(state.scores[&bridge_id].rejected_at, None);
            assert_eq!(state.queue.front(), Some(&bridge_id));
        }
        {
            let mut state = manager.inner.lock().unwrap();
            state.scores.get_mut(&bridge_id).unwrap().record(
                MeasurementKind::Slow,
                Some(2600),
                201,
                true,
            );
            save_scores(&state.score_path, &state.scores).unwrap();
            state.settings.network_identity_id = Some("network-a".into());
        }
        manager.refresh_network_identity();
        let state = manager.inner.lock().unwrap();
        assert_eq!(state.scores[&bridge_id].history.len(), 1);
        assert_eq!(state.scores[&bridge_id].history[0].latency_ms, Some(400));
        assert_eq!(state.scores[&bridge_id].rejected_at, Some(102));
        drop(state);
        drop(manager);
        fs::write(
            root.join("config/chetor.toml"),
            "network_identity_id = \"network-a\"\n",
        )
        .unwrap();
        let restarted = Manager::load(root.clone()).unwrap();
        let state = restarted.inner.lock().unwrap();
        assert_eq!(state.scores[&bridge_id].history.len(), 1);
        assert_eq!(state.scores[&bridge_id].rejected_at, Some(102));
        drop(state);
        drop(restarted);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn legacy_scores_stay_unattributed_and_verified_identity_does_not_import_them() {
        let root =
            std::env::temp_dir().join(format!("chetor-legacy-network-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("data")).unwrap();
        let id = "obfs4:legacy".to_string();
        let mut legacy_score = Score::default();
        legacy_score.record(MeasurementKind::Excellent, Some(123), 50, true);
        let legacy_path = root.join("data/bridge-scores.json");
        save_scores(&legacy_path, &HashMap::from([(id.clone(), legacy_score)])).unwrap();
        let verified =
            NetworkIdentity::new(Some("verified-net"), NetworkMetadata::default()).unwrap();
        let verified_path = network_scores_path(&root, &verified);
        assert!(load_network_scores(&root, &verified, &verified_path).is_empty());
        let unknown = NetworkIdentity::new(None, NetworkMetadata::default()).unwrap();
        let unknown_path = network_scores_path(&root, &unknown);
        assert_eq!(
            load_network_scores(&root, &unknown, &unknown_path)[&id]
                .history
                .len(),
            1
        );
        let incomplete = NetworkIdentity::new(
            None,
            NetworkMetadata {
                connection_profile: Some("unverified-profile".into()),
                ..NetworkMetadata::default()
            },
        )
        .unwrap();
        let incomplete_path = network_scores_path(&root, &incomplete);
        assert!(load_network_scores(&root, &incomplete, &incomplete_path).is_empty());
        save_scores(
            &unknown_path,
            &load_network_scores(&root, &unknown, &unknown_path),
        )
        .unwrap();
        assert_eq!(
            load_scores(&legacy_path)[&id].history[0].latency_ms,
            Some(123)
        );
        assert_ne!(unknown_path, legacy_path);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn incomplete_and_unknown_histories_use_unverified_separate_namespaces() {
        let root =
            std::env::temp_dir().join(format!("chetor-unverified-network-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let incomplete_a = NetworkIdentity::new(
            None,
            NetworkMetadata {
                connection_profile: Some("profile-a".into()),
                ..NetworkMetadata::default()
            },
        )
        .unwrap();
        let incomplete_b = NetworkIdentity::new(
            None,
            NetworkMetadata {
                connection_profile: Some("profile-b".into()),
                ..NetworkMetadata::default()
            },
        )
        .unwrap();
        let unknown = NetworkIdentity::new(None, NetworkMetadata::default()).unwrap();
        let path_a = network_scores_path(&root, &incomplete_a);
        let path_b = network_scores_path(&root, &incomplete_b);
        let path_unknown = network_scores_path(&root, &unknown);
        let verified = NetworkIdentity::new(Some("verified"), NetworkMetadata::default()).unwrap();
        let path_verified = network_scores_path(&root, &verified);
        assert_eq!(incomplete_a.status, IdentityStatus::Incomplete);
        assert_ne!(path_a, path_b);
        assert_ne!(path_a, path_unknown);
        assert_ne!(path_a, path_verified);
        assert_ne!(path_unknown, path_verified);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn measurement_started_before_network_switch_is_discarded() {
        let root =
            std::env::temp_dir().join(format!("chetor-inflight-network-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("config")).unwrap();
        fs::write(
            root.join("config/bridges.txt"),
            "obfs4 shared.example:443 cert=fixture iat-mode=0\n",
        )
        .unwrap();
        let manager = Manager::load(root.clone()).unwrap();
        let id = manager.inner.lock().unwrap().bridges[0].safe_id();
        manager.inner.lock().unwrap().settings.network_identity_id = Some("network-b".into());
        manager.finish_tester(
            5,
            &id,
            MeasurementKind::Excellent,
            Some(100),
            "stale result",
            0,
            0,
        );
        let state = manager.inner.lock().unwrap();
        assert_eq!(state.network_generation, 1);
        assert_eq!(state.scores[&id].successes, 0);
        assert!(state.scores[&id].history.is_empty());
        drop(state);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn healthy_network_records_individual_failure_and_keeps_worker_ineligible() {
        let root = std::env::temp_dir().join(format!(
            "chetor-network-healthy-failure-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("config")).unwrap();
        fs::write(
            root.join("config/bridges.txt"),
            "obfs4 relay.example:443 cert=fixture iat-mode=0\n",
        )
        .unwrap();
        let manager = Manager::load(root.clone()).unwrap();
        let (bridge_id, network_generation, health_generation) = {
            let mut state = manager.inner.lock().unwrap();
            let bridge_id = state.bridges[0].safe_id();
            state.workers[0].bridge_id = Some(bridge_id.clone());
            state.workers[0].reliability_state = "healthy".into();
            state.workers[0].status = "healthy".into();
            state.scores.get_mut(&bridge_id).unwrap().record(
                MeasurementKind::Excellent,
                Some(500),
                now(),
                false,
            );
            mark_network_available(&mut state.network_health);
            (
                bridge_id,
                state.network_generation,
                state.network_health.generation,
            )
        };
        assert_eq!(manager.eligible_custom_xray_workers().len(), 1);
        for failure in 1..=3 {
            manager.record_health(
                1,
                100,
                true,
                ProbeSummary {
                    latency_samples_ms: Vec::new(),
                    failures: 1,
                    http_forbidden_responses: 0,
                },
                network_generation,
                health_generation,
            );
            if failure < 3 {
                assert_eq!(manager.eligible_custom_xray_workers().len(), 1);
            }
        }
        let state = manager.inner.lock().unwrap();
        assert_eq!(state.scores[&bridge_id].connection_failures, 3);
        assert_eq!(state.workers[0].reliability_state, "disconnected");
        drop(state);
        assert!(manager.eligible_custom_xray_workers().is_empty());
        drop(manager);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn direct_network_outage_does_not_penalize_successful_tor_worker() {
        let root = std::env::temp_dir().join(format!(
            "chetor-direct-outage-tor-ok-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("config")).unwrap();
        fs::write(
            root.join("config/bridges.txt"),
            "obfs4 relay.example:443 cert=fixture iat-mode=0\n",
        )
        .unwrap();
        let manager = Manager::load(root.clone()).unwrap();
        let (bridge_id, network_generation, health_generation) = {
            let mut state = manager.inner.lock().unwrap();
            let bridge_id = state.bridges[0].safe_id();
            state.workers[0].bridge_id = Some(bridge_id.clone());
            state.workers[0].status = "healthy".into();
            state.workers[0].reliability_state = "healthy".into();
            state.scores.get_mut(&bridge_id).unwrap().record(
                MeasurementKind::Excellent,
                Some(400),
                now(),
                false,
            );
            for tick in 1..=network_health::FAILURE_THRESHOLD {
                state.network_health.observe(
                    network_health::ProbeRound {
                        succeeded: 0,
                        failed: 3,
                    },
                    tick as u64,
                );
            }
            (
                bridge_id,
                state.network_generation,
                state.network_health.generation,
            )
        };
        assert_eq!(
            manager.inner.lock().unwrap().network_health.state,
            NetworkHealthState::Unavailable
        );
        manager.record_health(
            1,
            100,
            true,
            ProbeSummary {
                latency_samples_ms: vec![30_000],
                failures: 0,
                http_forbidden_responses: 0,
            },
            network_generation,
            health_generation,
        );
        let state = manager.inner.lock().unwrap();
        assert_eq!(state.scores[&bridge_id].successes, 1);
        assert_eq!(state.scores[&bridge_id].connection_failures, 0);
        assert_eq!(state.workers[0].reliability_state, "acceptable");
        drop(state);
        assert_eq!(manager.eligible_custom_xray_workers().len(), 1);
        assert!(manager.pending_rotations.lock().unwrap().is_empty());
        let recovered_health_generation = {
            let mut state = manager.inner.lock().unwrap();
            mark_network_available(&mut state.network_health);
            state.network_health.generation
        };
        manager.record_health(
            1,
            100,
            true,
            ProbeSummary {
                latency_samples_ms: vec![400],
                failures: 0,
                http_forbidden_responses: 0,
            },
            network_generation,
            recovered_health_generation,
        );
        assert_eq!(
            manager.inner.lock().unwrap().scores[&bridge_id].successes,
            2
        );
        manager.shutdown();
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn outage_freezes_scores_quarantine_and_automatic_rotation() {
        let root = std::env::temp_dir().join(format!(
            "chetor-network-outage-protection-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("config")).unwrap();
        let bad_line = "obfs4 poor.example:443 cert=fixture-poor iat-mode=0";
        let good_line = "obfs4 good.example:443 cert=fixture-good iat-mode=0";
        fs::write(
            root.join("config/bridges.txt"),
            format!("{bad_line}\n{good_line}\n"),
        )
        .unwrap();
        let manager = Manager::load(root.clone()).unwrap();
        let (bad_id, network_generation, health_generation, old_history_len) = {
            let mut state = manager.inner.lock().unwrap();
            let bad_id = Bridge::parse(bad_line).unwrap().safe_id();
            let good_id = Bridge::parse(good_line).unwrap().safe_id();
            let now = now();
            let mut bad = Score::default();
            for at in now.saturating_sub(5)..now {
                bad.record(MeasurementKind::BootstrapFailure, None, at, true);
            }
            bad.value = 0;
            let mut good = Score::default();
            good.record(MeasurementKind::Excellent, Some(500), now, true);
            state.scores.insert(bad_id.clone(), bad);
            state.scores.insert(good_id.clone(), good);
            state.workers[0].bridge_id = Some(bad_id.clone());
            state.workers[1].bridge_id = Some(good_id);
            state.workers[0].connection_failures = 2;
            state.workers[1].connection_failures = 2;
            let old_history_len = state.scores[&bad_id].history.len();
            for tick in 1..=network_health::FAILURE_THRESHOLD {
                state.network_health.observe(
                    network_health::ProbeRound {
                        succeeded: 0,
                        failed: 3,
                    },
                    tick as u64,
                );
            }
            assert_eq!(state.network_health.state, NetworkHealthState::Unavailable);
            (
                bad_id,
                state.network_generation,
                state.network_health.generation,
                old_history_len,
            )
        };
        manager.record_health(
            1,
            100,
            true,
            ProbeSummary::default(),
            network_generation,
            health_generation,
        );
        manager.record_health(
            2,
            100,
            true,
            ProbeSummary::default(),
            network_generation,
            health_generation,
        );
        manager.finish_tester(
            5,
            &bad_id,
            MeasurementKind::BootstrapFailure,
            None,
            "outage failure",
            network_generation,
            health_generation,
        );
        let state = manager.inner.lock().unwrap();
        assert_eq!(state.scores[&bad_id].history.len(), old_history_len);
        assert_eq!(state.scores[&bad_id].rejected_at, None);
        assert_eq!(state.workers[0].rotations, 0);
        assert_eq!(state.workers[1].rotations, 0);
        assert_eq!(state.workers[0].reliability_state, "disconnected");
        drop(state);
        assert!(manager.pending_rotations.lock().unwrap().is_empty());
        assert!(manager.eligible_custom_xray_workers().is_empty());
        {
            let mut state = manager.inner.lock().unwrap();
            mark_network_available(&mut state.network_health);
            let mut pending = manager.pending_rotations.lock().unwrap();
            assert!(take_pending_rotation(&state, &mut pending).is_none());
            assert!(pending.is_empty());
        }
        drop(manager);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn tester_queue_pauses_during_outage_and_resumes_after_recovery() {
        let root = std::env::temp_dir().join(format!(
            "chetor-tester-outage-recovery-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("config")).unwrap();
        fs::write(
            root.join("config/bridges.txt"),
            "obfs4 relay.example:443 cert=fixture iat-mode=0\n",
        )
        .unwrap();
        let manager = Manager::load(root.clone()).unwrap();
        let id = {
            let mut state = manager.inner.lock().unwrap();
            let id = state.bridges[0].safe_id();
            state.scores.get_mut(&id).unwrap().record(
                MeasurementKind::Excellent,
                Some(500),
                now(),
                true,
            );
            for tick in 1..=network_health::FAILURE_THRESHOLD {
                state.network_health.observe(
                    network_health::ProbeRound {
                        succeeded: 0,
                        failed: 3,
                    },
                    tick as u64,
                );
            }
            assert_eq!(state.network_health.state, NetworkHealthState::Unavailable);
            id
        };
        manager.test_all();
        assert!(manager.claim_test(5).is_none());
        {
            let state = manager.inner.lock().unwrap();
            assert_eq!(state.scores[&id].successes, 1);
            assert_eq!(state.scores[&id].history.len(), 1);
            assert!(state.queue.contains(&id));
        }
        {
            let mut state = manager.inner.lock().unwrap();
            mark_network_available(&mut state.network_health);
            assert_eq!(state.network_health.state, NetworkHealthState::Available);
        }
        let claimed = manager
            .claim_test(5)
            .expect("recovered network resumes tester");
        assert_eq!(claimed.0, id);
        manager.finish_tester(
            5,
            &id,
            MeasurementKind::Excellent,
            Some(400),
            "fixture-success",
            claimed.1,
            claimed.2,
        );
        let state = manager.inner.lock().unwrap();
        assert_eq!(state.scores[&id].successes, 2);
        assert_eq!(state.scores[&id].history.len(), 2);
        drop(state);
        manager.shutdown();
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn destination_403_is_recorded_without_bridge_penalty_and_persists() {
        let root = std::env::temp_dir().join(format!(
            "chetor-destination-compatibility-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("config")).unwrap();
        fs::write(
            root.join("config/bridges.txt"),
            "obfs4 relay.example:443 cert=fixture iat-mode=0\n",
        )
        .unwrap();
        let manager = Manager::load(root.clone()).unwrap();
        let (id, network_generation, health_generation) = {
            let mut state = manager.inner.lock().unwrap();
            let id = state.bridges[0].safe_id();
            mark_network_available(&mut state.network_health);
            (
                id,
                state.network_generation,
                state.network_health.generation,
            )
        };
        let destination_results = vec![
            DestinationResult {
                url: "https://example.net/private".into(),
                outcome: crate::destination_compatibility::DestinationOutcome::HttpForbidden,
                status_code: Some(403),
                latency_ms: Some(120),
                observed_at: now(),
            },
            DestinationResult {
                url: "https://example.org/".into(),
                outcome: crate::destination_compatibility::DestinationOutcome::Reachable,
                status_code: Some(200),
                latency_ms: Some(140),
                observed_at: now(),
            },
        ];
        manager.finish_tester_with_compatibility(
            5,
            &id,
            MeasurementKind::Excellent,
            Some(100),
            "fixture-success",
            network_generation,
            health_generation,
            destination_results,
        );
        let score = manager.inner.lock().unwrap().scores[&id].clone();
        assert_eq!(score.value, 63);
        assert_eq!(score.connection_failures, 0);
        assert_eq!(score.bootstrap_failures, 0);
        assert_eq!(
            score.destination_compatibility[0].outcome,
            crate::destination_compatibility::DestinationOutcome::HttpForbidden
        );
        assert_eq!(
            score.destination_compatibility[1].outcome,
            crate::destination_compatibility::DestinationOutcome::Reachable
        );
        assert!(manager.status_json().contains("\"outcome\":\"http_403\""));
        let score_path = root.join("scores.json");
        save_scores(&score_path, &HashMap::from([(id.clone(), score)])).unwrap();
        let restored = load_scores(&score_path);
        assert_eq!(restored[&id].destination_compatibility.len(), 2);
        assert_eq!(
            restored[&id].destination_compatibility[0].status_code,
            Some(403)
        );
        manager.shutdown();
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn tester_failure_classifies_bridge_and_circuit_separately() {
        assert_eq!(
            classify_tester_start_failure(45, false),
            (
                MeasurementKind::BootstrapFailure,
                "bridge-connection-failed"
            )
        );
        assert_eq!(
            classify_tester_start_failure(100, false),
            (MeasurementKind::CircuitFailure, "tor-circuit-failed")
        );
    }

    #[test]
    fn tester_result_spanning_health_transition_is_discarded() {
        let root =
            std::env::temp_dir().join(format!("chetor-stale-health-result-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("config")).unwrap();
        fs::write(
            root.join("config/bridges.txt"),
            "obfs4 relay.example:443 cert=fixture iat-mode=0\n",
        )
        .unwrap();
        let manager = Manager::load(root.clone()).unwrap();
        let (id, old_network_generation, old_health_generation, old_history_len) = {
            let mut state = manager.inner.lock().unwrap();
            let id = state.bridges[0].safe_id();
            mark_network_available(&mut state.network_health);
            state.scores.get_mut(&id).unwrap().record(
                MeasurementKind::Excellent,
                Some(450),
                1,
                true,
            );
            let history_len = state.scores[&id].history.len();
            let network_generation = state.network_generation;
            let health_generation = state.network_health.generation;
            state.network_health.observe(
                network_health::ProbeRound {
                    succeeded: 1,
                    failed: 1,
                },
                2,
            );
            (id, network_generation, health_generation, history_len)
        };
        manager.finish_tester(
            5,
            &id,
            MeasurementKind::ConnectionFailure,
            None,
            "stale transition sample",
            old_network_generation,
            old_health_generation,
        );
        let state = manager.inner.lock().unwrap();
        assert_eq!(state.network_health.state, NetworkHealthState::Degraded);
        assert_eq!(state.scores[&id].history.len(), old_history_len);
        assert_eq!(state.scores[&id].connection_failures, 0);
        drop(state);
        drop(manager);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn unfamiliar_network_prioritizes_verified_historical_reliability() {
        let root =
            std::env::temp_dir().join(format!("chetor-inherited-order-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let reliable_id = "obfs4:reliable".to_string();
        let unreliable_id = "obfs4:unreliable".to_string();
        for network in ["old-a", "old-b"] {
            let identity = NetworkIdentity::new(Some(network), NetworkMetadata::default()).unwrap();
            let path = network_scores_path(&root, &identity);
            let mut reliable_score = Score::default();
            let mut unreliable_score = Score::default();
            for sample in 1..=6 {
                reliable_score.record(MeasurementKind::Excellent, Some(350), sample, true);
                unreliable_score.record(MeasurementKind::ConnectionFailure, None, sample, true);
            }
            let mut scores = HashMap::new();
            scores.insert(reliable_id.clone(), reliable_score);
            scores.insert(unreliable_id.clone(), unreliable_score);
            save_scores(&path, &scores).unwrap();
        }
        let target = network_scores_path(
            &root,
            &NetworkIdentity::new(None, NetworkMetadata::default()).unwrap(),
        );
        let estimates = load_inherited_estimates(&root, &target);
        assert!(estimates[&reliable_id].score > estimates[&unreliable_id].score);
        let mut queue = VecDeque::from([unreliable_id.clone(), reliable_id.clone()]);
        sort_testing_queue(&mut queue, &HashMap::new(), &estimates);
        assert_eq!(queue.front(), Some(&reliable_id));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn inherited_estimates_weight_history_sample_counts() {
        let root =
            std::env::temp_dir().join(format!("chetor-inherited-weight-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let id = "obfs4:weighted".to_string();
        let mut sparse = Score::default();
        sparse.record(MeasurementKind::Excellent, Some(400), 1, true);
        let mut frequent = Score::default();
        for at in 1..=9 {
            frequent.record(MeasurementKind::ConnectionFailure, None, at, true);
        }
        save_scores(
            &network_scores_path(
                &root,
                &NetworkIdentity::new(Some("sparse"), NetworkMetadata::default()).unwrap(),
            ),
            &HashMap::from([(id.clone(), sparse.clone())]),
        )
        .unwrap();
        save_scores(
            &network_scores_path(
                &root,
                &NetworkIdentity::new(Some("frequent"), NetworkMetadata::default()).unwrap(),
            ),
            &HashMap::from([(id.clone(), frequent.clone())]),
        )
        .unwrap();
        let target = network_scores_path(
            &root,
            &NetworkIdentity::new(None, NetworkMetadata::default()).unwrap(),
        );
        let estimate = load_inherited_estimates(&root, &target)[&id];
        let equal_weight = (sparse.rank_score() + frequent.rank_score() + 4.0 * 60.0) / 6.0;
        assert_eq!(estimate.samples, 10);
        assert!(estimate.score < equal_weight);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn local_measurements_override_inherited_estimate_and_quarantine_never_inherits() {
        let root = std::env::temp_dir().join(format!(
            "chetor-inherited-quarantine-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        let id = "obfs4:precedence".to_string();
        let mut local = Score::default();
        local.record(MeasurementKind::ConnectionFailure, None, 1, true);
        let mut inherited = HashMap::new();
        inherited.insert(
            id.clone(),
            InheritedEstimate {
                score: 99.0,
                samples: 100,
            },
        );
        let scores = HashMap::from([(id.clone(), local.clone())]);
        assert_eq!(
            testing_priority(&id, &scores, &inherited),
            local.rank_score()
        );

        let mut quarantined_source = Score::default();
        quarantined_source.record(MeasurementKind::Excellent, Some(400), 1, true);
        quarantined_source.mark_rejected(2, "source-network-only");
        let source = NetworkIdentity::new(Some("source-net"), NetworkMetadata::default()).unwrap();
        save_scores(
            &network_scores_path(&root, &source),
            &HashMap::from([(id.clone(), quarantined_source)]),
        )
        .unwrap();
        let target = network_scores_path(
            &root,
            &NetworkIdentity::new(None, NetworkMetadata::default()).unwrap(),
        );
        let estimates = load_inherited_estimates(&root, &target);
        assert!(estimates.contains_key(&id));
        let mut dest = load_network_scores(
            &root,
            &NetworkIdentity::new(None, NetworkMetadata::default()).unwrap(),
            &target,
        );
        dest.insert(id.clone(), Score::default());
        assert_eq!(dest[&id].rejected_at, None);
        assert!(estimates[&id].score > dest[&id].rank_score());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn inherited_estimates_cannot_make_a_bridge_serving_eligible() {
        let bridge = Bridge::parse("obfs4 relay.example:443 cert=fixture iat-mode=0").unwrap();
        let id = bridge.safe_id();
        let state = Inner {
            bridges: vec![bridge],
            scores: HashMap::from([(id.clone(), Score::default())]),
            inherited_scores: HashMap::from([(
                id,
                InheritedEstimate {
                    score: 99.0,
                    samples: 100,
                },
            )]),
            score_path: PathBuf::new(),
            network_identity: NetworkIdentity::new(None, NetworkMetadata::default()).unwrap(),
            network_generation: 0,
            network_health: NetworkHealthTracker::default(),
            workers: (1..=6).map(Worker::new).collect(),
            queue: VecDeque::new(),
            active_tests: HashSet::new(),
            active_recovery_tests: HashSet::new(),
            tester_paused: false,
            settings: Settings::default(),
            events: Vec::new(),
            started: 1,
        };
        assert_eq!(select_bridge(&state, 1, true), None);
        assert!(state.scores[&state.bridges[0].safe_id()]
            .last_tester_result
            .is_none());
    }

    #[test]
    fn missing_or_malformed_verified_history_yields_no_inherited_estimate() {
        let root =
            std::env::temp_dir().join(format!("chetor-inherited-invalid-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let active = network_scores_path(
            &root,
            &NetworkIdentity::new(None, NetworkMetadata::default()).unwrap(),
        );
        assert!(load_inherited_estimates(&root, &active).is_empty());
        let verified_dir = root.join("data/network-rankings/verified");
        fs::create_dir_all(&verified_dir).unwrap();
        fs::write(verified_dir.join("broken.json"), "{broken").unwrap();
        fs::write(
            verified_dir.join("partial.json"),
            "{\"entries\":[{\"id\":\"obfs4:bad\",\"value\":90,\"history\":\"1:unknown:-:1\"}]}",
        )
        .unwrap();
        assert!(load_inherited_estimates(&root, &active).is_empty());
        let incomplete = NetworkIdentity::new(
            None,
            NetworkMetadata {
                connection_profile: Some("unverified".into()),
                ..NetworkMetadata::default()
            },
        )
        .unwrap();
        let mut unverified_score = Score::default();
        unverified_score.record(MeasurementKind::Excellent, Some(300), 1, true);
        save_scores(
            &network_scores_path(&root, &incomplete),
            &HashMap::from([("obfs4:unverified".into(), unverified_score)]),
        )
        .unwrap();
        assert!(load_inherited_estimates(&root, &active).is_empty());
        let _ = fs::remove_dir_all(root);
    }
}
