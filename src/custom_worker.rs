use crate::{bridge::Bridge, worker};
use std::{
    io,
    path::{Path, PathBuf},
    process::Child,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
};

/// Owns process handles for configured custom serving and tester slots.
/// Bridge selection, scores, quarantine, and worker status remain in Manager.
pub struct CustomWorkerSupervisor {
    root: PathBuf,
    tor_executable: PathBuf,
    children: Mutex<Vec<Option<Child>>>,
    adapters: Mutex<Vec<Option<crate::dns_adapter::AdapterHandle>>>,
    starts: Mutex<()>,
    slots: usize,
    adapter_timeouts: crate::dns_adapter::AdapterTimeouts,
    stopping: AtomicBool,
    diagnostics: Arc<Mutex<Option<Arc<crate::diagnostics::Diagnostics>>>>,
    revision_observer: Mutex<Option<SupervisorRevisionObserver>>,
}

struct SupervisorRevisionObserver {
    notifier: Arc<crate::revision::RevisionNotifier>,
    last: (Vec<bool>, Vec<bool>),
}
struct NotifySupervisorChanges<'a>(&'a CustomWorkerSupervisor);
impl Drop for NotifySupervisorChanges<'_> {
    fn drop(&mut self) {
        self.0.notify_observable_changes();
    }
}

