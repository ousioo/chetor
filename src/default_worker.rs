use crate::serving::{EligibleServingWorker, WorkerSubsystem};
use crate::{
    config::Settings,
    network_health::{self, NetworkHealthSource, NetworkHealthState, NetworkHealthTracker},
};
use std::collections::VecDeque;
use std::{
    fs,
    io::{self, Read, Write},
    net::{TcpStream, ToSocketAddrs},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ConnectionMode {
    Direct,
    Obfs4,
    Snowflake,
    SnowflakeAmp,
    Meek,
}

impl ConnectionMode {
    pub const ALL: [Self; 5] = [
        Self::Direct,
        Self::Obfs4,
        Self::Snowflake,
        Self::SnowflakeAmp,
        Self::Meek,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Direct => "direct",
            Self::Obfs4 => "obfs4",
            Self::Snowflake => "snowflake",
            Self::SnowflakeAmp => "snowflake-amp",
            Self::Meek => "meek",
        }
    }

    #[allow(dead_code)]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Direct => "Direct Tor",
            Self::Obfs4 => "Built-in obfs4",
            Self::Snowflake => "Snowflake",
            Self::SnowflakeAmp => "Snowflake AMP",
            Self::Meek => "meek",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DefaultWorker {
    pub id: &'static str,
    pub mode: ConnectionMode,
    pub enabled: bool,
    pub socks_port: u16,
    pub control_port: u16,
    pub dns_port: u16,
    pub data_directory: PathBuf,
}

pub fn definitions(root: impl Into<PathBuf>) -> [DefaultWorker; 5] {
    let root = root.into();
    std::array::from_fn(|i| {
        let mode = ConnectionMode::ALL[i];
        DefaultWorker {
            id: mode.id(),
            mode,
            enabled: true,
            socks_port: 20000 + i as u16,
            control_port: 20100 + i as u16,
            dns_port: crate::serving::DEFAULT_DNS_PORT_BASE + i as u16,
            data_directory: root.join("data/default-workers").join(mode.id()),
        }
    })
}

pub fn build_config(worker: &DefaultWorker) -> io::Result<String> {
    if worker.mode == ConnectionMode::Obfs4 {
        return build_obfs4_config(worker);
    }
    if worker.mode == ConnectionMode::Snowflake {
        return build_snowflake_config(worker);
    }
    if worker.mode == ConnectionMode::Meek {
        return build_meek_config(worker);
    }
    if worker.mode != ConnectionMode::Direct {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            format!("connection mode '{}' is not configured", worker.mode.id()),
        ));
    }
    let data_directory = if worker.data_directory.is_absolute() {
        worker.data_directory.clone()
    } else {
        std::env::current_dir()?.join(&worker.data_directory)
    };
    let cookie = data_directory.join("control_auth_cookie");
    Ok(format!("ClientOnly 1\nUseBridges 0\nSocksPort 127.0.0.1:{}\nControlPort 127.0.0.1:{}\nDNSPort 127.0.0.1:{}\nCookieAuthentication 1\nCookieAuthFile {}\nDataDirectory {}\nLog notice file {}/tor.log\n",
        worker.socks_port, worker.control_port, worker.dns_port, cookie.display(), data_directory.display(), data_directory.display()))
}

const BUILTIN_CONFIG: &str = include_str!("../resources/default-workers/builtin.json");

fn obfs4_bridges(json: &str) -> io::Result<Vec<String>> {
    let invalid = || {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid bundled obfs4 configuration",
        )
    };
    let start = json.find("\"obfs4\"").ok_or_else(invalid)?;
    let tail = &json[start..];
    let open = tail.find('[').ok_or_else(invalid)?;
    let close = tail[open + 1..]
        .find(']')
        .map(|i| i + open + 1)
        .ok_or_else(invalid)?;
    let array = &tail[open + 1..close];
    let mut entries = Vec::new();
    let mut remaining = array;
    while let Some(q) = remaining.find('"') {
        remaining = &remaining[q + 1..];
        let end = remaining.find('"').ok_or_else(invalid)?;
        let entry = &remaining[..end];
        let fields = entry.split_whitespace().collect::<Vec<_>>();
        if fields.len() < 5
            || fields[0] != "obfs4"
            || !fields[1]
                .rsplit_once(':')
                .is_some_and(|(host, port)| !host.is_empty() && port.parse::<u16>().is_ok())
            || !fields.iter().any(|v| v.starts_with("cert=") && v.len() > 5)
            || !fields
                .iter()
                .any(|v| v.starts_with("iat-mode=") && matches!(&v[9..], "0" | "1"))
            || fields[2].len() != 40
            || !fields[2].bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(invalid());
        }
        entries.push(entry.to_string());
        remaining = &remaining[end + 1..];
    }
    if entries.len() != 7 {
        return Err(invalid());
    }
    Ok(entries)
}

fn snowflake_bridges(json: &str) -> io::Result<Vec<String>> {
    let invalid = || {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid bundled Snowflake configuration",
        )
    };
    let start = json.find("\"snowflake\"").ok_or_else(invalid)?;
    let tail = &json[start..];
    let open = tail.find('[').ok_or_else(invalid)?;
    let close = tail[open + 1..]
        .find(']')
        .map(|i| i + open + 1)
        .ok_or_else(invalid)?;
    let mut remaining = &tail[open + 1..close];
    let mut entries = Vec::new();
    while let Some(q) = remaining.find('"') {
        remaining = &remaining[q + 1..];
        let end = remaining.find('"').ok_or_else(invalid)?;
        let entry = &remaining[..end];
        let fields = entry.split_whitespace().collect::<Vec<_>>();
        if fields.len() < 7
            || fields[0] != "snowflake"
            || !fields[1]
                .rsplit_once(':')
                .is_some_and(|(host, port)| !host.is_empty() && port.parse::<u16>().is_ok())
            || !fields
                .iter()
                .any(|v| v.starts_with("fingerprint=") && v.len() == 52)
            || !fields.iter().any(|v| v.starts_with("url=https://"))
            || !fields.iter().any(|v| v.starts_with("fronts="))
            || !fields.iter().any(|v| v.starts_with("ice="))
            || !fields.iter().any(|v| v.starts_with("utls-imitate="))
        {
            return Err(invalid());
        }
        entries.push(entry.to_string());
        remaining = &remaining[end + 1..];
    }
    if entries.len() != 2 {
        return Err(invalid());
    }
    Ok(entries)
}

fn meek_bridge(json: &str) -> io::Result<String> {
    let invalid = || {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid bundled meek configuration",
        )
    };
    let start = json.find("\"meek\"").ok_or_else(invalid)?;
    let tail = &json[start..];
    let open = tail.find('[').ok_or_else(invalid)?;
    let close = tail[open + 1..]
        .find(']')
        .map(|i| i + open + 1)
        .ok_or_else(invalid)?;
    let array = &tail[open + 1..close];
    let first = array.find('"').ok_or_else(invalid)?;
    let entry = &array[first + 1..];
    let end = entry.find('"').ok_or_else(invalid)?;
    let bridge = &entry[..end];
    let fields = bridge.split_whitespace().collect::<Vec<_>>();
    if fields.len() < 4
        || fields[0] != "meek_lite"
        || !fields[1]
            .rsplit_once(':')
            .is_some_and(|(host, port)| !host.is_empty() && port.parse::<u16>().is_ok())
        || !fields.iter().any(|v| v.starts_with("url=https://"))
        || !fields
            .iter()
            .any(|v| v.starts_with("front=") && v.len() > 6)
    {
        return Err(invalid());
    }
    Ok(bridge.to_string())
}

fn build_meek_config(worker: &DefaultWorker) -> io::Result<String> {
    let bridge = meek_bridge(BUILTIN_CONFIG)?;
    let data_directory = if worker.data_directory.is_absolute() {
        worker.data_directory.clone()
    } else {
        std::env::current_dir()?.join(&worker.data_directory)
    };
    let cookie = data_directory.join("control_auth_cookie");
    let config = format!("ClientOnly 1\nUseBridges 1\nSocksPort 127.0.0.1:{}\nControlPort 127.0.0.1:{}\nDNSPort 127.0.0.1:{}\nCookieAuthentication 1\nCookieAuthFile {}\nDataDirectory {}\nLog notice file {}/tor.log\nClientTransportPlugin meek_lite exec /usr/bin/lyrebird\nBridge {}\n",
        worker.socks_port, worker.control_port, worker.dns_port, cookie.display(), data_directory.display(), data_directory.display(), bridge);
    Ok(config)
}

fn build_snowflake_config(worker: &DefaultWorker) -> io::Result<String> {
    let bridges = snowflake_bridges(BUILTIN_CONFIG)?;
    let data_directory = if worker.data_directory.is_absolute() {
        worker.data_directory.clone()
    } else {
        std::env::current_dir()?.join(&worker.data_directory)
    };
    let cookie = data_directory.join("control_auth_cookie");
    let mut config = format!("ClientOnly 1\nUseBridges 1\nSocksPort 127.0.0.1:{}\nControlPort 127.0.0.1:{}\nDNSPort 127.0.0.1:{}\nCookieAuthentication 1\nCookieAuthFile {}\nDataDirectory {}\nLog notice file {}/tor.log\nClientTransportPlugin snowflake exec /usr/bin/lyrebird\n",
        worker.socks_port, worker.control_port, worker.dns_port, cookie.display(), data_directory.display(), data_directory.display());
    for bridge in bridges {
        config.push_str("Bridge ");
        config.push_str(&bridge);
        config.push('\n');
    }
    Ok(config)
}

