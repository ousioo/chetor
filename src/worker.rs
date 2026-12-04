use crate::bridge::Bridge;
use crate::destination_compatibility::{
    classify_http_status, DestinationOutcome, DestinationResult,
};
use std::{
    fs, io,
    net::{TcpStream, ToSocketAddrs},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

#[derive(Clone, Debug)]
pub struct Worker {
    pub id: usize,
    pub port: u16,
    pub dns_port: Option<u16>,
    pub adapter_port: Option<u16>,
    pub is_tester: bool,
    pub bridge_id: Option<String>,
    pub bridge_type: Option<String>,
    pub status: String,
    pub bootstrap: u8,
    pub last_progress_epoch: u64,
    pub bootstrap_started_epoch: u64,
    pub latency_ms: Option<u64>,
    pub failures: u32,
    pub last_check: u64,
    pub rotations: u64,
    pub last_rotation_epoch: u64,
    pub stage: String,
    pub reliability_state: String,
    pub slow_checks: u8,
    pub recovery_checks: u8,
    pub connection_failures: u32,
    pub bootstrap_failure_recorded: bool,
    pub rotation_reason: Option<String>,
}
impl Worker {
    #[cfg(test)]
    pub fn new(id: usize) -> Self {
        Self::new_with_role(id, false)
    }
    pub fn new_with_role(id: usize, is_tester: bool) -> Self {
        Self {
            id,
            port: 19059 + id as u16,
            dns_port: (!is_tester && (1..=10).contains(&id))
                .then_some(crate::serving::CUSTOM_DNS_PORT_BASE + id as u16 - 1),
            adapter_port: (!is_tester && (1..=10).contains(&id))
                .then_some(crate::serving::CUSTOM_ADAPTER_PORT_BASE + id as u16 - 1),
            is_tester,
            bridge_id: None,
            bridge_type: None,
            status: if is_tester { "tester idle" } else { "starting" }.into(),
            bootstrap: 0,
            last_progress_epoch: 0,
            bootstrap_started_epoch: 0,
            latency_ms: None,
            failures: 0,
            last_check: 0,
            rotations: 0,
            last_rotation_epoch: 0,
            stage: if is_tester { "idle" } else { "" }.into(),
            reliability_state: if is_tester {
                "tester-idle"
            } else {
                "bootstrapping"
            }
            .into(),
            slow_checks: 0,
            recovery_checks: 0,
            connection_failures: 0,
            bootstrap_failure_recorded: false,
            rotation_reason: None,
        }
    }
}

#[cfg(test)]
pub fn write_config(
    root: &Path,
    id: usize,
    port: u16,
    control: u16,
    bridge: &Bridge,
) -> io::Result<PathBuf> {
    write_config_with_dns_port(root, id, port, control, None, bridge)
}

pub fn write_config_with_dns_port(
    root: &Path,
    id: usize,
    port: u16,
    control: u16,
    dns_port: Option<u16>,
    bridge: &Bridge,
) -> io::Result<PathBuf> {
    let dir = root.join(format!("data/instances/tor{id}"));
    fs::create_dir_all(&dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))?;
    }
    let state = dir.join("state");
    fs::create_dir_all(&state)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&state, fs::Permissions::from_mode(0o700))?;
    }
    let dns_port_line = dns_port.map_or_else(String::new, |p| format!("DNSPort 127.0.0.1:{p}\n"));
    let config = format!("ClientOnly 1\nUseBridges 1\nSocksPort 127.0.0.1:{port}\nControlPort 127.0.0.1:{control}\n{dns_port_line}CookieAuthentication 1\nCookieAuthFile {}/control_auth_cookie\nDataDirectory {}\nClientTransportPlugin obfs4,webtunnel exec /usr/bin/lyrebird\nLog notice file {}/tor.log\n{}\n", state.display(), state.display(), dir.display(), bridge.line);
    let path = dir.join("torrc");
    fs::write(&path, config)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maximum_worker_configs_have_unique_private_state_control_cookie_and_logs() {
        let root = std::env::temp_dir().join(format!("chetor-tor-config-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let bridge = Bridge::parse("obfs4 relay.example:443 cert=fixture iat-mode=0").unwrap();
        let mut controls = Vec::new();
        let mut cookies = Vec::new();
        let mut logs = Vec::new();
        for id in 1..=15 {
            let path =
                write_config(&root, id, 19059 + id as u16, 19159 + id as u16, &bridge).unwrap();
            let config = fs::read_to_string(&path).unwrap();
            assert!(config.contains(&format!("SocksPort 127.0.0.1:{}", 19059 + id as u16)));
            assert!(config.contains(&format!("ControlPort 127.0.0.1:{}", 19159 + id as u16)));
            assert!((19060..=19074).contains(&(19059 + id as u16)));
            assert!((19160..=19174).contains(&(19159 + id as u16)));
            assert!(config.contains(&format!(
                "CookieAuthFile {}/data/instances/tor{id}/state/control_auth_cookie",
                root.display()
            )));
            assert!(config.contains(&format!(
                "Log notice file {}/data/instances/tor{id}/tor.log",
                root.display()
            )));
            controls.push(19159 + id as u16);
            cookies.push(root.join(format!("data/instances/tor{id}/state/control_auth_cookie")));
            logs.push(root.join(format!("data/instances/tor{id}/tor.log")));
        }
        controls.sort_unstable();
        cookies.sort();
        logs.sort();
        controls.dedup();
        cookies.dedup();
        logs.dedup();
        assert_eq!(controls.len(), 15);
        assert_eq!(cookies.len(), 15);
        assert_eq!(logs.len(), 15);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn dns_port_is_present_only_for_serving_worker_configurations() {
        let root = std::env::temp_dir().join(format!("chetor-dns-port-{}", std::process::id()));
        let bridge = Bridge::parse("obfs4 relay.example:443 cert=fixture iat-mode=0").unwrap();
        let serving =
            write_config_with_dns_port(&root, 1, 19060, 19160, Some(23005), &bridge).unwrap();
        let tester = write_config(&root, 11, 19070, 19170, &bridge).unwrap();
        assert!(fs::read_to_string(serving)
            .unwrap()
            .contains("DNSPort 127.0.0.1:23005"));
        assert!(!fs::read_to_string(tester).unwrap().contains("DNSPort"));
        let _ = fs::remove_dir_all(root);
    }
}
pub fn spawn_with_executable(
    root: &Path,
    id: usize,
    port: u16,
    bridge: &Bridge,
    executable: &Path,
) -> io::Result<Child> {
    spawn_with_dns_port(root, id, port, bridge, executable, None)
}

pub fn spawn_serving_with_executable(
    root: &Path,
    id: usize,
    port: u16,
    dns_port: u16,
    bridge: &Bridge,
    executable: &Path,
) -> io::Result<Child> {
    spawn_with_dns_port(root, id, port, bridge, executable, Some(dns_port))
}

fn spawn_with_dns_port(
    root: &Path,
    id: usize,
    port: u16,
    bridge: &Bridge,
    executable: &Path,
    dns_port: Option<u16>,
) -> io::Result<Child> {
    let control = 19160 + (id - 1) as u16;
    let cfg = write_config_with_dns_port(root, id, port, control, dns_port, bridge)?;
    let mut command = Command::new(executable);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    command
        .arg("-f")
        .arg(cfg)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
}

pub fn terminate_child(mut child: Child) -> io::Result<()> {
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
        let deadline = Instant::now() + Duration::from_millis(150);
        while Instant::now() < deadline {
            if child.try_wait()?.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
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
        child.kill()?;
        child.wait().map(|_| ())
    }
}
#[derive(Clone, Debug, Default)]
pub struct ProbeSummary {
    pub latency_samples_ms: Vec<u64>,
    pub failures: u32,
    pub http_forbidden_responses: u32,
}
impl ProbeSummary {
    pub fn connected(&self, required: usize) -> bool {
        self.latency_samples_ms.len() >= required
    }
    pub fn representative_latency_ms(&self) -> Option<u64> {
        if self.latency_samples_ms.is_empty() {
            return None;
        }
        let mut values = self.latency_samples_ms.clone();
        values.sort_unstable();
        Some(values[values.len() / 2])
    }
}
pub fn probe_many_cancellable(
    curl: &Path,
    port: u16,
    count: usize,
    timeout: Duration,
    stopping: &AtomicBool,
) -> ProbeSummary {
    let mut summary = ProbeSummary::default();
    for _ in 0..count {
        if stopping.load(Ordering::Acquire) {
            break;
        }
        let start = Instant::now();
        let seconds = timeout.as_secs().to_string();
        let args = vec![
            "-q".into(),
            "-sS".into(),
            "--connect-timeout".into(),
            seconds.clone(),
            "--max-time".into(),
            seconds,
            "--proxy".into(),
            format!("socks5h://127.0.0.1:{port}"),
            "--noproxy".into(),
            String::new(),
            "--write-out".into(),
            "\\n%{http_code}".into(),
            "https://check.torproject.org/api/ip".into(),
        ];
        if let Some((status, output)) = run_cancellable_command(curl, &args, timeout, stopping) {
            let response = String::from_utf8_lossy(&output);
            let (body, status_code) = split_http_status(&response);
            if status
                && (status_code == Some(403)
                    || status_code.is_some_and(|code| {
                        (100..=599).contains(&code)
                            && (code != 200 || body.contains("\"IsTor\":true"))
                    }))
            {
                summary
                    .latency_samples_ms
                    .push(start.elapsed().as_millis() as u64);
                if status_code == Some(403) {
                    summary.http_forbidden_responses =
                        summary.http_forbidden_responses.saturating_add(1);
                }
            } else {
                summary.failures = summary.failures.saturating_add(1);
            }
        } else {
            summary.failures = summary.failures.saturating_add(1);
        }
    }
    summary
}

pub fn probe_compatibility_destinations(
    curl: &Path,
    port: u16,
    destinations: &[String],
    timeout: Duration,
    stopping: &AtomicBool,
) -> Vec<DestinationResult> {
    destinations
        .iter()
        .map(|url| {
            let start = Instant::now();
            let seconds = timeout.as_secs().to_string();
            let args = vec![
                "-q".into(),
                "-sS".into(),
                "--location".into(),
                "--max-redirs".into(),
                "5".into(),
                "--connect-timeout".into(),
                seconds.clone(),
                "--max-time".into(),
                seconds,
                "--proxy".into(),
                format!("socks5h://127.0.0.1:{port}"),
                "--noproxy".into(),
                String::new(),
                "--output".into(),
                "/dev/null".into(),
                "--write-out".into(),
                "%{http_code}".into(),
                url.clone(),
            ];
            let response = run_cancellable_command(curl, &args, timeout, stopping);
            let (outcome, status_code, latency_ms) = match response {
                Some((true, output)) => {
                    let code = String::from_utf8_lossy(&output).trim().parse::<u16>().ok();
                    (
                        classify_http_status(code),
                        code,
                        Some(start.elapsed().as_millis() as u64),
                    )
                }
                _ => (DestinationOutcome::ConnectionError, None, None),
            };
            DestinationResult {
                url: url.clone(),
                outcome,
                status_code,
                latency_ms,
                observed_at: crate::manager::now(),
            }
        })
        .collect()
}

fn split_http_status(response: &str) -> (&str, Option<u16>) {
    let Some((body, code)) = response.rsplit_once('\n') else {
        return (response, None);
    };
    (body, code.trim().parse().ok())
}

fn run_cancellable_command(
    executable: &Path,
    args: &[String],
    timeout: Duration,
    stopping: &AtomicBool,
) -> Option<(bool, Vec<u8>)> {
    let mut command = Command::new(executable);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let mut child = Some(
        command
            .args(args)
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?,
    );
    let deadline = Instant::now() + timeout;
    let status = loop {
        if stopping.load(Ordering::Acquire) {
            if let Some(child) = child.take() {
                let _ = terminate_child(child);
            }
            return None;
        }
        match child.as_mut()?.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(50));
            }
            _ => {
                if let Some(child) = child.take() {
                    let _ = terminate_child(child);
                }
                return None;
            }
        }
    };
    let output = child.take()?.wait_with_output().ok()?;
    Some((status.success() && output.status.success(), output.stdout))
}