impl CustomWorkerSupervisor {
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
        let last = self.snapshot_handles();
        *self.revision_observer.lock().unwrap() =
            Some(SupervisorRevisionObserver { notifier, last });
    }

    fn notify_observable_changes(&self) {
        if self.revision_observer.lock().unwrap().is_none() {
            return;
        }
        let current = self.snapshot_handles();
        let notifier = {
            let mut observer = self.revision_observer.lock().unwrap();
            observer.as_mut().and_then(|observer| {
                if observer.last == current {
                    None
                } else {
                    for (i, (&before, &after)) in observer.last.0.iter().zip(&current.0).enumerate()
                    {
                        if before != after {
                            observer.notifier.diagnostics.record(
                                "custom_worker",
                                Some(format!("custom-{}", i + 1)),
                                "lifecycle",
                                if after {
                                    "handle_present"
                                } else {
                                    "handle_absent"
                                },
                            );
                        }
                    }
                    for (i, (&before, &after)) in observer.last.1.iter().zip(&current.1).enumerate()
                    {
                        if before != after {
                            observer.notifier.diagnostics.record(
                                "custom_worker",
                                Some(format!("custom-{}", i + 1)),
                                "adapter",
                                if after { "ready" } else { "unavailable" },
                            );
                        }
                    }
                    observer.last = current;
                    Some(Arc::clone(&observer.notifier))
                }
            })
        };
        if let Some(notifier) = notifier {
            let _ = notifier.notify();
        }
    }
    /// Read handle presence and adapter thread state without polling or reaping children.
    pub(crate) fn snapshot_handles(&self) -> (Vec<bool>, Vec<bool>) {
        let children = self
            .children
            .lock()
            .unwrap()
            .iter()
            .map(Option::is_some)
            .collect();
        let adapters = self
            .adapters
            .lock()
            .unwrap()
            .iter()
            .map(|adapter| adapter.as_ref().is_some_and(|adapter| adapter.is_running()))
            .collect();
        (children, adapters)
    }
    pub fn with_timeouts(
        root: impl Into<PathBuf>,
        slots: usize,
        adapter_timeouts: crate::dns_adapter::AdapterTimeouts,
    ) -> Self {
        Self::with_executable_and_timeouts(root, "tor", slots, adapter_timeouts)
    }

    #[cfg(test)]
    fn with_executable(
        root: impl Into<PathBuf>,
        executable: impl Into<PathBuf>,
        slots: usize,
    ) -> Self {
        Self::with_executable_and_timeouts(root, executable, slots, Default::default())
    }

    fn with_executable_and_timeouts(
        root: impl Into<PathBuf>,
        executable: impl Into<PathBuf>,
        slots: usize,
        adapter_timeouts: crate::dns_adapter::AdapterTimeouts,
    ) -> Self {
        Self {
            root: root.into(),
            tor_executable: executable.into(),
            children: Mutex::new((0..slots).map(|_| None).collect()),
            adapters: Mutex::new((0..slots).map(|_| None).collect()),
            starts: Mutex::new(()),
            slots,
            adapter_timeouts,
            stopping: AtomicBool::new(false),
            diagnostics: Arc::new(Mutex::new(None)),
            revision_observer: Mutex::new(None),
        }
    }

    /// Start one slot. Returns `false` when its existing process is still alive.
    pub fn start(&self, id: usize, port: u16, bridge: &Bridge) -> io::Result<bool> {
        self.start_inner(id, port, None, None, bridge)
    }

    pub fn start_serving(
        &self,
        id: usize,
        port: u16,
        dns_port: u16,
        adapter_port: u16,
        bridge: &Bridge,
    ) -> io::Result<bool> {
        self.start_inner(id, port, Some(dns_port), Some(adapter_port), bridge)
    }

    fn start_inner(
        &self,
        id: usize,
        port: u16,
        dns_port: Option<u16>,
        adapter_port: Option<u16>,
        bridge: &Bridge,
    ) -> io::Result<bool> {
        let _notify = NotifySupervisorChanges(self);
        let _start = self.starts.lock().unwrap();
        let index = self.slot(id)?;
        if self.stopping.load(Ordering::SeqCst) {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "custom worker supervisor is stopping",
            ));
        }
        let (existing, exited_child) = {
            let mut children = self.children.lock().unwrap();
            if let Some(child) = children[index].as_mut() {
                match child.try_wait()? {
                    None => (true, None),
                    Some(_) => (false, children[index].take()),
                }
            } else {
                (false, None)
            }
        };
        if let Some(child) = exited_child {
            self.stop_adapter(index);
            let _ = worker::terminate_child(child);
        }
        if existing {
            if let (Some(dns_port), Some(adapter_port)) = (dns_port, adapter_port) {
                let _ = self.ensure_adapter(index, port, dns_port, adapter_port);
            }
            return Ok(false);
        }
        if self.stopping.load(Ordering::SeqCst) {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "custom worker supervisor is stopping",
            ));
        }
        self.stop_adapter(index);
        let child = if let (Some(dns_port), Some(_adapter_port)) = (dns_port, adapter_port) {
            if self.tor_executable == Path::new("tor") {
                worker::spawn_serving_with_executable(
                    &self.root,
                    id,
                    port,
                    dns_port,
                    bridge,
                    Path::new("tor"),
                )?
            } else {
                worker::spawn_serving_with_executable(
                    &self.root,
                    id,
                    port,
                    dns_port,
                    bridge,
                    &self.tor_executable,
                )?
            }
        } else {
            worker::spawn_with_executable(&self.root, id, port, bridge, &self.tor_executable)?
        };
        self.children.lock().unwrap()[index] = Some(child);
        if let (Some(dns_port), Some(adapter_port)) = (dns_port, adapter_port) {
            let _ = self.ensure_adapter(index, port, dns_port, adapter_port);
        }
        Ok(true)
    }

    pub fn stop(&self, id: usize) -> io::Result<()> {
        let _notify = NotifySupervisorChanges(self);
        let _start = self.starts.lock().unwrap();
        let index = self.slot(id)?;
        self.stop_adapter(index);
        let child = self.children.lock().unwrap()[index].take();
        if let Some(child) = child {
            worker::terminate_child(child)?;
        }
        Ok(())
    }

    /// Poll, reap exited children, and return their worker IDs.
    pub fn reap_exited(&self, ids: impl IntoIterator<Item = usize>) -> Vec<usize> {
        let _notify = NotifySupervisorChanges(self);
        let mut exited = Vec::new();
        for id in ids {
            let Ok(index) = self.slot(id) else { continue };
            let child = {
                let mut children = self.children.lock().unwrap();
                let Some(child) = children[index].as_mut() else {
                    continue;
                };
                match child.try_wait() {
                    Ok(None) => None,
                    Ok(Some(_)) | Err(_) => children[index].take(),
                }
            };
            if let Some(child) = child {
                self.stop_adapter(index);
                let _ = worker::terminate_child(child);
                exited.push(id);
            }
        }
        exited
    }

    /// Check one slot and reap it if its process exited.
    pub fn is_running(&self, id: usize) -> io::Result<bool> {
        let _notify = NotifySupervisorChanges(self);
        let index = self.slot(id)?;
        let (running, exited_child) = {
            let mut children = self.children.lock().unwrap();
            let Some(child) = children[index].as_mut() else {
                return Ok(false);
            };
            match child.try_wait()? {
                None => (true, None),
                Some(_) => (false, children[index].take()),
            }
        };
        if let Some(child) = exited_child {
            self.stop_adapter(index);
            worker::terminate_child(child)?;
        }
        Ok(running)
    }

    /// Observe process liveness without removing its handle; the lifecycle loop can still reap it.
    pub fn process_alive(&self, id: usize) -> io::Result<bool> {
        let _notify = NotifySupervisorChanges(self);
        let index = self.slot(id)?;
        let mut children = self.children.lock().unwrap();
        let Some(child) = children[index].as_mut() else {
            return Ok(false);
        };
        let alive = child.try_wait().map(|status| status.is_none())?;
        drop(children);
        if !alive {
            self.stop_adapter(index);
        }
        Ok(alive)
    }

    pub fn ensure_serving_adapter(
        &self,
        id: usize,
        socks_port: u16,
        dns_port: u16,
        adapter_port: u16,
    ) -> bool {
        let _notify = NotifySupervisorChanges(self);
        let Ok(index) = self.slot(id) else {
            return false;
        };
        self.ensure_adapter(index, socks_port, dns_port, adapter_port)
    }

    pub fn adapter_port(&self, id: usize) -> Option<u16> {
        let _notify = NotifySupervisorChanges(self);
        let index = self.slot(id).ok()?;
        if !self.process_alive(id).unwrap_or(false) {
            return None;
        }
        let mut adapters = self.adapters.lock().unwrap();
        if adapters[index]
            .as_ref()
            .is_some_and(|adapter| adapter.is_running())
        {
            Some(crate::serving::CUSTOM_ADAPTER_PORT_BASE + index as u16)
        } else {
            adapters[index].take();
            None
        }
    }

    fn ensure_adapter(
        &self,
        index: usize,
        socks_port: u16,
        dns_port: u16,
        adapter_port: u16,
    ) -> bool {
        if self.stopping.load(Ordering::SeqCst) || !self.process_alive(index + 1).unwrap_or(false) {
            return false;
        }
        let mut adapters = self.adapters.lock().unwrap();
        if adapters[index]
            .as_ref()
            .is_some_and(|adapter| adapter.is_running())
        {
            return true;
        }
        adapters[index].take();
        let config = crate::dns_adapter::AdapterConfig {
            worker_id: format!("custom-{worker}", worker = index + 1),
            diagnostics: Arc::clone(&self.diagnostics),
            bind: ([127, 0, 0, 1], adapter_port).into(),
            tor_dns: ([127, 0, 0, 1], dns_port).into(),
            tor_socks: ([127, 0, 0, 1], socks_port).into(),
            max_connections: 32,
            dns_timeout: self.adapter_timeouts.dns_query,
            dns_resolution_timeout: self.adapter_timeouts.dns_resolution,
            connect_timeout: self.adapter_timeouts.tor_socks_connect,
            handshake_timeout: self.adapter_timeouts.tor_socks_handshake,
        };
        match crate::dns_adapter::start(config) {
            Ok(adapter) => {
                adapters[index] = Some(adapter);
                true
            }
            Err(_) => false,
        }
    }

    fn stop_adapter(&self, index: usize) {
        if let Some(adapter) = self.adapters.lock().unwrap()[index].take() {
            let _ = adapter.shutdown();
        }
    }

    #[cfg(test)]
    fn child_id(&self, id: usize) -> Option<u32> {
        let index = self.slot(id).ok()?;
        self.children.lock().unwrap()[index].as_ref().map(Child::id)
    }

    #[cfg(test)]
    pub(crate) fn attach_child_for_test(&self, id: usize, child: Child) {
        let index = self.slot(id).unwrap();
        self.children.lock().unwrap()[index] = Some(child);
    }

    /// Reject future starts, then terminate and reap every owned process group.
    pub fn shutdown(&self) {
        let _notify = NotifySupervisorChanges(self);
        let _start = self.starts.lock().unwrap();
        self.stopping.store(true, Ordering::SeqCst);
        for index in 0..self.slots {
            self.stop_adapter(index);
        }
        let children = self
            .children
            .lock()
            .unwrap()
            .iter_mut()
            .filter_map(Option::take)
            .collect::<Vec<_>>();
        for child in children {
            let _ = worker::terminate_child(child);
        }
    }

    fn slot(&self, id: usize) -> io::Result<usize> {
        if (1..=self.slots).contains(&id) {
            Ok(id - 1)
        } else {
            Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("custom worker ID must be in 1..={}", self.slots),
            ))
        }
    }
}