fn build_obfs4_config(worker: &DefaultWorker) -> io::Result<String> {
    let bridges = obfs4_bridges(BUILTIN_CONFIG)?;
    let data_directory = if worker.data_directory.is_absolute() {
        worker.data_directory.clone()
    } else {
        std::env::current_dir()?.join(&worker.data_directory)
    };
    let cookie = data_directory.join("control_auth_cookie");
    let mut config = format!("ClientOnly 1\nUseBridges 1\nSocksPort 127.0.0.1:{}\nControlPort 127.0.0.1:{}\nDNSPort 127.0.0.1:{}\nCookieAuthentication 1\nCookieAuthFile {}\nDataDirectory {}\nLog notice file {}/tor.log\nClientTransportPlugin obfs4 exec /usr/bin/lyrebird\n",
        worker.socks_port, worker.control_port, worker.dns_port, cookie.display(), data_directory.display(), data_directory.display());
    for bridge in bridges {
        config.push_str("Bridge ");
        config.push_str(&bridge);
        config.push('\n');
    }
    Ok(config)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WorkerState {
    Disabled,
    Unavailable(String),
    Stopped,
    Starting,
    Bootstrapping,
    Bootstrapped,
    Failed(String),
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkerHealth {
    pub state: WorkerState,
    pub bootstrap: u8,
    pub last_update: u64,
    pub failure_reason: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConnectivityState {
    Untested,
    Connected,
    Timeout,
    ConnectionFailure,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectivityHealth {
    pub state: ConnectivityState,
    pub latency_ms: Option<u64>,
    pub last_success: Option<u64>,
    pub consecutive_failures: u32,
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RestartHealth {
    pub count: u64,
    pub last_restart: Option<Instant>,
    pub reason: Option<String>,
    pub failures: u32,
    pub pending_reason: Option<String>,
}
const RANKING_HISTORY_LIMIT: usize = 50;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Measurement {
    pub success: bool,
    pub latency_ms: Option<u64>,
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WorkerRanking {
    pub history: VecDeque<Measurement>,
}

/// Each field is copied independently; snapshots do not imply an atomic cross-lock view.
#[allow(dead_code)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DefaultWorkerSnapshot {
    pub id: &'static str,
    pub transport: ConnectionMode,
    /// Current persisted configuration is not owned by this manager.
    pub configured_enabled: Option<bool>,
    pub effective_enabled: bool,
    pub state: &'static str,
    /// A handle is not proof of process liveness.
    pub process_handle_present: bool,
    pub bootstrap_percent: u8,
    pub status_updated_at: u64,
    pub connectivity: ConnectivityState,
    pub latency_ms: Option<u64>,
    pub last_success: Option<u64>,
    pub consecutive_failures: u32,
    pub ranking_score: Option<u32>,
    pub measurements: Vec<Measurement>,
    pub adapter_ready: bool,
    pub restart_count: u64,
    pub last_restart_age_seconds: Option<u64>,
    pub restart_reason: Option<&'static str>,
    pub restart_pending: bool,
    pub restart_failures: u32,
}

fn safe_restart_reason(reason: Option<&str>) -> Option<&'static str> {
    match reason {
        Some("unexpected process exit") => Some("unexpected process exit"),
        Some("bootstrap failure") => Some("bootstrap failure"),
        Some(_) => Some("other"),
        None => None,
    }
}
impl WorkerRanking {
    pub fn score(&self) -> Option<u32> {
        if self.history.is_empty() {
            return None;
        }
        let success =
            self.history.iter().filter(|m| m.success).count() as f64 / self.history.len() as f64;
        let latency: Vec<u64> = self
            .history
            .iter()
            .filter_map(|m| if m.success { m.latency_ms } else { None })
            .collect();
        let latency_score = if latency.is_empty() {
            0.0
        } else {
            1.0 - (latency.iter().sum::<u64>() as f64 / latency.len() as f64).min(5000.0) / 5000.0
        };
        Some((100.0 * (0.7 * success + 0.3 * latency_score)).round() as u32)
    }
    fn record(&mut self, sample: Measurement) {
        self.history.push_back(sample);
        while self.history.len() > RANKING_HISTORY_LIMIT {
            self.history.pop_front();
        }
    }
}

pub struct DefaultWorkerManager {
    root: PathBuf,
    initial_settings: Settings,
    workers: [DefaultWorker; 5],
    enabled: [AtomicBool; 5],
    power_operations: [Mutex<()>; 5],
    children: Mutex<Vec<Option<Child>>>,
    adapters: Mutex<Vec<Option<crate::dns_adapter::AdapterHandle>>>,
    health: Mutex<Vec<WorkerHealth>>,
    connectivity: Mutex<Vec<ConnectivityHealth>>,
    probe_in_flight: Vec<AtomicBool>,
    executable: PathBuf,
    xray_executable: PathBuf,
    curl: PathBuf,
    probe_url: String,
    restart_cooldown: u64,
    restarts: Mutex<Vec<RestartHealth>>,
    restarting: Mutex<Vec<bool>>,
    pending_restarts: Mutex<Vec<Option<String>>>,
    last_restart_started: Mutex<Option<Instant>>,
    restart_stagger: Duration,
    adapter_timeouts: crate::dns_adapter::AdapterTimeouts,
    probe_timeout: Duration,
    probe_connect_timeout: Duration,
    connectivity_failure_threshold: u32,
    network_health: Mutex<NetworkHealthTracker>,
    #[cfg(not(test))]
    network_health_clock: Instant,
    #[cfg(not(test))]
    network_probe_destinations: String,
    network_health_source: Option<NetworkHealthSource>,
    rankings: Mutex<Vec<WorkerRanking>>,
    ranking_path: PathBuf,
    stopping: AtomicBool,
    diagnostics: Arc<Mutex<Option<Arc<crate::diagnostics::Diagnostics>>>>,
    revision_observer: Mutex<Option<DefaultRevisionObserver>>,
}

struct DefaultRevisionObserver {
    notifier: Arc<crate::revision::RevisionNotifier>,
    last: Vec<DefaultWorkerSnapshot>,
}

struct NotifyDefaultChanges<'a>(&'a DefaultWorkerManager);
impl Drop for NotifyDefaultChanges<'_> {
    fn drop(&mut self) {
        self.0.notify_observable_changes();
    }
}

struct AtomicFlagReset<'a>(&'a AtomicBool);
impl Drop for AtomicFlagReset<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

pub struct DefaultWorkerService {
    manager: Arc<DefaultWorkerManager>,
    running: Arc<AtomicBool>,
    monitor: Option<JoinHandle<()>>,
    claimed: bool,
    stopping: Arc<AtomicBool>,
    xray: Arc<Mutex<Option<Child>>>,
    #[cfg(test)]
    xray_disabled: bool,
}
static DEFAULT_SERVICE_ACTIVE: AtomicBool = AtomicBool::new(false);
#[cfg(test)]
pub(crate) static DEFAULT_SERVICE_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
impl DefaultWorkerService {
    pub fn start(root: impl Into<PathBuf>, settings: &Settings) -> Self {
        Self::start_with_xray(root, settings, true)
    }
    pub fn start_without_xray(root: impl Into<PathBuf>, settings: &Settings) -> Self {
        Self::start_with_xray(root, settings, false)
    }
    pub(crate) fn start_without_xray_with_network_health(
        root: impl Into<PathBuf>,
        settings: &Settings,
        source: NetworkHealthSource,
    ) -> Self {
        Self::start_with_manager_and_xray(
            Arc::new(DefaultWorkerManager::with_network_health_source(
                root, settings, source,
            )),
            false,
        )
    }
    #[cfg(test)]
    pub(crate) fn start_without_xray_with_executable_and_network_health(
        root: impl Into<PathBuf>,
        settings: &Settings,
        executable: impl Into<PathBuf>,
        source: NetworkHealthSource,
    ) -> Self {
        Self::start_with_manager_and_xray(
            Arc::new(
                DefaultWorkerManager::with_executable_and_network_health_source(
                    root,
                    settings,
                    executable,
                    Some(source),
                ),
            ),
            false,
        )
    }
    #[cfg(test)]
    pub(crate) fn start_without_xray_with_executable(
        root: impl Into<PathBuf>,
        settings: &Settings,
        executable: impl Into<PathBuf>,
    ) -> Self {
        Self::start_with_manager_and_xray(
            Arc::new(DefaultWorkerManager::with_executable(
                root, settings, executable,
            )),
            false,
        )
    }
    fn start_with_xray(root: impl Into<PathBuf>, settings: &Settings, xray_enabled: bool) -> Self {
        Self::start_with_manager_and_xray(
            Arc::new(DefaultWorkerManager::new(root, settings)),
            xray_enabled,
        )
    }
    #[cfg(test)]
    fn start_with_manager(manager: Arc<DefaultWorkerManager>) -> Self {
        Self::start_with_manager_and_xray(manager, true)
    }
    fn start_with_manager_and_xray(manager: Arc<DefaultWorkerManager>, xray_enabled: bool) -> Self {
        if DEFAULT_SERVICE_ACTIVE
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return Self {
                manager,
                running: Arc::new(AtomicBool::new(false)),
                monitor: None,
                claimed: false,
                stopping: Arc::new(AtomicBool::new(true)),
                xray: Arc::new(Mutex::new(None)),
                #[cfg(test)]
                xray_disabled: !xray_enabled,
            };
        }
        for mode in ConnectionMode::ALL {
            let _ = manager.start(mode.id());
        }
        let running = Arc::new(AtomicBool::new(true));
        let stopping = Arc::new(AtomicBool::new(false));
        let xray_config = manager.root.join("data/default-workers/xray.json");
        let xray_child = Arc::new(Mutex::new(None));
        let thread_manager = Arc::clone(&manager);
        let thread_running = Arc::clone(&running);
        let thread_xray = Arc::clone(&xray_child);
        let thread_config = xray_config.clone();
        let monitor = thread::spawn(move || {
            if xray_enabled {
                sync_default_xray(&thread_manager, &thread_xray, &thread_config);
            }
            while thread_running.load(Ordering::SeqCst) {
                if xray_enabled {
                    thread_manager.monitor_once_with(|| {
                        sync_default_xray(&thread_manager, &thread_xray, &thread_config)
                    });
                } else {
                    thread_manager.monitor_once();
                }
                for _ in 0..50 {
                    if !thread_running.load(Ordering::SeqCst) {
                        break;
                    }
                    thread::sleep(Duration::from_millis(100));
                }
            }
        });
        Self {
            manager,
            running,
            monitor: Some(monitor),
            claimed: true,
            stopping,
            xray: xray_child,
            #[cfg(test)]
            xray_disabled: !xray_enabled,
        }
    }
    #[allow(dead_code)]
    pub fn manager(&self) -> &DefaultWorkerManager {
        &self.manager
    }
    pub(crate) fn manager_arc(&self) -> Arc<DefaultWorkerManager> {
        Arc::clone(&self.manager)
    }
    #[cfg(test)]
    pub(crate) fn xray_enabled(&self) -> bool {
        !self.xray_disabled
    }
    #[cfg(test)]
    pub(crate) fn xray_running(&self) -> bool {
        self.xray.lock().unwrap().is_some()
    }
    pub(crate) fn is_active(&self) -> bool {
        self.claimed
    }
    pub fn shutdown(&mut self) -> io::Result<()> {
        if !self.claimed {
            return Ok(());
        }
        self.stopping.store(true, Ordering::SeqCst);
        self.manager.stopping.store(true, Ordering::SeqCst);
        self.running.store(false, Ordering::SeqCst);
        if let Some(handle) = self.monitor.take() {
            let _ = handle.join();
        }
        let result = self.manager.shutdown();
        self.manager.save_rankings();
        if let Some(child) = self.xray.lock().unwrap().take() {
            let _ = terminate_owned(child);
        }
        DEFAULT_SERVICE_ACTIVE.store(false, Ordering::SeqCst);
        self.claimed = false;
        result
    }
}
impl Drop for DefaultWorkerService {
    fn drop(&mut self) {
        let _ = self.shutdown();
    }
}

fn sync_default_xray(
    manager: &DefaultWorkerManager,
    process: &Mutex<Option<Child>>,
    config_path: &PathBuf,
) {
    let ranked = manager.rankings();
    let eligible = ranked
        .first()
        .and_then(|(id, _)| {
            manager
                .workers
                .iter()
                .find(|w| w.id == id)
                .map(|w| (id.clone(), w.socks_port))
        })
        .into_iter()
        .collect::<Vec<_>>();
    sync_xray_config(
        &manager.root.join("config/xray.json"),
        config_path,
        process,
        &eligible,
        &manager.xray_executable,
        &manager.stopping,
    );
}

fn sync_xray_config(
    source: &Path,
    config_path: &Path,
    process: &Mutex<Option<Child>>,
    eligible: &[(String, u16)],
    binary: &Path,
    stopping: &AtomicBool,
) {
    let signature = eligible
        .iter()
        .map(|(id, _)| id.clone())
        .collect::<Vec<_>>();
    let mut child = process.lock().unwrap();
    let previous = config_path.with_extension("eligible");
    if fs::read_to_string(&previous).ok().as_deref() == Some(signature.join("\n").as_str()) {
        let mut active = false;
        if let Some(current) = child.as_mut() {
            match current.try_wait() {
                Ok(None) => active = true,
                Ok(Some(_)) => {
                    *child = None;
                }
                Err(_) => {
                    let _ = child.take().map(|mut dead| {
                        let _ = dead.wait();
                    });
                }
            }
        }
        if active {
            return;
        }
        let _ = fs::remove_file(&previous);
    }
    eprintln!(
        "default-worker Xray reconcile: selected={}",
        if eligible.is_empty() {
            "none (fail-closed)".to_string()
        } else {
            eligible
                .iter()
                .map(|(id, port)| format!("{id}@{port}"))
                .collect::<Vec<_>>()
                .join(",")
        }
    );
    if let Some(old) = child.take() {
        let _ = terminate_owned(old);
    }
    if !config_path.exists() {
        if let Some(parent) = config_path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Err(error) = fs::copy(source, config_path) {
            eprintln!("default-worker Xray config copy failed: {error}");
            return;
        }
    }
    if let Err(error) = crate::xray::configure_default_workers(config_path, eligible) {
        eprintln!("default-worker Xray config generation failed: {error}");
        return;
    }
    eprintln!("default-worker Xray config generated");
    if validate_xray_bounded(binary, config_path, Duration::from_secs(5), stopping) {
        eprintln!("default-worker Xray config validation passed");
        match spawn_owned(
            Command::new(binary)
                .args(["run", "-config"])
                .arg(config_path)
                .stdout(Stdio::null())
                .stderr(Stdio::null()),
        ) {
            Ok(new_child) => {
                *child = Some(new_child);
                if let Err(error) = fs::write(previous, signature.join("\n")) {
                    eprintln!("default-worker Xray eligibility state write failed: {error}");
                }
                eprintln!("default-worker Xray started");
            }
            Err(error) => eprintln!("default-worker Xray startup failed: {error}"),
        }
    } else {
        eprintln!("default-worker Xray config validation failed; routing remains stopped");
    }
}

fn validate_xray_bounded(
    binary: &Path,
    config_path: &Path,
    timeout: Duration,
    stopping: &AtomicBool,
) -> bool {
    let Ok(mut child) = spawn_owned(
        Command::new(binary)
            .args(["run", "-test", "-config"])
            .arg(config_path)
            .stdout(Stdio::null())
            .stderr(Stdio::null()),
    ) else {
        return false;
    };
    let start = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.success(),
            Ok(None) if !stopping.load(Ordering::SeqCst) && start.elapsed() < timeout => {
                thread::sleep(Duration::from_millis(25))
            }
            _ => {
                let _ = terminate_owned(child);
                return false;
            }
        }
    }
}

#[allow(dead_code)]
impl DefaultWorkerManager {
    #[allow(dead_code)]
    pub(crate) fn update_configuration(&self, body: &str) -> Result<Settings, String> {
        crate::config::update_shared(&self.root.join("config/chetor.toml"), body)
    }

    pub(crate) fn initial_settings(&self) -> Settings {
        self.initial_settings.clone()
    }

