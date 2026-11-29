use crate::{bridge::Bridge, worker};
use std::{
    io,
    path::{Path, PathBuf},
    process::Child,
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
};

/// Owns process handles for configured custom serving and tester slots.
/// Bridge selection, scores, quarantine, and worker status remain in Manager.
pub struct CustomWorkerSupervisor {
    root: PathBuf,
    tor_executable: PathBuf,
    children: Mutex<Vec<Option<Child>>>,
    slots: usize,
    stopping: AtomicBool,
}

impl CustomWorkerSupervisor {
    pub fn new(root: impl Into<PathBuf>, slots: usize) -> Self {
        Self::with_executable(root, "tor", slots)
    }

    fn with_executable(
        root: impl Into<PathBuf>,
        executable: impl Into<PathBuf>,
        slots: usize,
    ) -> Self {
        Self {
            root: root.into(),
            tor_executable: executable.into(),
            children: Mutex::new((0..slots).map(|_| None).collect()),
            slots,
            stopping: AtomicBool::new(false),
        }
    }

    /// Start one slot. Returns `false` when its existing process is still alive.
    pub fn start(&self, id: usize, port: u16, bridge: &Bridge) -> io::Result<bool> {
        let index = self.slot(id)?;
        if self.stopping.load(Ordering::SeqCst) {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "custom worker supervisor is stopping",
            ));
        }
        let mut children = self.children.lock().unwrap();
        if let Some(child) = children[index].as_mut() {
            match child.try_wait()? {
                None => return Ok(false),
                Some(_) => {
                    let child = children[index].take().unwrap();
                    let _ = worker::terminate_child(child);
                    children[index] = None;
                }
            }
        }
        if self.stopping.load(Ordering::SeqCst) {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "custom worker supervisor is stopping",
            ));
        }
        let child = if self.tor_executable == Path::new("tor") {
            worker::spawn(&self.root, id, port, bridge)?
        } else {
            worker::spawn_with_executable(&self.root, id, port, bridge, &self.tor_executable)?
        };
        children[index] = Some(child);
        Ok(true)
    }

    pub fn stop(&self, id: usize) -> io::Result<()> {
        let index = self.slot(id)?;
        let child = self.children.lock().unwrap()[index].take();
        if let Some(child) = child {
            worker::terminate_child(child)?;
        }
        Ok(())
    }

    /// Poll, reap exited children, and return their worker IDs.
    pub fn reap_exited(&self, ids: impl IntoIterator<Item = usize>) -> Vec<usize> {
        let mut children = self.children.lock().unwrap();
        let mut exited = Vec::new();
        for id in ids {
            let Ok(index) = self.slot(id) else { continue };
            let Some(child) = children[index].as_mut() else {
                continue;
            };
            match child.try_wait() {
                Ok(Some(_)) => {
                    if let Some(child) = children[index].take() {
                        let _ = worker::terminate_child(child);
                    }
                    exited.push(id);
                }
                Ok(None) => {}
                Err(_) => {
                    if let Some(child) = children[index].take() {
                        let _ = worker::terminate_child(child);
                    }
                    exited.push(id);
                }
            }
        }
        exited
    }

    /// Check one slot and reap it if its process exited.
    pub fn is_running(&self, id: usize) -> io::Result<bool> {
        let index = self.slot(id)?;
        let mut children = self.children.lock().unwrap();
        let Some(child) = children[index].as_mut() else {
            return Ok(false);
        };
        match child.try_wait()? {
            None => Ok(true),
            Some(_) => {
                if let Some(child) = children[index].take() {
                    worker::terminate_child(child)?;
                }
                Ok(false)
            }
        }
    }

    /// Observe process liveness without removing its handle; the lifecycle loop can still reap it.
    pub fn process_alive(&self, id: usize) -> io::Result<bool> {
        let index = self.slot(id)?;
        let mut children = self.children.lock().unwrap();
        let Some(child) = children[index].as_mut() else {
            return Ok(false);
        };
        child.try_wait().map(|status| status.is_none())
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
        self.stopping.store(true, Ordering::SeqCst);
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
        io::Write,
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