impl Drop for CustomWorkerSupervisor {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::{
        fs,
        io::{Read, Write},
        os::unix::fs::PermissionsExt,
        sync::atomic::{AtomicU64, Ordering},
        time::{Duration, Instant},
    };

    static NEXT_FIXTURE_ID: AtomicU64 = AtomicU64::new(0);

    fn write_executable(path: &Path, contents: &[u8]) {
        let temporary = path.with_extension(format!(
            "tmp-{}",
            NEXT_FIXTURE_ID.fetch_add(1, Ordering::Relaxed)
        ));
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
            .unwrap();
        file.write_all(contents).unwrap();
        drop(file);
        fs::set_permissions(&temporary, fs::Permissions::from_mode(0o700)).unwrap();
        fs::rename(temporary, path).unwrap();
    }

    fn fixture() -> (PathBuf, CustomWorkerSupervisor, Bridge) {
        let root = std::env::temp_dir().join(format!(
            "chetor-custom-supervisor-{}-{}",
            std::process::id(),
            NEXT_FIXTURE_ID.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let script = root.join("mock-tor");
        write_executable(&script, b"#!/bin/sh\nsleep 30\n");
        let supervisor = CustomWorkerSupervisor::with_executable(&root, &script, 6);
        let bridge = Bridge::parse("obfs4 relay.example:443 cert=fixture iat-mode=0").unwrap();
        (root, supervisor, bridge)
    }

    #[test]
    fn supervisor_revision_tracks_process_changes_and_shutdown() {
        let (root, supervisor, bridge) = fixture();
        let notifier = Arc::new(crate::revision::RevisionNotifier::new());
        supervisor.attach_revision_notifier(Arc::clone(&notifier));
        assert!(supervisor.start(1, 19060, &bridge).unwrap());
        let started = notifier.revision();
        assert!(started > 0);
        assert!(!supervisor.start(1, 19060, &bridge).unwrap());
        assert_eq!(notifier.revision(), started);
        supervisor.stop(1).unwrap();
        assert!(notifier.revision() > started);
        notifier.shutdown();
        supervisor.shutdown();
        let _ = fs::remove_dir_all(root);
    }

    fn mock_tor_socks() -> (std::net::SocketAddr, std::thread::JoinHandle<()>) {
        let listener =
            std::net::TcpListener::bind(std::net::SocketAddr::from(([127, 0, 0, 1], 0))).unwrap();
        let address = listener.local_addr().unwrap();
        let thread = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut greeting = [0; 3];
            stream.read_exact(&mut greeting).unwrap();
            assert_eq!(greeting, [5, 1, 0]);
            stream.write_all(&[5, 0]).unwrap();
            let mut request = [0; 10];
            stream.read_exact(&mut request).unwrap();
            assert_eq!(&request[..4], &[5, 1, 0, 1]);
            assert_eq!(&request[4..8], &[8, 8, 8, 8]);
            stream.write_all(&[5, 0, 0, 1, 127, 0, 0, 1, 0, 0]).unwrap();
            let mut buffer = [0; 64];
            while stream.read(&mut buffer).is_ok_and(|count| count != 0) {}
        });
        (address, thread)
    }