    fn worker_index(&self, id: &str) -> io::Result<usize> {
        self.workers
            .iter()
            .position(|worker| worker.id == id)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "unknown default worker"))
    }

    /// Persist the requested power state before applying it to the owned worker.
    pub(crate) fn set_power(&self, id: &str, enabled: bool) -> Result<(), String> {
        let i = self.worker_index(id).map_err(|error| error.to_string())?;
        let _notify = NotifyDefaultChanges(self);
        let _operation = self.power_operations[i].lock().unwrap();
        if self.stopping.load(Ordering::Acquire) {
            return Err("default worker manager is shutting down".into());
        }
        let key = match self.workers[i].mode {
            ConnectionMode::Direct => "default_worker_direct_enabled",
            ConnectionMode::Obfs4 => "default_worker_obfs4_enabled",
            ConnectionMode::Snowflake => "default_worker_snowflake_enabled",
            ConnectionMode::SnowflakeAmp => "default_worker_snowflake_amp_enabled",
            ConnectionMode::Meek => "default_worker_meek_enabled",
        };
        self.update_configuration(&format!("{key}={enabled}"))?;
        self.enabled[i].store(enabled, Ordering::Release);
        let result = if enabled {
            self.start_locked(id)
        } else {
            self.stop_locked(id)
        };
        result.map_err(|error| {
            format!(
                "power preference saved; runtime application failed: {}",
                error.kind()
            )
        })
    }
    #[cfg(test)]
    pub(crate) fn has_revision_notifier(
        &self,
        notifier: &Arc<crate::revision::RevisionNotifier>,
    ) -> bool {
        self.revision_observer
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|observer| Arc::ptr_eq(&observer.notifier, notifier))
    }
    pub(crate) fn attach_revision_notifier(
        &self,
        notifier: Arc<crate::revision::RevisionNotifier>,
    ) {
        *self.diagnostics.lock().unwrap() = Some(Arc::clone(&notifier.diagnostics));
        let last = self.observable_snapshots();
        *self.revision_observer.lock().unwrap() = Some(DefaultRevisionObserver { notifier, last });
    }

    fn observable_snapshots(&self) -> Vec<DefaultWorkerSnapshot> {
        let mut snapshots = self.worker_snapshots();
        for snapshot in &mut snapshots {
            snapshot.status_updated_at = 0;
            snapshot.last_success = None;
            snapshot.last_restart_age_seconds = None;
        }
        snapshots
    }

    fn notify_observable_changes(&self) {
        if self.revision_observer.lock().unwrap().is_none() {
            return;
        }
        let snapshots = self.observable_snapshots();
        let notifier = {
            let mut observer = self.revision_observer.lock().unwrap();
            observer.as_mut().and_then(|observer| {
                if observer.last == snapshots {
                    None
                } else {
                    for (before, after) in observer.last.iter().zip(&snapshots) {
                        if before.state != after.state {
                            observer.notifier.diagnostics.record(
                                "default_worker",
                                Some(after.id.into()),
                                "lifecycle",
                                after.state,
                            );
                        }
                        if before.adapter_ready != after.adapter_ready {
                            observer.notifier.diagnostics.record(
                                "default_worker",
                                Some(after.id.into()),
                                "adapter",
                                if after.adapter_ready {
                                    "ready"
                                } else {
                                    "unavailable"
                                },
                            );
                        }
                        if before.restart_count != after.restart_count {
                            observer.notifier.diagnostics.record(
                                "default_worker",
                                Some(after.id.into()),
                                "recovery",
                                "restart_attempted",
                            );
                        }
                    }
                    observer.last = snapshots;
                    Some(Arc::clone(&observer.notifier))
                }
            })
        };
        if let Some(notifier) = notifier {
            let _ = notifier.notify();
        }
    }
    #[allow(dead_code)]
    pub(crate) fn worker_snapshots(&self) -> Vec<DefaultWorkerSnapshot> {
        let health = self.health.lock().unwrap().clone();
        let connectivity = self.connectivity.lock().unwrap().clone();
        let rankings = self.rankings.lock().unwrap().clone();
        let restarts = self.restarts.lock().unwrap().clone();
        let handles: Vec<bool> = self
            .children
            .lock()
            .unwrap()
            .iter()
            .map(Option::is_some)
            .collect();
        let adapters: Vec<bool> = self
            .adapters
            .lock()
            .unwrap()
            .iter()
            .map(|a| a.as_ref().is_some_and(|a| a.is_running()))
            .collect();
        let configured =
            crate::config::cached_settings(&self.root.join("config/chetor.toml")).map(|s| {
                [
                    s.default_worker_direct_enabled,
                    s.default_worker_obfs4_enabled,
                    s.default_worker_snowflake_enabled,
                    s.default_worker_snowflake_amp_enabled,
                    s.default_worker_meek_enabled,
                ]
            });
        self.workers
            .iter()
            .enumerate()
            .map(|(i, worker)| {
                let state = match &health[i].state {
                    WorkerState::Disabled => "disabled",
                    WorkerState::Unavailable(_) => "unavailable",
                    WorkerState::Stopped => "stopped",
                    WorkerState::Starting => "starting",
                    WorkerState::Bootstrapping => "bootstrapping",
                    WorkerState::Bootstrapped => "bootstrapped",
                    WorkerState::Failed(_) => "failed",
                };
                DefaultWorkerSnapshot {
                    id: worker.id,
                    transport: worker.mode,
                    configured_enabled: configured.as_ref().map(|values| values[i]),
                    effective_enabled: self.enabled[i].load(Ordering::Acquire),
                    state,
                    process_handle_present: handles[i],
                    bootstrap_percent: health[i].bootstrap,
                    status_updated_at: health[i].last_update,
                    connectivity: connectivity[i].state.clone(),
                    latency_ms: connectivity[i].latency_ms,
                    last_success: connectivity[i].last_success,
                    consecutive_failures: connectivity[i].consecutive_failures,
                    ranking_score: rankings[i].score(),
                    measurements: rankings[i].history.iter().copied().collect(),
                    adapter_ready: adapters[i],
                    restart_count: restarts[i].count,
                    last_restart_age_seconds: restarts[i]
                        .last_restart
                        .map(|at| at.elapsed().as_secs()),
                    restart_reason: safe_restart_reason(restarts[i].reason.as_deref()),
                    restart_pending: restarts[i].pending_reason.is_some(),
                    restart_failures: restarts[i].failures,
                }
            })
            .collect()
    }
    pub fn new(root: impl Into<PathBuf>, settings: &Settings) -> Self {
        Self::with_executable(root, settings, "tor")
    }

    fn with_executable(
        root: impl Into<PathBuf>,
        settings: &Settings,
        executable: impl Into<PathBuf>,
    ) -> Self {
        Self::with_executable_and_network_health_source(root, settings, executable, None)
    }

    pub(crate) fn with_network_health_source(
        root: impl Into<PathBuf>,
        settings: &Settings,
        source: NetworkHealthSource,
    ) -> Self {
        Self::with_executable_and_network_health_source(root, settings, "tor", Some(source))
    }

    pub(crate) fn with_executable_and_network_health_source(
        root: impl Into<PathBuf>,
        settings: &Settings,
        executable: impl Into<PathBuf>,
        network_health_source: Option<NetworkHealthSource>,
    ) -> Self {
        let root = root.into();
        let workers = definitions(root.clone());
        let enabled = [
            settings.default_worker_direct_enabled,
            settings.default_worker_obfs4_enabled,
            settings.default_worker_snowflake_enabled,
            settings.default_worker_snowflake_amp_enabled,
            settings.default_worker_meek_enabled,
        ];
        let health = workers
            .iter()
            .enumerate()
            .map(|(i, w)| {
                let state = if !enabled[i] {
                    WorkerState::Disabled
                } else if !matches!(
                    w.mode,
                    ConnectionMode::Direct
                        | ConnectionMode::Obfs4
                        | ConnectionMode::Snowflake
                        | ConnectionMode::Meek
                ) {
                    WorkerState::Unavailable(format!(
                        "connection mode '{}' is not configured",
                        w.mode.id()
                    ))
                } else {
                    WorkerState::Stopped
                };
                WorkerHealth {
                    state,
                    bootstrap: 0,
                    last_update: epoch(),
                    failure_reason: None,
                }
            })
            .collect();
        let ranking_path = workers[0]
            .data_directory
            .parent()
            .unwrap()
            .join("rankings.tsv");
        let rankings = load_rankings(&ranking_path);
        #[cfg(test)]
        let network_health = {
            let mut tracker = NetworkHealthTracker::default();
            for tick in 1..=network_health::RECOVERY_THRESHOLD {
                tracker.observe(
                    network_health::ProbeRound {
                        succeeded: 2,
                        failed: 0,
                    },
                    u64::from(tick),
                );
            }
            tracker
        };
        #[cfg(not(test))]
        let network_health = NetworkHealthTracker::default();
        Self {
            root,
            initial_settings: settings.clone(),
            workers,
            enabled: enabled.map(AtomicBool::new),
            power_operations: std::array::from_fn(|_| Mutex::new(())),
            children: Mutex::new((0..5).map(|_| None).collect()),
            adapters: Mutex::new((0..5).map(|_| None).collect()),
            health: Mutex::new(health),
            connectivity: Mutex::new(
                (0..5)
                    .map(|_| ConnectivityHealth {
                        state: ConnectivityState::Untested,
                        latency_ms: None,
                        last_success: None,
                        consecutive_failures: 0,
                    })
                    .collect(),
            ),
            probe_in_flight: (0..5).map(|_| AtomicBool::new(false)).collect(),
            executable: executable.into(),
            xray_executable: PathBuf::from("/usr/local/bin/xray"),
            curl: "curl".into(),
            probe_url: "https://check.torproject.org/api/ip".into(),
            restart_cooldown: settings.restart_cooldown_seconds,
            restarts: Mutex::new((0..5).map(|_| RestartHealth::default()).collect()),
            restarting: Mutex::new(vec![false; 5]),
            pending_restarts: Mutex::new((0..5).map(|_| None).collect()),
            last_restart_started: Mutex::new(None),
            restart_stagger: Duration::from_secs(5),
            adapter_timeouts: crate::dns_adapter::AdapterTimeouts {
                dns_query: Duration::from_secs(settings.dns_query_timeout_seconds),
                dns_resolution: Duration::from_secs(settings.dns_resolution_timeout_seconds),
                tor_socks_connect: Duration::from_secs(settings.tor_socks_connect_timeout_seconds),
                tor_socks_handshake: Duration::from_secs(
                    settings.tor_socks_handshake_timeout_seconds,
                ),
            },
            probe_timeout: Duration::from_secs(settings.worker_connectivity_probe_timeout_seconds),
            probe_connect_timeout: Duration::from_secs(settings.tor_socks_connect_timeout_seconds),
            connectivity_failure_threshold: settings.failure_threshold,
            network_health: Mutex::new(network_health),
            #[cfg(not(test))]
            network_health_clock: Instant::now(),
            #[cfg(not(test))]
            network_probe_destinations: settings.network_probe_destinations.clone(),
            network_health_source,
            rankings: Mutex::new(rankings),
            ranking_path,
            stopping: AtomicBool::new(false),
            diagnostics: Arc::new(Mutex::new(None)),
            revision_observer: Mutex::new(None),
        }
    }

    pub fn state(&self, id: &str) -> Option<WorkerState> {
        self.workers
            .iter()
            .position(|w| w.id == id)
            .map(|i| self.health.lock().unwrap()[i].state.clone())
    }
    pub fn health(&self, id: &str) -> Option<WorkerHealth> {
        self.workers
            .iter()
            .position(|w| w.id == id)
            .map(|i| self.health.lock().unwrap()[i].clone())
    }
    pub fn connectivity(&self, id: &str) -> Option<ConnectivityHealth> {
        self.workers
            .iter()
            .position(|w| w.id == id)
            .map(|i| self.connectivity.lock().unwrap()[i].clone())
    }
    pub fn restart_health(&self, id: &str) -> Option<RestartHealth> {
        self.workers
            .iter()
            .position(|w| w.id == id)
            .map(|i| self.restarts.lock().unwrap()[i].clone())
    }
    pub fn rankings(&self) -> Vec<(String, u32)> {
        let rankings = self.rankings.lock().unwrap();
        let health = self.health.lock().unwrap();
        let connectivity = self.connectivity.lock().unwrap();
        let mut ranked = self
            .workers
            .iter()
            .enumerate()
            .filter_map(|(i, w)| {
                if !self.enabled[i].load(Ordering::Acquire)
                    || health[i].state != WorkerState::Bootstrapped
                    || connectivity[i].last_success.is_none()
                    || connectivity[i].consecutive_failures >= self.connectivity_failure_threshold
                {
                    return None;
                }
                rankings[i].score().map(|score| (w.id.to_string(), score))
            })
            .collect::<Vec<_>>();
        ranked.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        ranked
    }
    pub(crate) fn eligible_serving_workers(&self) -> Vec<EligibleServingWorker> {
        self.workers
            .iter()
            .enumerate()
            .filter_map(|(i, worker)| {
                let process_alive = self.children.lock().unwrap()[i]
                    .as_mut()
                    .is_some_and(|child| child.try_wait().is_ok_and(|status| status.is_none()));
                if !self.enabled[i].load(Ordering::Acquire)
                    || !process_alive
                    || self.health.lock().unwrap()[i].state != WorkerState::Bootstrapped
                {
                    return None;
                }
                let connected = {
                    let connectivity = self.connectivity.lock().unwrap();
                    connectivity[i].last_success.is_some()
                        && connectivity[i].consecutive_failures
                            < self.connectivity_failure_threshold
                        && connectivity[i].last_success.is_some()
                };
                let has_history = self.rankings.lock().unwrap()[i].score().is_some();
                (connected && has_history).then(|| EligibleServingWorker {
                    subsystem: WorkerSubsystem::Default,
                    id: worker.id.to_string(),
                    socks_port: worker.socks_port,
                })
            })
            .collect()
    }
    pub(crate) fn eligible_shared_serving_workers(&self) -> Vec<EligibleServingWorker> {
        self.eligible_serving_workers()
            .into_iter()
            .filter_map(|worker| {
                let i = self.workers.iter().position(|item| item.id == worker.id)?;
                if !self.ensure_worker_adapter(i) {
                    return None;
                }
                Some(worker)
            })
            .collect()
    }
    pub(crate) fn xray_executable(&self) -> &Path {
        &self.xray_executable
    }
    pub(crate) fn uses_network_health_source(&self) -> bool {
        self.network_health_source.is_some()
    }
    pub(crate) fn network_health_snapshot(&self) -> NetworkHealthTracker {
        self.network_snapshot()
    }
    pub fn ranking(&self, id: &str) -> Option<WorkerRanking> {
        self.workers
            .iter()
            .position(|w| w.id == id)
            .map(|i| self.rankings.lock().unwrap()[i].clone())
    }
    fn save_rankings(&self) {
        let state = self.rankings.lock().unwrap();
        let _ = save_rankings(&self.ranking_path, &self.workers, &state);
    }

    pub fn start(&self, id: &str) -> io::Result<()> {
        let i = self.worker_index(id)?;
        let _operation = self.power_operations[i].lock().unwrap();
        self.start_locked(id)
    }

    fn start_locked(&self, id: &str) -> io::Result<()> {
        let _notify = NotifyDefaultChanges(self);
        if self.stopping.load(Ordering::Acquire) {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "default worker manager is shutting down",
            ));
        }
        let i = self
            .workers
            .iter()
            .position(|w| w.id == id)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "unknown default worker"))?;
        if !self.enabled[i].load(Ordering::Acquire) {
            self.set_health(i, WorkerState::Disabled, 0, None);
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "default worker is disabled",
            ));
        }
        if !matches!(
            self.workers[i].mode,
            ConnectionMode::Direct
                | ConnectionMode::Obfs4
                | ConnectionMode::Snowflake
                | ConnectionMode::Meek
        ) {
            let msg = format!(
                "connection mode '{}' is not configured",
                self.workers[i].mode.id()
            );
            self.set_health(i, WorkerState::Unavailable(msg.clone()), 0, None);
            return Err(io::Error::new(io::ErrorKind::Unsupported, msg));
        }
        let already_running = {
            let mut children = self.children.lock().unwrap();
            if let Some(child) = children[i].as_mut() {
                if child.try_wait()?.is_none() {
                    true
                } else {
                    let _ = child.wait();
                    children[i] = None;
                    false
                }
            } else {
                false
            }
        };
        if already_running {
            self.ensure_worker_adapter(i);
            return Ok(());
        }
        self.stop_worker_adapter(i);
        let worker = &self.workers[i];
        self.set_health(i, WorkerState::Starting, 0, None);
        self.invalidate_connectivity(i);
        let result = (|| {
            fs::create_dir_all(&worker.data_directory)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&worker.data_directory, fs::Permissions::from_mode(0o700))?;
            }
            let config = build_config(worker)?;
            let path = worker.data_directory.join("torrc");
            fs::write(&path, config)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
            }
            spawn_owned(
                Command::new(&self.executable)
                    .arg("-f")
                    .arg(path)
                    .stdout(Stdio::null())
                    .stderr(Stdio::null()),
            )
        })();
        match result {
            Ok(child) => {
                self.children.lock().unwrap()[i] = Some(child);
                self.set_health(i, WorkerState::Starting, 0, None);
                self.ensure_worker_adapter(i);
                Ok(())
            }
            Err(e) => {
                self.set_health(
                    i,
                    WorkerState::Failed("process launch failed".into()),
                    0,
                    Some("process launch failed".into()),
                );
                Err(e)
            }
        }
    }

    pub fn stop(&self, id: &str) -> io::Result<()> {
        let i = self.worker_index(id)?;
        let _operation = self.power_operations[i].lock().unwrap();
        self.stop_locked(id)
    }

    fn stop_locked(&self, id: &str) -> io::Result<()> {
        let _notify = NotifyDefaultChanges(self);
        let i = self
            .workers
            .iter()
            .position(|w| w.id == id)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "unknown default worker"))?;
        self.stop_worker_adapter(i);
        stop_child(&mut self.children.lock().unwrap()[i])?;
        self.pending_restarts.lock().unwrap()[i] = None;
        self.restarts.lock().unwrap()[i].pending_reason = None;
        self.set_health(
            i,
            if self.enabled[i].load(Ordering::Acquire) {
                WorkerState::Stopped
            } else {
                WorkerState::Disabled
            },
            0,
            None,
        );
        self.invalidate_connectivity(i);
        Ok(())
    }

    pub fn restart(&self, id: &str) -> io::Result<()> {
        let i = self.worker_index(id)?;
        let _operation = self.power_operations[i].lock().unwrap();
        self.stop_locked(id)?;
        self.start_locked(id)
    }

    pub fn shutdown(&self) -> io::Result<()> {
        let _notify = NotifyDefaultChanges(self);
        self.stopping.store(true, Ordering::Release);
        let _operations: Vec<_> = self
            .power_operations
            .iter()
            .map(|operation| operation.lock().unwrap())
            .collect();
        self.pending_restarts.lock().unwrap().fill(None);
        for restart in self.restarts.lock().unwrap().iter_mut() {
            restart.pending_reason = None;
        }
        for i in 0..self.workers.len() {
            self.stop_worker_adapter(i);
        }
        let mut children = self.children.lock().unwrap();
        let mut first_error = None;
        for child in children.iter_mut() {
            if let Err(e) = stop_child(child) {
                if first_error.is_none() {
                    first_error = Some(e);
                }
            }
        }
        for i in 0..self.enabled.len() {
            self.set_health(
                i,
                if self.enabled[i].load(Ordering::Acquire) {
                    WorkerState::Stopped
                } else {
                    WorkerState::Disabled
                },
                0,
                None,
            );
            self.invalidate_connectivity(i);
        }
        first_error.map_or(Ok(()), Err)
    }
    fn set_health(
        &self,
        i: usize,
        state: WorkerState,
        bootstrap: u8,
        failure_reason: Option<String>,
    ) {
        self.health.lock().unwrap()[i] = WorkerHealth {
            state,
            bootstrap,
            last_update: epoch(),
            failure_reason,
        };
    }
    fn invalidate_connectivity(&self, i: usize) {
        self.connectivity.lock().unwrap()[i] = ConnectivityHealth {
            state: ConnectivityState::Untested,
            latency_ms: None,
            last_success: None,
            consecutive_failures: 0,
        };
    }

    fn ensure_worker_adapter(&self, i: usize) -> bool {
        let _notify = NotifyDefaultChanges(self);
        if self.stopping.load(Ordering::Acquire) || !self.enabled[i].load(Ordering::Acquire) {
            return false;
        }
        let process_alive = self.children.lock().unwrap()[i]
            .as_mut()
            .is_some_and(|child| child.try_wait().is_ok_and(|status| status.is_none()));
        if !process_alive {
            self.stop_worker_adapter(i);
            return false;
        }
        let mut adapters = self.adapters.lock().unwrap();
        if adapters[i]
            .as_ref()
            .is_some_and(|adapter| adapter.is_running())
        {
            return true;
        }
        adapters[i].take();
        let worker = &self.workers[i];
        let config = crate::dns_adapter::AdapterConfig {
            worker_id: self.workers[i].mode.id().to_string(),
            diagnostics: Arc::clone(&self.diagnostics),
            bind: (
                [127, 0, 0, 1],
                crate::serving::DEFAULT_ADAPTER_PORT_BASE + i as u16,
            )
                .into(),
            tor_dns: ([127, 0, 0, 1], worker.dns_port).into(),
            tor_socks: ([127, 0, 0, 1], worker.socks_port).into(),
            max_connections: 32,
            dns_timeout: self.adapter_timeouts.dns_query,
            dns_resolution_timeout: self.adapter_timeouts.dns_resolution,
            connect_timeout: self.adapter_timeouts.tor_socks_connect,
            handshake_timeout: self.adapter_timeouts.tor_socks_handshake,
        };
        match crate::dns_adapter::start(config) {
            Ok(adapter) => {
                adapters[i] = Some(adapter);
                true
            }
            Err(_) => false,
        }
    }

    fn stop_worker_adapter(&self, i: usize) {
        if let Some(adapter) = self.adapters.lock().unwrap()[i].take() {
            let _ = adapter.shutdown();
        }
    }
    pub fn monitor_once(&self) {
        self.monitor_once_with(|| {});
    }

    fn monitor_once_with(&self, mut after_worker: impl FnMut()) {
        let _notify = NotifyDefaultChanges(self);
        self.refresh_network_health();
        let mut probes = Vec::new();
        for i in 0..self.workers.len() {
            if self.stopping.load(Ordering::SeqCst) {
                break;
            }
            if !self.enabled[i].load(Ordering::Acquire) {
                after_worker();
                continue;
            }
            let exited = {
                let mut children = self.children.lock().unwrap();
                match children[i].as_mut() {
                    Some(child) => match child.try_wait() {
                        Ok(Some(_)) => {
                            children[i] = None;
                            true
                        }
                        Ok(None) => false,
                        Err(_) => {
                            let _ = stop_child(&mut children[i]);
                            true
                        }
                    },
                    None => false,
                }
            };
            if exited {
                self.stop_worker_adapter(i);
                self.set_health(
                    i,
                    WorkerState::Failed("Tor process exited unexpectedly".into()),
                    0,
                    Some("Tor process exited unexpectedly".into()),
                );
                self.invalidate_connectivity(i);
                self.request_restart(i, "unexpected process exit".into());
                after_worker();
                continue;
            }
            if self.children.lock().unwrap()[i].is_none() {
                after_worker();
                continue;
            }
            self.ensure_worker_adapter(i);
            match control_bootstrap(&self.workers[i]) {
                Ok(Some(progress)) => {
                    self.set_health(
                        i,
                        if progress >= 100 {
                            WorkerState::Bootstrapped
                        } else {
                            WorkerState::Bootstrapping
                        },
                        progress,
                        None,
                    );
                    if progress >= 100 {
                        probes.push(i);
                    } else {
                        self.invalidate_connectivity(i);
                    }
                }
                Ok(None) => self.set_health(i, WorkerState::Starting, 0, None),
                Err(reason) => {
                    self.set_health(
                        i,
                        WorkerState::Failed(reason.into()),
                        0,
                        Some(reason.into()),
                    );
                    self.invalidate_connectivity(i);
                    self.request_restart(i, "bootstrap failure".into());
                }
            }
            after_worker();
        }
        thread::scope(|scope| {
            for i in probes {
                scope.spawn(move || self.measure_worker(i));
            }
        });
        self.process_pending_restart();
    }

    pub(crate) fn refresh_network_health(&self) {
        if let Some(source) = &self.network_health_source {
            self.apply_network_health_snapshot(source());
        } else {
            #[cfg(not(test))]
            {
                let round = network_health::probe_destinations(
                    &self.network_probe_destinations,
                    network_health::PROBE_TIMEOUT,
                );
                let now_ms = self
                    .network_health_clock
                    .elapsed()
                    .as_millis()
                    .min(u128::from(u64::MAX)) as u64;
                self.observe_network_round(round, now_ms);
            }
        }
    }

    fn observe_network_round(&self, round: network_health::ProbeRound, now_ms: u64) {
        let mut observed = self.network_health.lock().unwrap().clone();
        observed.observe(round, now_ms);
        self.apply_network_health_snapshot(observed);
    }

    fn apply_network_health_snapshot(&self, observed: NetworkHealthTracker) {
        let mut current = self.network_health.lock().unwrap();
        let transition = current.state != observed.state;
        let state = observed.state;
        let changed = transition
            || current.last_round != observed.last_round
            || current.consecutive_failures != observed.consecutive_failures
            || current.consecutive_successes != observed.consecutive_successes
            || current.generation != observed.generation;
        *current = observed;
        drop(current);
        if changed && self.network_health_source.is_none() {
            let notifier = self
                .revision_observer
                .lock()
                .unwrap()
                .as_ref()
                .map(|observer| Arc::clone(&observer.notifier));
            if let Some(notifier) = notifier {
                if transition {
                    let detail = match state {
                        NetworkHealthState::Available => "available",
                        NetworkHealthState::Degraded => "degraded",
                        NetworkHealthState::Unavailable => "unavailable",
                        NetworkHealthState::Unknown => "unknown",
                        NetworkHealthState::Recovering => "recovering",
                    };
                    notifier
                        .diagnostics
                        .record("network_health", None, "transition", detail);
                }
                let _ = notifier.notify();
            }
        }
    }

    fn network_snapshot(&self) -> NetworkHealthTracker {
        self.network_health_source
            .as_ref()
            .map(|source| source())
            .unwrap_or_else(|| self.network_health.lock().unwrap().clone())
    }

    fn measure_worker(&self, i: usize) {
        if self.probe_in_flight[i]
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        let _probe_guard = AtomicFlagReset(&self.probe_in_flight[i]);
        if !self.enabled[i].load(Ordering::Acquire)
            || self.health.lock().unwrap()[i].state != WorkerState::Bootstrapped
        {
            return;
        }
        let initial_health = self.network_snapshot();
        let health_generation = initial_health.generation;
        let result = probe_socks(
            &self.curl,
            self.workers[i].socks_port,
            &self.probe_url,
            self.probe_connect_timeout,
            self.probe_timeout,
            &self.stopping,
        );
        self.refresh_network_health();
        let score_permitted = initial_health.permits_measurements(health_generation)
            && self
                .network_snapshot()
                .permits_measurements(health_generation);
        self.record_connectivity_result(i, result, score_permitted);
    }

    fn record_connectivity_result(
        &self,
        i: usize,
        result: Result<u64, ConnectivityState>,
        score_permitted: bool,
    ) {
        let _notify = NotifyDefaultChanges(self);
        let mut all = self.connectivity.lock().unwrap();
        let previous = &all[i];
        all[i] = match result {
            Ok(latency) => ConnectivityHealth {
                state: ConnectivityState::Connected,
                latency_ms: Some(latency),
                last_success: Some(epoch()),
                consecutive_failures: 0,
            },
            Err(ConnectivityState::Timeout) => ConnectivityHealth {
                state: ConnectivityState::Timeout,
                latency_ms: None,
                last_success: previous.last_success,
                consecutive_failures: previous.consecutive_failures.saturating_add(1),
            },
            Err(_) => ConnectivityHealth {
                state: ConnectivityState::ConnectionFailure,
                latency_ms: None,
                last_success: previous.last_success,
                consecutive_failures: previous.consecutive_failures.saturating_add(1),
            },
        };
        let sample = match result {
            Ok(latency) => Measurement {
                success: true,
                latency_ms: Some(latency),
            },
            Err(_) => Measurement {
                success: false,
                latency_ms: None,
            },
        };
        if score_permitted || result.is_ok() {
            self.rankings.lock().unwrap()[i].record(sample);
            self.save_rankings();
        }
        drop(all);
    }
    fn request_restart(&self, i: usize, reason: String) {
        if self.stopping.load(Ordering::SeqCst)
            || !self.enabled[i].load(Ordering::Acquire)
            || !matches!(
                self.workers[i].mode,
                ConnectionMode::Direct
                    | ConnectionMode::Obfs4
                    | ConnectionMode::Snowflake
                    | ConnectionMode::Meek
            )
        {
            return;
        }
        if reason != "unexpected process exit"
            && self.network_snapshot().state != NetworkHealthState::Available
        {
            return;
        }
        let mut pending = self.pending_restarts.lock().unwrap();
        if pending[i].is_none() {
            pending[i] = Some(reason.clone());
        }
        self.restarts.lock().unwrap()[i].pending_reason = pending[i].clone();
    }

    fn process_pending_restart(&self) {
        self.process_pending_restart_at(Instant::now());
    }

    fn process_pending_restart_at(&self, now: Instant) -> Option<usize> {
        if self.stopping.load(Ordering::SeqCst) {
            return None;
        }
        if self
            .last_restart_started
            .lock()
            .unwrap()
            .is_some_and(|last| now.saturating_duration_since(last) < self.restart_stagger)
        {
            return None;
        }
        let candidate = {
            let mut pending = self.pending_restarts.lock().unwrap();
            let mut stats = self.restarts.lock().unwrap();
            (0..self.workers.len()).find_map(|i| {
                let reason = pending[i].as_ref()?;
                if !self.enabled[i].load(Ordering::Acquire)
                    || !matches!(
                        self.workers[i].mode,
                        ConnectionMode::Direct
                            | ConnectionMode::Obfs4
                            | ConnectionMode::Snowflake
                            | ConnectionMode::Meek
                    )
                    || !restart_due(&stats[i], now, Duration::from_secs(self.restart_cooldown))
                {
                    if !self.enabled[i].load(Ordering::Acquire) {
                        pending[i] = None;
                        stats[i].pending_reason = None;
                    }
                    return None;
                }
                let reason = reason.clone();
                pending[i] = None;
                stats[i].pending_reason = None;
                Some((i, reason))
            })
        };
        let (i, reason) = candidate?;
        {
            let mut active = self.restarting.lock().unwrap();
            if active[i] {
                self.pending_restarts.lock().unwrap()[i] = Some(reason.clone());
                self.restarts.lock().unwrap()[i].pending_reason = Some(reason);
                return None;
            }
            active[i] = true;
        }
        let _operation = self.power_operations[i].lock().unwrap();
        if !self.enabled[i].load(Ordering::Acquire) {
            self.restarting.lock().unwrap()[i] = false;
            return None;
        }
        let _ = stop_child(&mut self.children.lock().unwrap()[i]);
        self.set_health(i, WorkerState::Starting, 0, None);
        self.invalidate_connectivity(i);
        let result = self.start_locked(self.workers[i].id);
        let mut stats = self.restarts.lock().unwrap();
        stats[i].count = stats[i].count.saturating_add(1);
        stats[i].last_restart = Some(now);
        stats[i].reason = Some(reason.clone());
        if result.is_err() {
            stats[i].failures = stats[i].failures.saturating_add(1);
            stats[i].pending_reason = Some(reason.clone());
        } else {
            stats[i].failures = 0;
        }
        let retry = result.is_err().then_some(reason);
        drop(stats);
        if let Some(reason) = retry {
            self.pending_restarts.lock().unwrap()[i] = Some(reason);
        }
        *self.last_restart_started.lock().unwrap() = Some(now);
        self.restarting.lock().unwrap()[i] = false;
        Some(i)
    }
}

