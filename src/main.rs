mod api;
mod bridge;
mod combined;
mod config;
mod custom_worker;
mod default_worker;
mod destination_compatibility;
mod diagnostics;
mod dns_adapter;
mod manager;
mod metrics;
mod network_health;
mod network_identity;
mod revision;
mod scoring;
mod serving;
mod vless;
mod web_auth;
mod worker;
mod xray;

use manager::Manager;
use std::sync::atomic::{AtomicBool, Ordering};
use std::{env, path::PathBuf, sync::Arc};

static SHUTDOWN_REQUESTED: AtomicBool = AtomicBool::new(false);
#[cfg(unix)]
extern "C" fn request_shutdown(_: i32) {
    SHUTDOWN_REQUESTED.store(true, Ordering::SeqCst);
}
#[cfg(unix)]
fn install_shutdown_signals() -> std::io::Result<()> {
    unsafe extern "C" {
        fn signal(signal: i32, handler: extern "C" fn(i32)) -> usize;
    }
    unsafe {
        if signal(2, request_shutdown) == usize::MAX || signal(15, request_shutdown) == usize::MAX {
            return Err(std::io::Error::last_os_error());
        }
    }
    Ok(())
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let root = PathBuf::from(env::var("CHETOR_HOME").unwrap_or_else(|_| ".".into()));
    match args.first().map(String::as_str) {
        Some("--version") | Some("-V") | Some("version") => {
            println!("chetor {}", env!("CARGO_PKG_VERSION"));
        }
        Some("set-web-credentials") => {
            use std::io::{BufRead, Read};
            let Some(username) = args.get(1) else {
                eprintln!("usage: chetor set-web-credentials USERNAME (password on stdin)");
                std::process::exit(2)
            };
            let mut password = String::new();
            if std::io::stdin()
                .lock()
                .take(1026)
                .read_line(&mut password)
                .is_err()
            {
                eprintln!("password input failed");
                std::process::exit(1);
            }
            while password.ends_with(['\n', '\r']) {
                password.pop();
            }
            if let Err(error) = web_auth::set_credentials(&root, username, &password) {
                eprintln!("credential setup failed: {error}");
                std::process::exit(1);
            }
            println!("Web credentials updated; previous sessions will expire.");
        }
        Some("status") | Some("workers") | Some("bridges") => cli("GET", "/api/status", "", &root),
        Some("refresh") => {
            let body = args.get(1).cloned().unwrap_or_default();
            cli("POST", "/api/refresh", &body, &root);
        }
        Some("test-bridges") => cli("POST", "/api/test-all", "", &root),
        Some("serve-default-workers") => {
            #[cfg(unix)]
            if let Err(e) = install_shutdown_signals() {
                eprintln!("signal setup failed: {e}");
                std::process::exit(1);
            }
            let settings =
                config::Settings::load(&root.join("config/chetor.toml")).unwrap_or_default();
            let mut service = default_worker::DefaultWorkerService::start(&root, &settings);
            eprintln!("Default-workers-only mode active.");
            while !SHUTDOWN_REQUESTED.load(Ordering::SeqCst) {
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            if let Err(e) = service.shutdown() {
                eprintln!("default worker shutdown failed: {e}");
            }
        }
        Some("serve-combined") => serve_combined(root),
        Some("serve") | None => {
            let manager = Arc::new(Manager::load(root).unwrap_or_else(|e| {
                eprintln!("CHETOR startup failed: {e}");
                std::process::exit(1)
            }));
            let addr = env::var("CHETOR_LISTEN").unwrap_or_else(|_| "127.0.0.1:28780".into());
            #[cfg(unix)]
            {
                if let Err(e) = install_shutdown_signals() {
                    eprintln!("signal setup failed: {e}");
                    manager.shutdown();
                    std::process::exit(1);
                }
                manager.start();
                let server_manager = Arc::clone(&manager);
                let server = std::thread::spawn(move || api::serve(server_manager, &addr));
                while !SHUTDOWN_REQUESTED.load(Ordering::SeqCst) && !server.is_finished() {
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
                manager.shutdown();
                if server.is_finished() {
                    match server.join() {
                        Ok(Err(e)) => {
                            eprintln!("management server failed: {e}");
                            std::process::exit(1);
                        }
                        Err(_) => {
                            eprintln!("management server thread panicked");
                            std::process::exit(1);
                        }
                        Ok(Ok(())) => {}
                    }
                }
            }
            #[cfg(not(unix))]
            {
                manager.start();
                if let Err(e) = api::serve(Arc::clone(&manager), &addr) {
                    eprintln!("management server failed: {e}");
                    manager.shutdown();
                    std::process::exit(1);
                }
                manager.shutdown();
            }
        }
        _ => {
            eprintln!(
                "usage: chetor [serve|serve-default-workers|serve-combined|status|workers|bridges|refresh [worker-id]|test-bridges]"
            );
            std::process::exit(2);
        }
    }
}
fn serve_combined(root: PathBuf) {
    SHUTDOWN_REQUESTED.store(false, Ordering::SeqCst);
    #[cfg(unix)]
    if let Err(error) = install_shutdown_signals() {
        eprintln!("signal setup failed: {error}");
        std::process::exit(1);
    }
    let settings = config::Settings::load(&root.join("config/chetor.toml")).unwrap_or_else(|e| {
        eprintln!("settings unavailable; using defaults: {e}");
        config::Settings::default()
    });
    let mut service = combined::CombinedService::start(root, &settings).unwrap_or_else(|e| {
        eprintln!("combined service startup failed: {e}");
        std::process::exit(1)
    });
    eprintln!("Combined default and custom worker mode active; private Xray instances disabled.");

    #[cfg(unix)]
    {
        let server = service.custom_manager().map(|manager| {
            let addr = env::var("CHETOR_LISTEN").unwrap_or_else(|_| "127.0.0.1:28780".into());
            let facade = service.management_facade();
            std::thread::spawn(move || api::serve_with_facade(manager, &addr, Some(facade)))
        });
        while !SHUTDOWN_REQUESTED.load(Ordering::SeqCst)
            && server.as_ref().is_none_or(|server| !server.is_finished())
        {
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        if let Err(error) = service.shutdown() {
            eprintln!("combined worker shutdown failed: {error}");
        }
        if let Some(server) = server.filter(|server| server.is_finished()) {
            match server.join() {
                Ok(Err(error)) => eprintln!("management server failed: {error}"),
                Err(_) => eprintln!("management server thread panicked"),
                Ok(Ok(())) => {}
            }
        }
    }
    #[cfg(not(unix))]
    {
        if let Some(manager) = service.custom_manager() {
            let addr = env::var("CHETOR_LISTEN").unwrap_or_else(|_| "127.0.0.1:28780".into());
            if let Err(error) =
                api::serve_with_facade(manager, &addr, Some(service.management_facade()))
            {
                eprintln!("management server failed: {error}");
            }
        } else {
            loop {
                std::thread::park();
            }
        }
        if let Err(error) = service.shutdown() {
            eprintln!("combined worker shutdown failed: {error}");
        }
    }
}
fn cli(method: &str, path: &str, body: &str, root: &std::path::Path) {
    match api::cli_request(method, path, body, root) {
        Ok(output) => println!("{output}"),
        Err(e) => {
            eprintln!("CHETOR API request failed: {e}");
            std::process::exit(1)
        }
    }
}

#[cfg(test)]
mod shutdown_tests {
    use super::*;

    #[test]
    fn sigterm_and_sigint_request_the_same_graceful_shutdown() {
        SHUTDOWN_REQUESTED.store(false, Ordering::SeqCst);
        request_shutdown(15);
        assert!(SHUTDOWN_REQUESTED.load(Ordering::SeqCst));
        SHUTDOWN_REQUESTED.store(false, Ordering::SeqCst);
        request_shutdown(2);
        assert!(SHUTDOWN_REQUESTED.load(Ordering::SeqCst));
    }

    #[cfg(unix)]
    #[test]
    fn signal_child_subprocess() {
        if std::env::var_os("CHETOR_SIGNAL_TEST_CHILD").is_none() {
            return;
        }
        install_shutdown_signals().unwrap();
        while !SHUTDOWN_REQUESTED.load(Ordering::SeqCst) {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    #[cfg(unix)]
    #[test]
    fn actual_sigterm_and_sigint_exit_child_subprocesses_cleanly() {
        use std::process::{Command, Stdio};
        for signal_number in [15, 2] {
            let mut child = Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "shutdown_tests::signal_child_subprocess",
                    "--nocapture",
                ])
                .env("CHETOR_SIGNAL_TEST_CHILD", "1")
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap();
            std::thread::sleep(std::time::Duration::from_millis(100));
            unsafe extern "C" {
                fn kill(pid: i32, signal: i32) -> i32;
            }
            assert_eq!(unsafe { kill(child.id() as i32, signal_number) }, 0);
            let began = std::time::Instant::now();
            loop {
                if let Some(status) = child.try_wait().unwrap() {
                    assert!(status.success());
                    break;
                }
                assert!(
                    began.elapsed() < std::time::Duration::from_secs(3),
                    "signal {signal_number} shutdown timed out"
                );
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
    }
}