    fn connect_adapter_tunnel(address: std::net::SocketAddr) -> std::net::TcpStream {
        let mut client = std::net::TcpStream::connect(address).unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(1)))
            .unwrap();
        client.write_all(&[5, 1, 0]).unwrap();
        let mut method = [0; 2];
        client.read_exact(&mut method).unwrap();
        assert_eq!(method, [5, 0]);
        client.write_all(&[5, 1, 0, 1, 8, 8, 8, 8, 1, 187]).unwrap();
        let mut response = [0; 10];
        client.read_exact(&mut response).unwrap();
        assert_eq!(response[1], 0);
        client
    }

    #[test]
    fn worker_slots_start_stop_restart_and_prevent_duplicate_processes() {
        let (root, supervisor, bridge) = fixture();
        assert!(supervisor.start(1, 19060, &bridge).unwrap());
        let first = supervisor.child_id(1).unwrap();
        assert!(!supervisor.start(1, 19060, &bridge).unwrap());
        assert_eq!(supervisor.child_id(1), Some(first));
        assert!(supervisor.is_running(1).unwrap());
        assert!(supervisor.start(2, 19061, &bridge).unwrap());
        supervisor.stop(1).unwrap();
        assert!(!supervisor.is_running(1).unwrap());
        assert!(supervisor.is_running(2).unwrap());
        assert!(supervisor.start(1, 19060, &bridge).unwrap());
        assert_ne!(supervisor.child_id(1), Some(first));
        supervisor.shutdown();
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn exited_child_and_its_descendant_are_reaped_without_affecting_other_slots() {
        let (root, _, bridge) = fixture();
        let script = root.join("mock-tor-isolation");
        let pid_file = root.join("failed-worker-descendant.pid");
        write_executable(
            &script,
            format!(
                "#!/bin/sh\ncase \"$2\" in *tor2*) sleep 30 & echo $! > '{}'; exit 7;; esac\nsleep 30\n",
                pid_file.display()
            )
            .as_bytes(),
        );
        let supervisor = CustomWorkerSupervisor::with_executable(&root, &script, 6);
        assert!(supervisor.start(1, 19060, &bridge).unwrap());
        assert!(supervisor.start(2, 19061, &bridge).unwrap());
        let deadline = Instant::now() + Duration::from_secs(2);
        while !pid_file.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        let descendant_pid: i32 = fs::read_to_string(pid_file)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut reaped = false;
        while Instant::now() < deadline {
            if supervisor.reap_exited([2]) == [2] {
                reaped = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(reaped);
        assert!(wait_process_not_live(descendant_pid));
        assert!(supervisor.is_running(1).unwrap());
        supervisor.shutdown();
        assert!(supervisor.start(2, 19061, &bridge).is_err());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn concurrent_starts_create_only_one_process_for_a_slot() {
        let (root, supervisor, bridge) = fixture();
        let supervisor = std::sync::Arc::new(supervisor);
        let bridge = std::sync::Arc::new(bridge);
        let threads = (0..8)
            .map(|_| {
                let supervisor = std::sync::Arc::clone(&supervisor);
                let bridge = std::sync::Arc::clone(&bridge);
                std::thread::spawn(move || supervisor.start(3, 19062, &bridge).unwrap())
            })
            .collect::<Vec<_>>();
        let launched = threads
            .into_iter()
            .map(|thread| thread.join().unwrap())
            .filter(|started| *started)
            .count();
        assert_eq!(launched, 1);
        assert!(supervisor.is_running(3).unwrap());
        supervisor.shutdown();
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn worker_stop_cancels_adapter_tunnel_and_releases_port_and_permit() {
        let _adapter_test = crate::dns_adapter::ADAPTER_TEST_LOCK.lock().unwrap();
        let (root, supervisor, bridge) = fixture();
        let baseline = crate::dns_adapter::active_daemon_connections_for_test();
        let (tor1, tor_thread1) = mock_tor_socks();
        let (tor2, tor_thread2) = mock_tor_socks();
        for id in 1..=2 {
            let child =
                crate::default_worker::spawn_owned(std::process::Command::new("sleep").arg("30"))
                    .unwrap();
            supervisor.attach_child_for_test(id, child);
        }
        assert!(supervisor.ensure_serving_adapter(1, tor1.port(), 23005, 22005));
        assert!(supervisor.ensure_serving_adapter(2, tor2.port(), 23006, 22006));
        let mut client1 = connect_adapter_tunnel(([127, 0, 0, 1], 22005).into());
        let mut client2 = connect_adapter_tunnel(([127, 0, 0, 1], 22006).into());
        let deadline = Instant::now() + Duration::from_secs(1);
        while crate::dns_adapter::active_daemon_connections_for_test() < baseline + 2
            && Instant::now() < deadline
        {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(
            crate::dns_adapter::active_daemon_connections_for_test(),
            baseline + 2
        );

        supervisor.stop(1).unwrap();
        assert_eq!(
            crate::dns_adapter::active_daemon_connections_for_test(),
            baseline + 1
        );
        assert!(
            std::net::TcpListener::bind(std::net::SocketAddr::from(([127, 0, 0, 1], 22005,)))
                .is_ok()
        );
        assert!(matches!(client1.read(&mut [0; 1]), Ok(0) | Err(_)));
        assert!(supervisor
            .start_serving(1, 19060, 23005, 22005, &bridge)
            .unwrap());
        assert_eq!(supervisor.adapter_port(1), Some(22005));
        supervisor.stop(1).unwrap();

        supervisor.shutdown();
        assert_eq!(
            crate::dns_adapter::active_daemon_connections_for_test(),
            baseline
        );
        assert!(
            std::net::TcpListener::bind(std::net::SocketAddr::from(([127, 0, 0, 1], 22006,)))
                .is_ok()
        );
        assert!(matches!(client2.read(&mut [0; 1]), Ok(0) | Err(_)));
        tor_thread1.join().unwrap();
        tor_thread2.join().unwrap();
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn shutdown_terminates_transport_descendant_process_group() {
        let (root, _, bridge) = fixture();
        let script = root.join("mock-tor-descendant");
        let pid_file = root.join("descendant.pid");
        write_executable(
            &script,
            format!(
                "#!/bin/sh\nsleep 30 &\necho $! > '{}'\nwait\n",
                pid_file.display()
            )
            .as_bytes(),
        );
        let supervisor = CustomWorkerSupervisor::with_executable(&root, &script, 6);
        supervisor.start(2, 19061, &bridge).unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        while !pid_file.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        let child_pid: i32 = fs::read_to_string(&pid_file)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        supervisor.shutdown();
        assert!(wait_process_not_live(child_pid));
        let _ = fs::remove_dir_all(root);
    }

    #[cfg(unix)]
    fn process_is_live(pid: i32) -> bool {
        unsafe extern "C" {
            fn kill(pid: i32, signal: i32) -> i32;
        }
        if unsafe { kill(pid, 0) } != 0 {
            return false;
        }
        fs::read_to_string(format!("/proc/{pid}/stat"))
            .ok()
            .and_then(|stat| {
                stat.rsplit_once(')')
                    .map(|(_, tail)| tail.trim_start().starts_with('Z'))
            })
            != Some(true)
    }

    #[cfg(unix)]
    fn wait_process_not_live(pid: i32) -> bool {
        let deadline = Instant::now() + Duration::from_secs(1);
        while Instant::now() < deadline {
            if !process_is_live(pid) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        !process_is_live(pid)
    }
}