fn restart_due(state: &RestartHealth, now: Instant, cooldown: Duration) -> bool {
    let backoff = if state.failures == 0 {
        Duration::ZERO
    } else {
        Duration::from_secs(2u64.saturating_pow(state.failures.min(10)).min(900))
    };
    state
        .last_restart
        .is_none_or(|last| now.saturating_duration_since(last) >= cooldown.max(backoff))
}
fn probe_socks(
    curl: &PathBuf,
    port: u16,
    url: &str,
    connect_timeout: Duration,
    request_timeout: Duration,
    stopping: &AtomicBool,
) -> Result<u64, ConnectivityState> {
    let start = std::time::Instant::now();
    let mut child = spawn_owned(
        Command::new(curl)
            .args([
                "-q",
                "--silent",
                "--show-error",
                "--fail",
                "--output",
                "/dev/null",
                "--connect-timeout",
                &connect_timeout.as_secs().to_string(),
                "--max-time",
                &request_timeout.as_secs().to_string(),
                "--proxy",
                &format!("socks5h://127.0.0.1:{port}"),
                "--noproxy",
                "",
                url,
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null()),
    )
    .map_err(|_| ConnectivityState::ConnectionFailure)?;
    loop {
        if stopping.load(Ordering::SeqCst) {
            let _ = terminate_owned(child);
            return Err(ConnectivityState::ConnectionFailure);
        }
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Ok(start.elapsed().as_millis() as u64),
            Ok(Some(status)) if status.code() == Some(28) => {
                return Err(ConnectivityState::Timeout)
            }
            Ok(Some(_)) => return Err(ConnectivityState::ConnectionFailure),
            Ok(None) if start.elapsed() < request_timeout + Duration::from_secs(1) => {
                thread::sleep(Duration::from_millis(25))
            }
            _ => {
                let _ = terminate_owned(child);
                return Err(ConnectivityState::Timeout);
            }
        }
    }
}