pub fn control_status(root: &Path, id: usize) -> (u8, bool) {
    let port = 19159 + id as u16;
    let cookie = root.join(format!("data/instances/tor{id}/state/control_auth_cookie"));
    let Ok(raw) = fs::read(cookie) else {
        return (0, false);
    };
    let hex = raw.iter().map(|b| format!("{b:02x}")).collect::<String>();
    let addr = format!("127.0.0.1:{port}");
    let Ok(mut s) = addr
        .to_socket_addrs()
        .ok()
        .and_then(|mut a| a.next())
        .map(|a| TcpStream::connect_timeout(&a, Duration::from_millis(300)))
        .unwrap_or_else(|| Err(io::ErrorKind::NotConnected.into()))
    else {
        return (0, false);
    };
    let _ = s.set_read_timeout(Some(Duration::from_secs(1)));
    let _ = s.set_write_timeout(Some(Duration::from_secs(1)));
    use std::io::{Read, Write};
    let _ = write!(s, "AUTHENTICATE {hex}\r\nGETINFO status/bootstrap-phase status/circuit-established\r\nQUIT\r\n");
    let mut b = String::new();
    let _ = s.read_to_string(&mut b);
    let pct = b
        .split("PROGRESS=")
        .nth(1)
        .and_then(|x| x.split_whitespace().next())
        .and_then(|x| x.parse().ok())
        .unwrap_or(0);
    let circuit = b.contains("status/circuit-established=1") || b.contains("circuit-established=1");
    (pct, circuit)
}

