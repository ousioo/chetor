mod api;
mod bridge;
mod config;
mod manager;
mod metrics;
mod scoring;
mod worker;
mod xray;

use manager::Manager;
use std::{env, path::PathBuf, sync::Arc};

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let root = PathBuf::from(env::var("CHETOR_HOME").unwrap_or_else(|_| ".".into()));
    match args.first().map(String::as_str) {
        Some("status") | Some("workers") | Some("bridges") => cli("GET", "/api/status", "", &root),
        Some("refresh") => {
            let body = args.get(1).cloned().unwrap_or_default();
            cli("POST", "/api/refresh", &body, &root);
        }
        Some("test-bridges") => cli("POST", "/api/test-all", "", &root),
        Some("serve") | None => {
            let manager = Arc::new(Manager::load(root).unwrap_or_else(|e| {
                eprintln!("CHETOR startup failed: {e}");
                std::process::exit(1)
            }));
            manager.start();
            let addr = env::var("CHETOR_LISTEN").unwrap_or_else(|_| "127.0.0.1:28780".into());
            if let Err(e) = api::serve(manager, &addr) {
                eprintln!("management server failed: {e}");
                std::process::exit(1);
            }
        }
        _ => {
            eprintln!("usage: chetor [serve|status|workers|bridges|refresh [1-4]|test-bridges]");
            std::process::exit(2);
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