fn load_rankings(path: &PathBuf) -> Vec<WorkerRanking> {
    let mut rankings = vec![WorkerRanking::default(); 5];
    let Ok(text) = fs::read_to_string(path) else {
        return rankings;
    };
    for line in text.lines() {
        let fields = line.split('\t').collect::<Vec<_>>();
        if fields.len() != 3 {
            continue;
        }
        let Some(i) = ConnectionMode::ALL.iter().position(|m| m.id() == fields[0]) else {
            continue;
        };
        let sample = match fields[1] {
            "ok" => fields[2].parse::<u64>().ok().map(|latency_ms| Measurement {
                success: true,
                latency_ms: Some(latency_ms),
            }),
            "fail" if fields[2] == "-" => Some(Measurement {
                success: false,
                latency_ms: None,
            }),
            _ => None,
        };
        if let Some(sample) = sample {
            rankings[i].record(sample);
        }
    }
    rankings
}

fn save_rankings(
    path: &PathBuf,
    workers: &[DefaultWorker; 5],
    rankings: &[WorkerRanking],
) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("tsv.tmp");
    let mut text = String::from("# CHETOR default-worker rankings v1\n");
    for (worker, ranking) in workers.iter().zip(rankings) {
        for measurement in &ranking.history {
            match (measurement.success, measurement.latency_ms) {
                (true, Some(ms)) => text.push_str(&format!("{}\tok\t{}\n", worker.id, ms)),
                (false, None) => text.push_str(&format!("{}\tfail\t-\n", worker.id)),
                _ => continue,
            }
        }
    }
    fs::write(&tmp, text)?;
    fs::rename(tmp, path)
}

fn epoch() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
fn control_bootstrap(worker: &DefaultWorker) -> Result<Option<u8>, &'static str> {
    let raw = fs::read(worker.data_directory.join("control_auth_cookie"))
        .map_err(|_| "control cookie unavailable")?;
    let cookie = raw.iter().map(|b| format!("{b:02x}")).collect::<String>();
    let addr = format!("127.0.0.1:{}", worker.control_port);
    let mut stream = addr
        .to_socket_addrs()
        .map_err(|_| "control address invalid")?
        .next()
        .ok_or("control address unavailable")?
        .pipe_connect()?;
    stream
        .set_read_timeout(Some(Duration::from_millis(300)))
        .map_err(|_| "control timeout setup failed")?;
    stream
        .set_write_timeout(Some(Duration::from_millis(300)))
        .map_err(|_| "control timeout setup failed")?;
    stream
        .write_all(
            format!("AUTHENTICATE {cookie}\r\nGETINFO status/bootstrap-phase\r\nQUIT\r\n")
                .as_bytes(),
        )
        .map_err(|_| "control request failed")?;
    let mut response = String::new();
    stream
        .take(4096)
        .read_to_string(&mut response)
        .map_err(|_| "control response failed")?;
    parse_control_response(&response)
}
fn parse_control_response(response: &str) -> Result<Option<u8>, &'static str> {
    if response.contains("515") {
        return Err("control authentication failed");
    }
    if !response.contains("250 OK") {
        return Err("control response invalid");
    }
    let Some(progress) = response
        .split("PROGRESS=")
        .nth(1)
        .and_then(|s| s.split(|c: char| !c.is_ascii_digit()).next())
        .and_then(|s| s.parse::<u8>().ok())
    else {
        return Ok(None);
    };
    Ok(Some(progress.min(100)))
}
trait ConnectTimeout {
    fn pipe_connect(self) -> Result<TcpStream, &'static str>;
}
impl ConnectTimeout for std::net::SocketAddr {
    fn pipe_connect(self) -> Result<TcpStream, &'static str> {
        TcpStream::connect_timeout(&self, Duration::from_millis(250))
            .map_err(|_| "control port unavailable")
    }
}

fn stop_child(child: &mut Option<Child>) -> io::Result<()> {
    if let Some(process) = child.take() {
        terminate_owned(process)?;
    }
    Ok(())
}

pub(crate) fn spawn_owned(command: &mut Command) -> io::Result<Child> {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    command.spawn()
}