#[cfg(test)]
mod reliability_tests {
    use super::*;
    use std::{
        fs,
        os::unix::fs::PermissionsExt,
        sync::{atomic::AtomicBool, Arc},
    };

    #[test]
    fn worker_probe_cancellation_reaps_synthetic_curl_promptly() {
        let root = std::env::temp_dir().join(format!("chetor-cancel-probe-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let curl = root.join("curl");
        fs::write(&curl, "#!/bin/sh\nsleep 30\n").unwrap();
        fs::set_permissions(&curl, fs::Permissions::from_mode(0o700)).unwrap();
        let stopping = Arc::new(AtomicBool::new(false));
        let worker_stop = Arc::clone(&stopping);
        let worker_curl = curl.clone();
        let started = Instant::now();
        let probe = std::thread::spawn(move || {
            probe_many_cancellable(
                &worker_curl,
                20000,
                1,
                Duration::from_secs(90),
                &worker_stop,
            )
        });
        std::thread::sleep(Duration::from_millis(100));
        stopping.store(true, Ordering::Release);
        let result = probe.join().unwrap();
        assert_eq!(result.failures, 1);
        assert!(started.elapsed() < Duration::from_secs(2));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn compatibility_probe_separates_forbidden_http_and_transport_failure() {
        let root =
            std::env::temp_dir().join(format!("chetor-compatibility-curl-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let curl = root.join("curl");
        fs::write(
            &curl,
            "#!/bin/sh\ncase \"$*\" in *forbidden*) printf 403;; *server-error*) printf 503;; *connect-fail*) exit 7;; *) printf 200;; esac\n",
        )
        .unwrap();
        fs::set_permissions(&curl, fs::Permissions::from_mode(0o700)).unwrap();
        let results = probe_compatibility_destinations(
            &curl,
            20000,
            &[
                "https://example.net/ok".into(),
                "https://example.net/forbidden".into(),
                "https://example.net/server-error".into(),
                "https://example.net/connect-fail".into(),
            ],
            Duration::from_secs(2),
            &AtomicBool::new(false),
        );
        assert_eq!(results[0].outcome, DestinationOutcome::Reachable);
        assert_eq!(results[1].outcome, DestinationOutcome::HttpForbidden);
        assert_eq!(results[1].status_code, Some(403));
        assert_eq!(results[2].outcome, DestinationOutcome::HttpError);
        assert_eq!(results[3].outcome, DestinationOutcome::ConnectionError);
        let _ = fs::remove_dir_all(root);
    }
}