pub(crate) fn terminate_owned(mut child: Child) -> io::Result<()> {
    #[cfg(unix)]
    {
        unsafe extern "C" {
            fn kill(pid: i32, signal: i32) -> i32;
        }
        const SIGTERM: i32 = 15;
        const SIGKILL: i32 = 9;
        let group = -(child.id() as i32);
        unsafe {
            let _ = kill(group, SIGTERM);
        }
        let deadline = std::time::Instant::now() + Duration::from_millis(150);
        while std::time::Instant::now() < deadline {
            if child.try_wait()?.is_some() {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        unsafe {
            let _ = kill(group, SIGKILL);
        }
        match child.try_wait()? {
            Some(_) => Ok(()),
            None => child.wait().map(|_| ()),
        }
    }
    #[cfg(not(unix))]
    {
        if child.try_wait()?.is_none() {
            child.kill()?;
        }
        child.wait().map(|_| ())
    }
}

impl Drop for DefaultWorkerManager {
    fn drop(&mut self) {
        if let Ok(children) = self.children.get_mut() {
            for child in children {
                let _ = stop_child(child);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn independent_network_health_notifies_shared_revision() {
        let root = std::env::temp_dir().join(format!(
            "chetor-default-network-revision-{}",
            std::process::id()
        ));
        let manager = DefaultWorkerManager::new(&root, &Settings::default());
        let notifier = Arc::new(crate::revision::RevisionNotifier::new());
        manager.attach_revision_notifier(Arc::clone(&notifier));
        let mut health = manager.network_health.lock().unwrap().clone();
        health.consecutive_failures += 1;
        manager.apply_network_health_snapshot(health.clone());
        let revision = notifier.revision();
        assert!(revision > 0);
        health.last_transition_ms += 1;
        manager.apply_network_health_snapshot(health);
        assert_eq!(notifier.revision(), revision);
        notifier.shutdown();
        manager.shutdown().unwrap();
    }

    #[test]
    fn default_revision_tracks_changes_and_ignores_timestamps() {
        let root =
            std::env::temp_dir().join(format!("chetor-revision-default-{}", std::process::id()));
        let manager = DefaultWorkerManager::new(&root, &Settings::default());
        let notifier = Arc::new(crate::revision::RevisionNotifier::new());
        manager.attach_revision_notifier(Arc::clone(&notifier));
        assert_eq!(notifier.revision(), 0);
        manager.set_health(0, WorkerState::Bootstrapping, 42, None);
        manager.notify_observable_changes();
        assert!(notifier
            .diagnostics
            .snapshot()
            .iter()
            .any(|event| event.category == "lifecycle" && event.detail == "bootstrapping"));
        let first = notifier.revision();
        assert!(first > 0);
        manager.set_health(0, WorkerState::Bootstrapping, 42, None);
        manager.health.lock().unwrap()[0].last_update += 10;
        manager.notify_observable_changes();
        assert_eq!(notifier.revision(), first);
        manager.record_connectivity_result(0, Ok(3000), true);
        assert!(notifier.revision() > first);
        let second = notifier.revision();
        assert_eq!(notifier.notify(), Some(second + 1));
        notifier.shutdown();
        manager.shutdown().unwrap();
        assert_eq!(notifier.revision(), second + 1);
        let _ = fs::remove_dir_all(root);
    }

    #[cfg(unix)]
    #[test]
    fn default_revision_reports_synthetic_process_start_and_stop() {
        let root =
            std::env::temp_dir().join(format!("chetor-revision-process-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let executable = mock_tor(&root);
        let manager =
            DefaultWorkerManager::with_executable(&root, &Settings::default(), executable);
        let notifier = Arc::new(crate::revision::RevisionNotifier::new());
        manager.attach_revision_notifier(Arc::clone(&notifier));
        manager.start("direct").unwrap();
        let started = notifier.revision();
        assert!(started > 0);
        assert!(manager.worker_snapshots()[0].process_handle_present);
        manager.stop("direct").unwrap();
        assert!(notifier.revision() > started);
        assert!(!manager.worker_snapshots()[0].process_handle_present);
        notifier.shutdown();
        manager.shutdown().unwrap();
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn default_snapshots_are_bounded_sanitized_and_read_only() {
        let settings = Settings {
            default_worker_direct_enabled: false,
            ..Settings::default()
        };
        let root =
            std::env::temp_dir().join(format!("chetor-snapshot-default-{}", std::process::id()));
        let manager = Arc::new(DefaultWorkerManager::new(&root, &settings));
        {
            let mut rankings = manager.rankings.lock().unwrap();
            for _ in 0..100 {
                rankings[1].record(Measurement {
                    success: true,
                    latency_ms: Some(3500),
                });
            }
        }
        manager.health.lock().unwrap()[2].state = WorkerState::Failed("secret bridge text".into());
        manager.restarts.lock().unwrap()[2].reason = Some("secret credential".into());
        let snapshot = manager.worker_snapshots();
        assert_eq!(snapshot.len(), 5);
        assert_eq!(snapshot[0].state, "disabled");
        assert_eq!(snapshot[3].state, "unavailable");
        assert_eq!(snapshot[1].measurements.len(), RANKING_HISTORY_LIMIT);
        assert_eq!(snapshot[0].latency_ms, None);
        assert_eq!(snapshot[2].restart_reason, Some("other"));
        assert!(!format!("{snapshot:?}").contains("secret"));
        assert!(snapshot
            .iter()
            .all(|w| !w.process_handle_present && !w.adapter_ready));
        let threads: Vec<_> = (0..4)
            .map(|_| {
                let manager = Arc::clone(&manager);
                std::thread::spawn(move || {
                    for _ in 0..100 {
                        assert_eq!(manager.worker_snapshots().len(), 5);
                    }
                })
            })
            .collect();
        for thread in threads {
            thread.join().unwrap();
        }
        assert!(!root.exists());
    }

    #[test]
    fn five_default_workers_are_stable_enabled_and_collision_free() {
        let workers = definitions("root");
        assert_eq!(workers.len(), 5);
        assert!(workers.iter().all(|w| w.enabled));
        for i in 0..workers.len() {
            assert_eq!(workers[i].id, ConnectionMode::ALL[i].id());
            assert!(workers[..i].iter().all(|p| p.id != workers[i].id
                && p.socks_port != workers[i].socks_port
                && p.control_port != workers[i].control_port
                && p.data_directory != workers[i].data_directory));
            assert_ne!(workers[i].socks_port, workers[i].control_port);
        }
    }

    #[test]
    fn rankings_reward_reliability_then_latency_and_are_deterministic() {
        let mut reliable = WorkerRanking::default();
        for _ in 0..10 {
            reliable.record(Measurement {
                success: true,
                latency_ms: Some(900),
            });
        }
        let mut unreliable = WorkerRanking::default();
        unreliable.record(Measurement {
            success: true,
            latency_ms: Some(10),
        });
        for _ in 0..9 {
            unreliable.record(Measurement {
                success: false,
                latency_ms: None,
            });
        }
        assert!(reliable.score().unwrap() > unreliable.score().unwrap());
        let mut quick = WorkerRanking::default();
        let mut slow = WorkerRanking::default();
        for _ in 0..5 {
            quick.record(Measurement {
                success: true,
                latency_ms: Some(100),
            });
            slow.record(Measurement {
                success: true,
                latency_ms: Some(1000),
            });
        }
        assert!(quick.score().unwrap() > slow.score().unwrap());
        for i in 0..(RANKING_HISTORY_LIMIT + 5) {
            quick.record(Measurement {
                success: i % 2 == 0,
                latency_ms: Some(500),
            });
        }
        assert_eq!(quick.history.len(), RANKING_HISTORY_LIMIT);
    }

    #[test]
    fn ranking_persistence_retains_disabled_history_and_ignores_corruption() {
        let root = std::env::temp_dir().join(format!("chetor-rankings-{}", std::process::id()));
        let workers = definitions(&root);
        let path = root.join("data/default-workers/rankings.tsv");
        let mut rankings = vec![WorkerRanking::default(); 5];
        rankings[1].record(Measurement {
            success: true,
            latency_ms: Some(400),
        });
        rankings[1].record(Measurement {
            success: false,
            latency_ms: None,
        });
        save_rankings(&path, &workers, &rankings).unwrap();
        let loaded = load_rankings(&path);
        assert_eq!(loaded, rankings);
        fs::write(&path, "bad\nobfs4\tok\t400\nunknown\tok\t1\n").unwrap();
        assert_eq!(load_rankings(&path)[1].history.len(), 1);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn only_healthy_enabled_connected_workers_are_eligible() {
        let root =
            std::env::temp_dir().join(format!("chetor-rank-eligibility-{}", std::process::id()));
        let mut settings = Settings::default();
        settings.default_worker_obfs4_enabled = false;
        let manager = DefaultWorkerManager::with_executable(&root, &settings, "mock");
        manager.rankings.lock().unwrap()[0].record(Measurement {
            success: true,
            latency_ms: Some(300),
        });
        manager.rankings.lock().unwrap()[1].record(Measurement {
            success: true,
            latency_ms: Some(300),
        });
        manager.health.lock().unwrap()[0].state = WorkerState::Bootstrapped;
        manager.health.lock().unwrap()[1].state = WorkerState::Bootstrapped;
        manager.connectivity.lock().unwrap()[0] = ConnectivityHealth {
            state: ConnectivityState::Connected,
            latency_ms: Some(300),
            last_success: Some(1),
            consecutive_failures: 0,
        };
        manager.connectivity.lock().unwrap()[1] = ConnectivityHealth {
            state: ConnectivityState::Connected,
            latency_ms: Some(300),
            last_success: Some(1),
            consecutive_failures: 0,
        };
        assert_eq!(manager.rankings().len(), 1);
        assert_eq!(manager.rankings()[0].0, "direct");
        drop(manager);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn common_default_eligibility_requires_enabled_bootstrapped_connected_history() {
        let root = std::env::temp_dir().join(format!(
            "chetor-default-shared-eligibility-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        let mut settings = Settings::default();
        settings.default_worker_obfs4_enabled = false;
        let manager = DefaultWorkerManager::with_executable(&root, &settings, "mock");
        manager.children.lock().unwrap()[0] =
            Some(spawn_owned(Command::new("/bin/sleep").arg("60")).unwrap());
        manager.children.lock().unwrap()[1] =
            Some(spawn_owned(Command::new("/bin/sleep").arg("60")).unwrap());
        manager.health.lock().unwrap()[0].state = WorkerState::Bootstrapped;
        manager.connectivity.lock().unwrap()[0] = ConnectivityHealth {
            state: ConnectivityState::Connected,
            latency_ms: Some(500),
            last_success: Some(1),
            consecutive_failures: 0,
        };
        manager.rankings.lock().unwrap()[0].record(Measurement {
            success: true,
            latency_ms: Some(500),
        });
        manager.health.lock().unwrap()[1].state = WorkerState::Bootstrapped;
        manager.connectivity.lock().unwrap()[1] = ConnectivityHealth {
            state: ConnectivityState::Connected,
            latency_ms: Some(100),
            last_success: Some(1),
            consecutive_failures: 0,
        };
        manager.rankings.lock().unwrap()[1].record(Measurement {
            success: true,
            latency_ms: Some(100),
        });
        let eligible = manager.eligible_serving_workers();
        assert_eq!(eligible.len(), 1);
        assert_eq!(eligible[0].id, "direct");
        assert_eq!(eligible[0].socks_port, 20000);
        manager.shutdown().unwrap();
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn tor_success_survives_direct_network_failure_two_worker_failures_and_recovers() {
        let root =
            std::env::temp_dir().join(format!("chetor-default-hysteresis-{}", std::process::id()));
        let manager =
            DefaultWorkerManager::with_executable(&root, &Settings::default(), mock_tor(&root));
        manager.start("direct").unwrap();
        manager.health.lock().unwrap()[0].state = WorkerState::Bootstrapped;
        manager.rankings.lock().unwrap()[0].record(Measurement {
            success: true,
            latency_ms: Some(30_000),
        });
        manager.connectivity.lock().unwrap()[0] = ConnectivityHealth {
            state: ConnectivityState::Connected,
            latency_ms: Some(30_000),
            last_success: Some(1),
            consecutive_failures: 0,
        };
        for tick in 1..=network_health::FAILURE_THRESHOLD {
            manager.observe_network_round(
                network_health::ProbeRound {
                    succeeded: 0,
                    failed: 3,
                },
                tick as u64,
            );
        }
        assert_eq!(
            manager.network_health.lock().unwrap().state,
            NetworkHealthState::Unavailable
        );
        assert_eq!(manager.eligible_serving_workers().len(), 1);

        manager.record_connectivity_result(0, Err(ConnectivityState::Timeout), false);
        manager.record_connectivity_result(0, Err(ConnectivityState::Timeout), false);
        assert_eq!(manager.eligible_serving_workers().len(), 1);
        manager.record_connectivity_result(0, Err(ConnectivityState::Timeout), false);
        assert!(manager.eligible_serving_workers().is_empty());

        manager.record_connectivity_result(0, Ok(30_000), false);
        assert_eq!(
            manager.connectivity("direct").unwrap().latency_ms,
            Some(30_000)
        );
        assert_eq!(manager.eligible_serving_workers().len(), 1);
        assert!(manager
            .pending_restarts
            .lock()
            .unwrap()
            .iter()
            .all(Option::is_none));
        manager.shutdown().unwrap();
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn default_only_service_starts_supported_workers_and_shuts_them_down() {
        let _guard = DEFAULT_SERVICE_TEST_LOCK.lock().unwrap();
        let root =
            std::env::temp_dir().join(format!("chetor-default-service-{}", std::process::id()));
        let manager = Arc::new(DefaultWorkerManager::with_executable(
            &root,
            &Settings::default(),
            mock_tor(&root),
        ));
        let mut service = DefaultWorkerService::start_with_manager(Arc::clone(&manager));
        for id in ["direct", "obfs4", "snowflake", "meek"] {
            assert!(matches!(
                service.manager().state(id),
                Some(WorkerState::Starting)
            ));
        }
        assert!(matches!(
            service.manager().state("snowflake-amp"),
            Some(WorkerState::Unavailable(_))
        ));
        let began = std::time::Instant::now();
        service.shutdown().unwrap();
        assert!(began.elapsed() < Duration::from_secs(2));
        assert!(manager.children.lock().unwrap().iter().all(Option::is_none));
        assert!(manager.ranking_path.exists());
        assert!(matches!(
            manager.state("direct"),
            Some(WorkerState::Stopped)
        ));
        drop(service);
        drop(manager);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn default_only_service_all_disabled_creates_no_children() {
        let _guard = DEFAULT_SERVICE_TEST_LOCK.lock().unwrap();
        let root = std::env::temp_dir().join(format!("chetor-default-off-{}", std::process::id()));
        let mut settings = Settings::default();
        settings.default_worker_direct_enabled = false;
        settings.default_worker_obfs4_enabled = false;
        settings.default_worker_snowflake_enabled = false;
        settings.default_worker_snowflake_amp_enabled = false;
        settings.default_worker_meek_enabled = false;
        let manager = Arc::new(DefaultWorkerManager::with_executable(
            &root,
            &settings,
            mock_tor(&root),
        ));
        let mut service = DefaultWorkerService::start_with_manager(Arc::clone(&manager));
        assert!(manager.children.lock().unwrap().iter().all(Option::is_none));
        service.shutdown().unwrap();
        drop(service);
        drop(manager);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn mock_xray_reloads_only_for_changed_selection_and_cleans_up() {
        let root =
            std::env::temp_dir().join(format!("chetor-xray-lifecycle-{}", std::process::id()));
        fs::create_dir_all(root.join("config")).unwrap();
        fs::write(root.join("config/xray.json"), r#"{"inbounds":[{"tag":"vless-tor"}],"outbounds":[{"tag":"tor-1","protocol":"socks"},{"tag":"blocked","protocol":"blackhole"}],"routing":{"balancers":[{"tag":"tor-pool","selector":["tor-"]}],"rules":[{"type":"field","inboundTag":["vless-tor"],"balancerTag":"tor-pool"}]}}"#).unwrap();
        let script = root.join("mock-xray");
        fs::write(
            &script,
            "#!/bin/sh\nif [ \"$2\" = \"-test\" ]; then exit 0; fi\nsleep 30\n",
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
        }
        let config = root.join("data/default-workers/xray.json");
        let process = Mutex::new(None);
        sync_xray_config(
            &root.join("config/xray.json"),
            &config,
            &process,
            &[("direct".into(), 20000)],
            &script,
            &AtomicBool::new(false),
        );
        let first_pid = process.lock().unwrap().as_mut().unwrap().id();
        sync_xray_config(
            &root.join("config/xray.json"),
            &config,
            &process,
            &[("direct".into(), 20000)],
            &script,
            &AtomicBool::new(false),
        );
        assert_eq!(process.lock().unwrap().as_mut().unwrap().id(), first_pid);
        sync_xray_config(
            &root.join("config/xray.json"),
            &config,
            &process,
            &[("obfs4".into(), 20001)],
            &script,
            &AtomicBool::new(false),
        );
        assert_ne!(process.lock().unwrap().as_mut().unwrap().id(), first_pid);
        let changed = fs::read_to_string(&config).unwrap();
        assert!(changed.contains("tor-default-obfs4"));
        assert!(!changed.contains("tor-default-direct"));
        sync_xray_config(
            &root.join("config/xray.json"),
            &config,
            &process,
            &[],
            &script,
            &AtomicBool::new(false),
        );
        let closed = fs::read_to_string(&config).unwrap();
        assert!(closed.contains("\"outboundTag\":\"blocked\""));
        if let Some(mut child) = process.lock().unwrap().take() {
            child.kill().unwrap();
            child.wait().unwrap();
        }
        assert!(process.lock().unwrap().is_none());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn autonomous_monitor_reconciles_xray_on_start_and_worker_health_changes() {
        let root = std::env::temp_dir().join(format!("chetor-monitor-xray-{}", std::process::id()));
        fs::create_dir_all(root.join("config")).unwrap();
        fs::write(
            root.join("config/xray.json"),
            r#"{"inbounds":[{"tag":"test"},{"tag":"lan-tor"},{"tag":"vless-tor"}],"outbounds":[{"tag":"tor-1","protocol":"socks","settings":{"servers":[{"address":"127.0.0.1","port":19060}]}},{"tag":"tor-2","protocol":"socks","settings":{"servers":[{"address":"127.0.0.1","port":19061}]}},{"tag":"blocked","protocol":"blackhole"}],"routing":{"balancers":[{"tag":"tor-pool","selector":["tor-"]}],"rules":[{"inboundTag":["test"],"balancerTag":"tor-pool"},{"inboundTag":["lan-tor","vless-tor"],"balancerTag":"tor-pool"}]}}"#,
        )
        .unwrap();
        let script = root.join("mock-xray");
        fs::write(
            &script,
            format!("#!/bin/sh\nif [ \"$2\" = \"-test\" ]; then exit 0; fi\nsleep 30\n"),
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
        }

        let mut manager =
            DefaultWorkerManager::with_executable(&root, &Settings::default(), "mock");
        manager.xray_executable = script;
        manager.health.lock().unwrap()[0].state = WorkerState::Bootstrapped;
        manager.connectivity.lock().unwrap()[0] = ConnectivityHealth {
            state: ConnectivityState::Connected,
            latency_ms: Some(321),
            last_success: Some(epoch()),
            consecutive_failures: 0,
        };
        manager.rankings.lock().unwrap()[0].record(Measurement {
            success: true,
            latency_ms: Some(321),
        });

        let process = Mutex::new(None);
        let config = root.join("data/default-workers/xray.json");
        manager.monitor_once_with(|| sync_default_xray(&manager, &process, &config));
        assert!(process.lock().unwrap().is_some());
        let routed = fs::read_to_string(&config).unwrap();
        assert!(routed.contains("tor-default-direct"));
        assert!(routed.contains("\"port\":20000"));
        assert!(!routed.contains("\"port\":19060"));

        manager.health.lock().unwrap()[0].state = WorkerState::Failed("fixture failure".into());
        manager.connectivity.lock().unwrap()[0].state = ConnectivityState::ConnectionFailure;
        manager.monitor_once_with(|| sync_default_xray(&manager, &process, &config));
        let closed = fs::read_to_string(&config).unwrap();
        assert!(closed.contains("\"outboundTag\":\"blocked\""));
        assert!(!closed.contains("tor-default-direct"));
        assert!(process.lock().unwrap().is_some());

        if let Some(child) = process.lock().unwrap().take() {
            terminate_owned(child).unwrap();
        }
        drop(manager);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn failed_xray_validation_stops_old_route_and_fails_closed() {
        let root = std::env::temp_dir().join(format!("chetor-xray-invalid-{}", std::process::id()));
        fs::create_dir_all(root.join("config")).unwrap();
        fs::write(root.join("config/xray.json"), r#"{"inbounds":[],"outbounds":[{"tag":"blocked"}],"routing":{"balancers":[{"tag":"tor-pool","selector":[]}],"rules":[{"balancerTag":"tor-pool"}]}}"#).unwrap();
        let script = root.join("invalid-xray");
        fs::write(&script, "#!/bin/sh\nexit 1\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
        }
        let config = root.join("data/default-workers/xray.json");
        let process = Mutex::new(None);
        sync_xray_config(
            &root.join("config/xray.json"),
            &config,
            &process,
            &[("direct".into(), 20000)],
            &script,
            &AtomicBool::new(false),
        );
        assert!(process.lock().unwrap().is_none());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn changed_route_stops_old_xray_when_validation_fails() {
        let root =
            std::env::temp_dir().join(format!("chetor-xray-reload-fail-{}", std::process::id()));
        fs::create_dir_all(root.join("config")).unwrap();
        fs::write(root.join("config/xray.json"), r#"{"inbounds":[{"tag":"vless-tor"}],"outbounds":[{"tag":"blocked"}],"routing":{"balancers":[{"tag":"tor-pool","selector":[]}],"rules":[{"inboundTag":["vless-tor"],"balancerTag":"tor-pool"}]}}"#).unwrap();
        let marker = root.join("reject");
        let script = root.join("mock-xray");
        fs::write(&script, format!("#!/bin/sh\nif [ \"$2\" = \"-test\" ] && [ -f '{}' ]; then exit 1; fi\nif [ \"$2\" != \"-test\" ]; then exec sleep 30; fi\nexit 0\n", marker.display())).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
        }
        let config = root.join("data/default-workers/xray.json");
        let process = Mutex::new(None);
        let source = root.join("config/xray.json");
        sync_xray_config(
            &source,
            &config,
            &process,
            &[("direct".into(), 20000)],
            &script,
            &AtomicBool::new(false),
        );
        assert!(process.lock().unwrap().is_some());
        fs::write(marker, "reject").unwrap();
        sync_xray_config(
            &source,
            &config,
            &process,
            &[("obfs4".into(), 20001)],
            &script,
            &AtomicBool::new(false),
        );
        assert!(process.lock().unwrap().is_none());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn xray_validation_timeout_is_bounded_and_reaps_process() {
        let root = std::env::temp_dir().join(format!(
            "chetor-xray-validation-timeout-{}",
            std::process::id()
        ));
        fs::create_dir_all(&root).unwrap();
        let script = root.join("slow-xray");
        fs::write(
            &script,
            "#!/bin/sh\nif [ \"$2\" = \"-test\" ]; then exec sleep 30; fi\nexec sleep 30\n",
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
        }
        let began = std::time::Instant::now();
        assert!(!validate_xray_bounded(
            &script,
            &root.join("config.json"),
            Duration::from_millis(100),
            &AtomicBool::new(false)
        ));
        assert!(began.elapsed() < Duration::from_secs(2));
        let _ = fs::remove_dir_all(root);
    }

    #[cfg(unix)]
    #[test]
    fn owned_process_group_cleanup_terminates_descendant() {
        let root = std::env::temp_dir().join(format!("chetor-descendant-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let pid_file = root.join("descendant.pid");
        let mut command = Command::new("/bin/sh");
        command
            .arg("-c")
            .arg(format!("sleep 30 & echo $! > {}; wait", pid_file.display()));
        let child = spawn_owned(&mut command).unwrap();
        let began = std::time::Instant::now();
        let pid = loop {
            if let Ok(pid) = fs::read_to_string(&pid_file) {
                if let Ok(pid) = pid.trim().parse::<i32>() {
                    break pid;
                }
            }
            assert!(began.elapsed() < Duration::from_secs(1));
            thread::sleep(Duration::from_millis(10));
        };
        terminate_owned(child).unwrap();
        unsafe extern "C" {
            fn kill(pid: i32, signal: i32) -> i32;
        }
        let mut running = false;
        for _ in 0..20 {
            let result = unsafe { kill(pid, 0) };
            if result == 0 {
                thread::sleep(Duration::from_millis(10));
            } else {
                running = false;
                break;
            }
            running = true;
        }
        assert!(
            !running,
            "descendant process {pid} still exists after group cleanup"
        );
        assert!(began.elapsed() < Duration::from_secs(2));
        let _ = fs::remove_dir_all(root);
    }

    #[cfg(unix)]
    #[test]
    fn shutdown_flag_cancels_inflight_proxy_probe_quickly() {
        let root = std::env::temp_dir().join(format!("chetor-cancel-probe-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let script = root.join("slow-curl");
        fs::write(&script, "#!/bin/sh\nexec sleep 30\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
        }
        let stopping = Arc::new(AtomicBool::new(false));
        let signal = Arc::clone(&stopping);
        let began = std::time::Instant::now();
        let result = thread::scope(|scope| {
            scope.spawn(move || {
                thread::sleep(Duration::from_millis(100));
                signal.store(true, Ordering::SeqCst);
            });
            probe_socks(
                &script,
                20000,
                "https://invalid.example/",
                Duration::from_secs(2),
                Duration::from_secs(8),
                &stopping,
            )
        });
        assert_eq!(result, Err(ConnectivityState::ConnectionFailure));
        assert!(began.elapsed() < Duration::from_secs(2));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn direct_config_disables_bridges_and_uses_dedicated_values() {
        let worker = &definitions("root")[0];
        let config = build_config(worker).unwrap();
        let expected_data = std::env::current_dir()
            .unwrap()
            .join("root/data/default-workers/direct");
        assert!(config.contains("UseBridges 0\n"));
        assert!(config.contains("DNSPort 127.0.0.1:23000\n"));
        assert!(config.contains("SocksPort 127.0.0.1:20000\n"));
        assert!(config.contains("ControlPort 127.0.0.1:20100\n"));
        assert!(config.contains(&format!("DataDirectory {}\n", expected_data.display())));
        assert!(config.contains(&format!(
            "CookieAuthFile {}/control_auth_cookie\n",
            expected_data.display()
        )));
        assert!(config.contains(&format!(
            "Log notice file {}/tor.log\n",
            expected_data.display()
        )));
        assert!(!config.contains("ClientTransportPlugin"));
    }

    #[test]
    fn absolute_base_directory_paths_remain_absolute() {
        let root = std::env::temp_dir().join("chetor-default-worker-absolute");
        let worker = &definitions(&root)[0];
        let config = build_config(worker).unwrap();
        let data = root.join("data/default-workers/direct");
        assert!(config.contains(&format!("DataDirectory {}\n", data.display())));
        assert!(config.contains(&format!(
            "CookieAuthFile {}/control_auth_cookie\n",
            data.display()
        )));
        assert!(config.contains(&format!("Log notice file {}/tor.log\n", data.display())));
    }

    #[test]
    fn all_supported_configs_use_cookie_sibling_of_native_state_file() {
        let root =
            std::env::temp_dir().join(format!("chetor-cookie-layout-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let workers = definitions(&root);
        for worker in workers
            .iter()
            .filter(|w| w.mode != ConnectionMode::SnowflakeAmp)
        {
            let config = build_config(worker).unwrap();
            let data = worker.data_directory.canonicalize().unwrap_or_else(|_| {
                if worker.data_directory.is_absolute() {
                    worker.data_directory.clone()
                } else {
                    std::env::current_dir()
                        .unwrap()
                        .join(&worker.data_directory)
                }
            });
            assert!(config.contains(&format!(
                "CookieAuthFile {}/control_auth_cookie\n",
                data.display()
            )));
            assert!(!config.contains("/state/control_auth_cookie"));
            assert!(config.contains(&format!("DataDirectory {}\n", data.display())));
            assert!(config.contains(&format!("SocksPort 127.0.0.1:{}\n", worker.socks_port)));
            assert!(config.contains(&format!("ControlPort 127.0.0.1:{}\n", worker.control_port)));
            assert!(config.contains(&format!("DNSPort 127.0.0.1:{}\n", worker.dns_port)));
        }
    }

    #[test]
    fn native_state_file_is_preserved_and_cookie_does_not_use_it() {
        let root = std::env::temp_dir().join(format!("chetor-native-state-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let worker = &definitions(&root)[0];
        fs::create_dir_all(&worker.data_directory).unwrap();
        let native_state = worker.data_directory.join("state");
        fs::write(&native_state, b"native tor state fixture").unwrap();

        let config = build_config(worker).unwrap();
        let auth_cookie = worker.data_directory.join("control_auth_cookie");
        assert!(config.contains(&format!("CookieAuthFile {}\n", auth_cookie.display())));
        assert_eq!(
            fs::read(&native_state).unwrap(),
            b"native tor state fixture"
        );
        assert!(!auth_cookie.exists());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn unconfigured_modes_return_explicit_errors() {
        for worker in &definitions("root")[3..4] {
            let error = build_config(worker).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::Unsupported);
            assert!(error.to_string().contains(worker.mode.id()));
        }
    }

    #[test]
    fn obfs4_config_uses_all_bundled_lines_and_worker_resources() {
        let worker = &definitions("root")[1];
        let config = build_config(worker).unwrap();
        assert!(config.contains("UseBridges 1\n"));
        assert!(config.contains("ClientTransportPlugin obfs4 exec /usr/bin/lyrebird\n"));
        assert_eq!(
            config
                .lines()
                .filter(|line| line.starts_with("Bridge obfs4 "))
                .count(),
            7
        );
        assert!(config.contains("SocksPort 127.0.0.1:20001\n"));
        assert!(config.contains("ControlPort 127.0.0.1:20101\n"));
        assert!(config.contains("DataDirectory ") && config.contains("/obfs4\n"));
        assert_eq!(obfs4_bridges(BUILTIN_CONFIG).unwrap().len(), 7);
        assert!(obfs4_bridges("{\"obfs4\": []}").is_err());
        assert!(obfs4_bridges("{\"obfs4\": [\"obfs4 invalid\"]}").is_err());
    }

    #[test]
    fn snowflake_config_preserves_both_upstream_bridge_lines() {
        let worker = &definitions("root")[2];
        let config = build_config(worker).unwrap();
        assert!(config.contains("UseBridges 1\n"));
        assert!(config.contains("ClientTransportPlugin snowflake exec /usr/bin/lyrebird\n"));
        assert_eq!(
            config
                .lines()
                .filter(|line| line.starts_with("Bridge snowflake "))
                .count(),
            2
        );
        assert!(config.contains("SocksPort 127.0.0.1:20002\n"));
        assert!(config.contains("ControlPort 127.0.0.1:20102\n"));
        for field in ["fingerprint=", "url=", "fronts=", "ice=", "utls-imitate="] {
            assert!(config
                .lines()
                .filter(|line| line.starts_with("Bridge snowflake "))
                .all(|line| line.contains(field)));
        }
        assert_eq!(snowflake_bridges(BUILTIN_CONFIG).unwrap().len(), 2);
        assert!(snowflake_bridges("{\"snowflake\": []}").is_err());
        assert!(snowflake_bridges("{\"snowflake\": [\"snowflake malformed\"]}").is_err());
    }

    #[test]
    fn meek_config_uses_only_meek_key_and_preserves_parameters() {
        let worker = &definitions("root")[4];
        let config = build_config(worker).unwrap();
        assert!(config.contains("UseBridges 1\n"));
        assert!(config.contains("ClientTransportPlugin meek_lite exec /usr/bin/lyrebird\n"));
        let bridge_lines = config
            .lines()
            .filter(|line| line.starts_with("Bridge "))
            .collect::<Vec<_>>();
        assert_eq!(bridge_lines.len(), 1);
        assert!(bridge_lines[0].contains("meek_lite 192.0.2.20:80"));
        assert!(bridge_lines[0].contains("url=https://1603026938.rsc.cdn77.org"));
        assert!(bridge_lines[0].contains("front=www.phpmyadmin.net"));
        assert!(bridge_lines[0].contains("utls=HelloRandomizedALPN"));
        assert!(bridge_lines[0].contains(&meek_bridge(BUILTIN_CONFIG).unwrap()));
        assert!(meek_bridge("{\"meek\": []}").is_err());
        assert!(meek_bridge("{\"meek\": [\"meek_lite invalid\"]}").is_err());
    }

    #[test]
    fn live_power_persists_independently_and_reports_runtime_failure() {
        let root = std::env::temp_dir().join(format!("chetor-live-power-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let mut settings = Settings::default();
        settings.default_worker_direct_enabled = false;
        settings.default_worker_obfs4_enabled = false;
        crate::config::save(&root.join("config/chetor.toml"), &settings).unwrap();
        let manager =
            DefaultWorkerManager::with_executable(&root, &settings, root.join("missing-tor"));
        let notifier = Arc::new(crate::revision::RevisionNotifier::new());
        manager.attach_revision_notifier(Arc::clone(&notifier));
        let before = notifier.revision();
        let error = manager.set_power("direct", true).unwrap_err();
        assert!(error.contains("power preference saved; runtime application failed"));
        let saved = Settings::load(&root.join("config/chetor.toml")).unwrap();
        assert!(saved.default_worker_direct_enabled);
        assert!(!saved.default_worker_obfs4_enabled);
        let snapshots = manager.worker_snapshots();
        assert_eq!(snapshots[0].configured_enabled, Some(true));
        assert!(snapshots[0].effective_enabled);
        assert_eq!(snapshots[0].state, "failed");
        assert!(notifier.revision() > before);
        manager.set_power("direct", false).unwrap();
        assert_eq!(
            manager.health("direct").unwrap().state,
            WorkerState::Disabled
        );
        assert!(
            !Settings::load(&root.join("config/chetor.toml"))
                .unwrap()
                .default_worker_direct_enabled
        );
        assert!(manager.set_power("unknown", true).is_err());
        manager.shutdown().unwrap();
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn live_power_starts_and_stops_workers_independently() {
        let root =
            std::env::temp_dir().join(format!("chetor-live-power-process-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let mut settings = Settings::default();
        settings.default_worker_direct_enabled = false;
        settings.default_worker_obfs4_enabled = false;
        crate::config::save(&root.join("config/chetor.toml"), &settings).unwrap();
        let manager = DefaultWorkerManager::with_executable(&root, &settings, mock_tor(&root));
        manager.set_power("direct", true).unwrap();
        manager.set_power("obfs4", true).unwrap();
        assert!(manager.worker_snapshots()[0].process_handle_present);
        assert!(manager.worker_snapshots()[1].process_handle_present);
        manager.set_power("direct", false).unwrap();
        assert!(!manager.worker_snapshots()[0].process_handle_present);
        assert!(manager.worker_snapshots()[1].process_handle_present);
        assert!(!manager
            .eligible_serving_workers()
            .iter()
            .any(|worker| worker.id == "direct"));
        let saved = Settings::load(&root.join("config/chetor.toml")).unwrap();
        assert!(!saved.default_worker_direct_enabled);
        assert!(saved.default_worker_obfs4_enabled);
        manager.shutdown().unwrap();
        let _ = fs::remove_dir_all(root);
    }

    fn mock_tor(root: &PathBuf) -> PathBuf {
        let path = root.join("mock-tor");
        fs::create_dir_all(root).unwrap();
        fs::write(&path, "#!/bin/sh\nsleep 30\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        }
        path
    }

    #[test]
    fn control_response_tracks_bootstrap_and_rejects_control_errors() {
        assert_eq!(
            parse_control_response(
                "250-status/bootstrap-phase=NOTICE BOOTSTRAP PROGRESS=42 TAG=conn\r\n250 OK\r\n"
            )
            .unwrap(),
            Some(42)
        );
        assert_eq!(
            parse_control_response(
                "250-status/bootstrap-phase=NOTICE BOOTSTRAP PROGRESS=100 TAG=done\r\n250 OK\r\n"
            )
            .unwrap(),
            Some(100)
        );
        assert_eq!(
            parse_control_response("515 Authentication failed\r\n").unwrap_err(),
            "control authentication failed"
        );
        assert_eq!(
            parse_control_response("500 bad command\r\n").unwrap_err(),
            "control response invalid"
        );
    }

    #[test]
    fn network_outage_freezes_default_rankings_and_staggers_restart_recovery() {
        let root =
            std::env::temp_dir().join(format!("chetor-default-outage-{}", std::process::id()));
        let mut manager =
            DefaultWorkerManager::with_executable(&root, &Settings::default(), mock_tor(&root));
        let curl = root.join("curl-success");
        fs::write(&curl, "#!/bin/sh\nexit 0\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&curl, fs::Permissions::from_mode(0o700)).unwrap();
        }
        manager.curl = curl;
        manager.health.lock().unwrap()[0].state = WorkerState::Bootstrapped;
        manager.health.lock().unwrap()[1].state = WorkerState::Bootstrapped;
        manager.rankings.lock().unwrap()[0].record(Measurement {
            success: true,
            latency_ms: Some(700),
        });
        manager.connectivity.lock().unwrap()[0] = ConnectivityHealth {
            state: ConnectivityState::Connected,
            latency_ms: Some(700),
            last_success: Some(1),
            consecutive_failures: 0,
        };

        for tick in 1..=network_health::FAILURE_THRESHOLD {
            manager.observe_network_round(
                network_health::ProbeRound {
                    succeeded: 0,
                    failed: 2,
                },
                100 + u64::from(tick),
            );
        }
        assert_eq!(
            manager.network_health.lock().unwrap().state,
            NetworkHealthState::Unavailable
        );
        assert_eq!(
            manager.connectivity("direct").unwrap().state,
            ConnectivityState::Connected
        );
        manager.measure_worker(0);
        assert_eq!(manager.ranking("direct").unwrap().history.len(), 2);
        manager.request_restart(1, "bootstrap failure".into());
        assert!(manager
            .pending_restarts
            .lock()
            .unwrap()
            .iter()
            .all(Option::is_none));

        manager.request_restart(0, "unexpected process exit".into());
        manager.request_restart(1, "unexpected process exit".into());
        let now = Instant::now();
        assert_eq!(manager.process_pending_restart_at(now), Some(0));
        assert_eq!(
            manager.process_pending_restart_at(now + Duration::from_secs(4)),
            None
        );
        assert_eq!(
            manager.process_pending_restart_at(now + Duration::from_secs(5)),
            Some(1)
        );
        assert!(manager.children.lock().unwrap()[0].is_some());
        assert!(manager.children.lock().unwrap()[1].is_some());

        for tick in 1..=network_health::RECOVERY_THRESHOLD {
            manager.observe_network_round(
                network_health::ProbeRound {
                    succeeded: 2,
                    failed: 0,
                },
                200 + u64::from(tick),
            );
        }
        assert_eq!(
            manager.network_health.lock().unwrap().state,
            NetworkHealthState::Available
        );
        manager.health.lock().unwrap()[0].state = WorkerState::Bootstrapped;
        manager.measure_worker(0);
        assert_eq!(manager.ranking("direct").unwrap().history.len(), 3);
        manager.shutdown().unwrap();
        assert!(manager.children.lock().unwrap().iter().all(Option::is_none));
        drop(manager);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn connectivity_measurement_spanning_health_generation_is_discarded() {
        use std::sync::atomic::AtomicUsize;
        let root = std::env::temp_dir().join(format!(
            "chetor-default-stale-measurement-{}",
            std::process::id()
        ));
        let mut available = NetworkHealthTracker::default();
        for tick in 1..=network_health::RECOVERY_THRESHOLD {
            available.observe(
                network_health::ProbeRound {
                    succeeded: 2,
                    failed: 0,
                },
                u64::from(tick),
            );
        }
        let mut unavailable = available.clone();
        for tick in 1..=network_health::FAILURE_THRESHOLD {
            unavailable.observe(
                network_health::ProbeRound {
                    succeeded: 0,
                    failed: 2,
                },
                100 + u64::from(tick),
            );
        }
        let calls = Arc::new(AtomicUsize::new(0));
        let source_calls = Arc::clone(&calls);
        let available_snapshot = available.clone();
        let unavailable_snapshot = unavailable.clone();
        let source: NetworkHealthSource = Arc::new(move || {
            if source_calls.fetch_add(1, Ordering::SeqCst) == 0 {
                available_snapshot.clone()
            } else {
                unavailable_snapshot.clone()
            }
        });
        let mut manager = DefaultWorkerManager::with_executable_and_network_health_source(
            &root,
            &Settings::default(),
            mock_tor(&root),
            Some(source),
        );
        let curl = root.join("curl-success");
        fs::write(&curl, "#!/bin/sh\nexit 0\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&curl, fs::Permissions::from_mode(0o700)).unwrap();
        }
        manager.curl = curl;
        manager.health.lock().unwrap()[0].state = WorkerState::Bootstrapped;
        manager.rankings.lock().unwrap()[0].record(Measurement {
            success: true,
            latency_ms: Some(500),
        });
        manager.measure_worker(0);
        assert_eq!(manager.ranking("direct").unwrap().history.len(), 2);
        assert_eq!(
            manager.connectivity("direct").unwrap().state,
            ConnectivityState::Connected
        );
        assert_eq!(
            manager.network_health.lock().unwrap().generation,
            unavailable.generation
        );
        let _ = manager.shutdown();
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn restart_policy_threshold_cooldown_and_backoff_are_bounded() {
        let start = Instant::now();
        let mut state = RestartHealth {
            last_restart: Some(start),
            ..RestartHealth::default()
        };
        assert!(!restart_due(
            &state,
            start + Duration::from_secs(59),
            Duration::from_secs(60)
        ));
        assert!(restart_due(
            &state,
            start + Duration::from_secs(60),
            Duration::from_secs(60)
        ));
        state.failures = 3;
        assert!(!restart_due(
            &state,
            start + Duration::from_secs(7),
            Duration::from_secs(1)
        ));
        assert!(restart_due(
            &state,
            start + Duration::from_secs(8),
            Duration::from_secs(1)
        ));
        state.failures = 20;
        assert!(restart_due(
            &state,
            start + Duration::from_secs(1000),
            Duration::from_secs(60)
        ));
    }

    #[test]
    fn socks_probe_uses_proxy_dns_disables_bypass_and_classifies_results() {
        let root = std::env::temp_dir().join(format!("chetor-curl-fixture-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let args = root.join("args");
        let curl = root.join("curl-ok");
        fs::write(
            &curl,
            format!(
                "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\nexit 0\n",
                args.display()
            ),
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&curl, fs::Permissions::from_mode(0o700)).unwrap();
        }
        let latency = probe_socks(
            &curl,
            20000,
            "https://fixture.invalid/health",
            Duration::from_secs(2),
            Duration::from_secs(8),
            &AtomicBool::new(false),
        )
        .unwrap();
        assert!(latency < 1000);
        let sent = fs::read_to_string(&args).unwrap();
        assert!(sent.contains("socks5h://127.0.0.1:20000"));
        assert!(sent.contains("--noproxy\n\n"));
        assert!(sent.contains("--connect-timeout\n2\n--max-time\n8"));
        for (name, code, expected) in [
            ("curl-timeout", 28, ConnectivityState::Timeout),
            ("curl-fail", 7, ConnectivityState::ConnectionFailure),
        ] {
            let executable = root.join(name);
            fs::write(&executable, format!("#!/bin/sh\nexit {code}\n")).unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&executable, fs::Permissions::from_mode(0o700)).unwrap();
            }
            assert_eq!(
                probe_socks(
                    &executable,
                    20000,
                    "https://fixture.invalid/health",
                    Duration::from_secs(2),
                    Duration::from_secs(8),
                    &AtomicBool::new(false)
                )
                .unwrap_err(),
                expected
            );
        }
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn connectivity_state_invalidates_and_disabled_or_unbootstrapped_workers_skip_probes() {
        let root =
            std::env::temp_dir().join(format!("chetor-connectivity-state-{}", std::process::id()));
        let mut settings = Settings::default();
        settings.default_worker_direct_enabled = false;
        let manager = DefaultWorkerManager::with_executable(&root, &settings, mock_tor(&root));
        manager.health.lock().unwrap()[0].state = WorkerState::Bootstrapped;
        manager.measure_worker(0);
        assert_eq!(
            manager.connectivity("direct").unwrap().state,
            ConnectivityState::Untested
        );
        manager.invalidate_connectivity(0);
        assert_eq!(manager.connectivity("direct").unwrap().latency_ms, None);
        assert_eq!(manager.connectivity("direct").unwrap().last_success, None);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn monitor_marks_start_control_failure_and_unexpected_exit() {
        let root =
            std::env::temp_dir().join(format!("chetor-default-monitor-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let script = root.join("mock-exit");
        fs::write(&script, "#!/bin/sh\nexit 1\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
        }
        let manager = DefaultWorkerManager::with_executable(&root, &Settings::default(), &script);
        manager.start("direct").unwrap();
        assert_eq!(
            manager.health("direct").unwrap().state,
            WorkerState::Starting
        );
        std::thread::sleep(Duration::from_millis(30));
        manager.monitor_once();
        let exited = manager.health("direct").unwrap();
        assert!(matches!(exited.state, WorkerState::Starting));
        assert_eq!(
            manager.restart_health("direct").unwrap().reason.as_deref(),
            Some("unexpected process exit")
        );
        manager.shutdown().unwrap();
        drop(manager);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn lifecycle_start_duplicate_stop_restart_disabled_unavailable_and_shutdown() {
        let root = std::env::temp_dir().join(format!("chetor-default-life-{}", std::process::id()));
        let settings = Settings::default();
        let manager = DefaultWorkerManager::with_executable(&root, &settings, mock_tor(&root));
        manager.start("direct").unwrap();
        manager.start("direct").unwrap();
        assert_eq!(manager.state("direct"), Some(WorkerState::Starting));
        manager.restart("direct").unwrap();
        assert_eq!(manager.state("direct"), Some(WorkerState::Starting));
        manager.stop("direct").unwrap();
        assert_eq!(manager.state("direct"), Some(WorkerState::Stopped));
        manager.start("obfs4").unwrap();
        assert_eq!(manager.state("obfs4"), Some(WorkerState::Starting));
        let torrc = fs::read_to_string(root.join("data/default-workers/obfs4/torrc")).unwrap();
        assert_eq!(
            torrc
                .lines()
                .filter(|line| line.starts_with("Bridge obfs4 "))
                .count(),
            7
        );
        manager.stop("obfs4").unwrap();
        manager.start("snowflake").unwrap();
        assert_eq!(manager.state("snowflake"), Some(WorkerState::Starting));
        let snowflake_torrc =
            fs::read_to_string(root.join("data/default-workers/snowflake/torrc")).unwrap();
        assert_eq!(
            snowflake_torrc
                .lines()
                .filter(|line| line.starts_with("Bridge snowflake "))
                .count(),
            2
        );
        manager.stop("snowflake").unwrap();
        manager.start("meek").unwrap();
        assert_eq!(manager.state("meek"), Some(WorkerState::Starting));
        let meek_torrc = fs::read_to_string(root.join("data/default-workers/meek/torrc")).unwrap();
        assert_eq!(
            meek_torrc
                .lines()
                .filter(|line| line.starts_with("Bridge "))
                .count(),
            1
        );
        manager.stop("meek").unwrap();
        manager.shutdown().unwrap();
        drop(manager);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn disabled_start_and_failed_launch_do_not_affect_other_workers() {
        let root =
            std::env::temp_dir().join(format!("chetor-default-failure-{}", std::process::id()));
        let mut settings = Settings::default();
        settings.default_worker_direct_enabled = false;
        let manager =
            DefaultWorkerManager::with_executable(&root, &settings, root.join("missing-tor"));
        assert_eq!(
            manager.start("direct").unwrap_err().kind(),
            io::ErrorKind::PermissionDenied
        );
        assert_eq!(manager.state("direct"), Some(WorkerState::Disabled));
        let mut enabled = Settings::default();
        enabled.default_worker_direct_enabled = true;
        let isolated =
            DefaultWorkerManager::with_executable(&root, &enabled, root.join("missing-tor"));
        assert!(isolated.start("direct").is_err());
        assert!(matches!(
            isolated.state("direct"),
            Some(WorkerState::Failed(_))
        ));
        assert!(matches!(
            isolated.state("snowflake-amp"),
            Some(WorkerState::Unavailable(_))
        ));
        let mut obfs_disabled = Settings::default();
        obfs_disabled.default_worker_obfs4_enabled = false;
        let disabled_obfs =
            DefaultWorkerManager::with_executable(&root, &obfs_disabled, mock_tor(&root));
        assert_eq!(
            disabled_obfs.start("obfs4").unwrap_err().kind(),
            io::ErrorKind::PermissionDenied
        );
        assert_eq!(disabled_obfs.state("obfs4"), Some(WorkerState::Disabled));
        let mut snowflake_disabled = Settings::default();
        snowflake_disabled.default_worker_snowflake_enabled = false;
        let disabled_snowflake =
            DefaultWorkerManager::with_executable(&root, &snowflake_disabled, mock_tor(&root));
        assert_eq!(
            disabled_snowflake.start("snowflake").unwrap_err().kind(),
            io::ErrorKind::PermissionDenied
        );
        assert_eq!(
            disabled_snowflake.state("snowflake"),
            Some(WorkerState::Disabled)
        );
        assert!(matches!(
            disabled_snowflake.state("snowflake-amp"),
            Some(WorkerState::Unavailable(_))
        ));
        let mut meek_disabled = Settings::default();
        meek_disabled.default_worker_meek_enabled = false;
        let disabled_meek =
            DefaultWorkerManager::with_executable(&root, &meek_disabled, mock_tor(&root));
        assert_eq!(
            disabled_meek.start("meek").unwrap_err().kind(),
            io::ErrorKind::PermissionDenied
        );
        assert_eq!(disabled_meek.state("meek"), Some(WorkerState::Disabled));
        drop(manager);
        drop(isolated);
        drop(disabled_obfs);
        drop(disabled_snowflake);
        drop(disabled_meek);
        let _ = fs::remove_dir_all(root);
    }
}
