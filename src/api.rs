use crate::manager::Manager;
use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    sync::Arc,
    thread,
};

const BRIDGE_SELECTION_JS: &str = include_str!("../web/bridge-selection.js");
const UI_UTILS_JS: &str = include_str!("../web/ui-utils.js");
const APP_JS: &str = include_str!("../web/app.js");
const APP_CSS: &str = include_str!("../web/app.css");
const HTML: &str = include_str!("../web/index.html");
pub fn cli_request(
    method: &str,
    path: &str,
    body: &str,
    root: &std::path::Path,
) -> std::io::Result<String> {
    let token = std::fs::read_to_string(root.join("config/admin.token"))?;
    let addr = std::env::var("CHETOR_API_ADDR").unwrap_or_else(|_| "127.0.0.1:28780".into());
    let mut stream = TcpStream::connect(addr)?;
    stream.write_all(cli_request_bytes(method, path, body, token.trim()).as_bytes())?;
    let mut response = String::new();
    stream.read_to_string(&mut response)?;
    let (head, out) = response.split_once("\r\n\r\n").unwrap_or((&response, ""));
    if !head.starts_with("HTTP/1.1 200") && !head.starts_with("HTTP/1.1 202") {
        return Err(std::io::Error::new(
            std::io::ErrorKind::Other,
            "management API rejected request",
        ));
    }
    Ok(out.to_string())
}
fn cli_request_bytes(method: &str, path: &str, body: &str, token: &str) -> String {
    format!("{method} {path} HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {token}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
}

pub fn serve(m: Arc<Manager>, addr: &str) -> std::io::Result<()> {
    serve_with_facade(m, addr, None)
}

pub(crate) fn serve_with_facade(
    m: Arc<Manager>,
    addr: &str,
    facade: Option<crate::combined::CombinedManagementFacade>,
) -> std::io::Result<()> {
    let l = TcpListener::bind(addr)?;
    let authentication_required = authentication_required(
        &std::env::var("CHETOR_MANAGEMENT_AUTH_REQUIRED").unwrap_or_default(),
        &std::env::var("CHETOR_ENV").unwrap_or_default(),
        &std::env::var("CHETOR_DEV_CONTAINER_AUTHLESS").unwrap_or_default(),
        addr,
    );
    if !authentication_required
        && !development_bind_allowed(
            addr,
            &std::env::var("CHETOR_DEV_CONTAINER_AUTHLESS").unwrap_or_default(),
        )
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "token-free management requires an approved development bind",
        ));
    }
    eprintln!("CHETOR management listening at {addr}");
    for c in l.incoming() {
        if let Ok(s) = c {
            let x = Arc::clone(&m);
            let facade = facade.clone();
            thread::spawn(move || {
                let _ = handle_with_facade(s, x, authentication_required, facade.as_ref());
            });
        }
    }
    Ok(())
}
fn authentication_required(
    option: &str,
    environment: &str,
    container_opt_in: &str,
    addr: &str,
) -> bool {
    if !option.eq_ignore_ascii_case("false") || !environment.eq_ignore_ascii_case("development") {
        return true;
    }
    !development_bind_allowed(addr, container_opt_in)
}
fn development_bind_allowed(addr: &str, container_opt_in: &str) -> bool {
    addr.parse::<std::net::SocketAddr>()
        .is_ok_and(|socket| socket.ip().is_loopback())
        || (container_opt_in.eq_ignore_ascii_case("true") && addr == "0.0.0.0:28780")
}
fn handle_with_facade(
    mut stream: TcpStream,
    m: Arc<Manager>,
    authentication_required: bool,
    facade: Option<&crate::combined::CombinedManagementFacade>,
) -> std::io::Result<()> {
    stream.set_read_timeout(Some(std::time::Duration::from_secs(10)))?;
    let mut data = vec![0; 65536];
    let mut n = 0usize;
    let mut expected = None;
    loop {
        if n == data.len() {
            break;
        }
        let count = stream.read(&mut data[n..])?;
        if count == 0 {
            break;
        }
        n += count;
        let partial = String::from_utf8_lossy(&data[..n]);
        if expected.is_none() {
            if let Some(end) = partial.find("\r\n\r\n") {
                let len = partial[..end]
                    .lines()
                    .skip(1)
                    .find_map(|line| {
                        let (name, value) = line.split_once(':')?;
                        name.trim()
                            .eq_ignore_ascii_case("content-length")
                            .then(|| value.trim().parse::<usize>().ok())
                            .flatten()
                    })
                    .unwrap_or(0);
                expected = Some(end + 4 + len);
            }
        }
        if expected.is_some_and(|v| n >= v) {
            break;
        }
    }
    if expected.is_some_and(|v| v > data.len())
        || (n == data.len() && expected.is_some_and(|v| n < v))
    {
        return respond(
            &mut stream,
            413,
            "application/json",
            "{\"error\":\"request too large\"}",
        );
    }
    let req = String::from_utf8_lossy(&data[..n]);
    let end = req.find("\r\n\r\n").unwrap_or(req.len());
    let head = &req[..end];
    let mut first = head.lines().next().unwrap_or("").split_whitespace();
    let method = first.next().unwrap_or("GET");
    let path = first.next().unwrap_or("/");
    let body = req.get(end + 4..).unwrap_or("");
    if !authentication_required && !development_request_allowed(method, path, head) {
        return respond(
            &mut stream,
            403,
            "application/json",
            "{\"error\":\"cross-origin request rejected\"}",
        );
    }
    if method == "GET" && path == "/api/events" {
        if !stream_authorized(head, &m, authentication_required) {
            return respond(
                &mut stream,
                401,
                "application/json",
                "{\"error\":\"unauthorized\"}",
            );
        }
        return stream_events(stream, &m);
    }
    if method == "GET" && path == "/api/v2/status" {
        let (status, body) = combined_status(head, &m, authentication_required, facade);
        return respond(&mut stream, status, "application/json", &body);
    }
    let (status, ctype, out) =
        route_with_options(method, path, head, body, &m, authentication_required);
    respond(&mut stream, status, ctype, &out)
}

fn combined_status(
    head: &str,
    manager: &Manager,
    auth: bool,
    facade: Option<&crate::combined::CombinedManagementFacade>,
) -> (u16, String) {
    if !stream_authorized(head, manager, auth) {
        return (401, "{\"error\":\"unauthorized\"}".into());
    }
    match facade {
        Some(facade) => (200, combined_snapshot_json(&facade.snapshot())),
        None => (404, "{\"error\":\"combined status unavailable\"}".into()),
    }
}

fn json_string(value: &str) -> String {
    let mut out = String::from("\"");
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if c <= '\u{1f}' => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}
fn optional<T: std::fmt::Display>(value: Option<T>) -> String {
    value
        .map(|v| v.to_string())
        .unwrap_or_else(|| "null".into())
}
fn optional_string(value: Option<&str>) -> String {
    value.map(json_string).unwrap_or_else(|| "null".into())
}
fn combined_snapshot_json(s: &crate::combined::CombinedManagementSnapshot) -> String {
    use crate::{
        combined::{ReconciliationState, XrayProcessState},
        default_worker::ConnectivityState,
        network_health::NetworkHealthState,
        serving::WorkerSubsystem,
    };
    let reconcile = match s.gateway.reconciliation {
        ReconciliationState::Unknown => "unknown",
        ReconciliationState::Succeeded => "succeeded",
        ReconciliationState::Failed => "failed",
        ReconciliationState::Stopped => "stopped",
    };
    let process = match s.gateway.xray_process {
        XrayProcessState::Unknown => "unknown",
        XrayProcessState::Stopped => "stopped",
        XrayProcessState::HandlePresent => "handle_present",
    };
    let pool = s
        .gateway
        .eligible_workers
        .as_ref()
        .map(|workers| {
            format!(
                "[{}]",
                workers
                    .iter()
                    .map(|w| format!(
                        "{{\"subsystem\":{},\"id\":{}}}",
                        json_string(match w.subsystem {
                            WorkerSubsystem::Default => "default",
                            WorkerSubsystem::Custom => "custom",
                        }),
                        json_string(&w.id)
                    ))
                    .collect::<Vec<_>>()
                    .join(",")
            )
        })
        .unwrap_or_else(|| "null".into());
    let listeners = s.configured_listeners.as_ref().map(|listeners| format!("[{}]", listeners.iter().map(|l| format!("{{\"protocol\":{},\"listen\":{},\"port_start\":{},\"port_end\":{},\"internal\":{},\"reachability\":\"unknown\"}}", json_string(l.protocol), json_string(&l.listen.to_string()), l.port_start, l.port_end, l.internal)).collect::<Vec<_>>().join(","))).unwrap_or_else(|| "null".into());
    let defaults = s.default_workers.iter().map(|entry| {
        let w = &entry.worker;
        let connectivity = match w.connectivity { ConnectivityState::Untested => "untested", ConnectivityState::Connected => "connected", ConnectivityState::Timeout => "timeout", ConnectivityState::ConnectionFailure => "connection_failure" };
        let history = w.measurements.iter().map(|m| format!("{{\"success\":{},\"latency_ms\":{}}}", m.success, optional(m.latency_ms))).collect::<Vec<_>>().join(",");
        format!("{{\"id\":{},\"transport\":{},\"configured_enabled\":{},\"effective_enabled\":{},\"state\":{},\"process_handle_present\":{},\"bootstrap_percent\":{},\"status_updated_at\":{},\"connectivity\":{},\"latency_ms\":{},\"last_success\":{},\"consecutive_failures\":{},\"ranking_score\":{},\"measurements\":[{}],\"adapter_ready\":{},\"restart_count\":{},\"last_restart_age_seconds\":{},\"restart_reason\":{},\"restart_pending\":{},\"restart_failures\":{},\"reconciled_eligibility\":{}}}",json_string(w.id),json_string(w.transport.id()),optional(w.configured_enabled),w.effective_enabled,json_string(w.state),w.process_handle_present,w.bootstrap_percent,w.status_updated_at,json_string(connectivity),optional(w.latency_ms),optional(w.last_success),w.consecutive_failures,optional(w.ranking_score),history,w.adapter_ready,w.restart_count,optional(w.last_restart_age_seconds),optional_string(w.restart_reason),w.restart_pending,w.restart_failures,optional(entry.reconciled_eligibility))
    }).collect::<Vec<_>>().join(",");
    let custom = s.custom_workers.as_ref().map(|workers| format!("[{}]", workers.iter().map(|entry| { let w=&entry.worker; format!("{{\"id\":{},\"role\":{},\"bridge_id\":{},\"process_handle_present\":{},\"bootstrap_percent\":{},\"connectivity\":{},\"latency_ms\":{},\"consecutive_failures\":{},\"reliability\":{},\"adapter_ready\":{},\"reconciled_eligibility\":{}}}",w.id,json_string(w.role),optional_string(w.bridge_id.as_deref()),w.process_handle_present,w.bootstrap_percent,json_string(w.connectivity),optional(w.latency_ms),w.consecutive_failures,json_string(w.reliability),optional(w.adapter_ready),optional(entry.reconciled_eligibility)) }).collect::<Vec<_>>().join(","))).unwrap_or_else(|| "null".into());
    let network = &s.direct_network_health;
    let state = match network.state {
        NetworkHealthState::Available => "available",
        NetworkHealthState::Degraded => "degraded",
        NetworkHealthState::Unavailable => "unavailable",
        NetworkHealthState::Unknown => "unknown",
        NetworkHealthState::Recovering => "recovering",
    };
    let metrics = &s.resources;
    format!("{{\"mode\":\"combined\",\"snapshot_atomic\":false,\"gateway\":{{\"observed_at\":{},\"reconciliation\":{},\"xray_process\":{},\"eligible_workers\":{},\"configured_listeners\":{}}},\"default_workers\":[{}],\"custom_workers\":{},\"direct_network_health\":{{\"scope\":\"direct_probe_destinations\",\"state\":{},\"consecutive_failures\":{},\"consecutive_successes\":{},\"generation\":{},\"last_transition_monotonic_ms\":{},\"probe_successes\":{},\"probe_failures\":{}}},\"resources\":{{\"cpu_percent\":{},\"cpu_scope\":{},\"memory_bytes\":{},\"memory_scope\":{}}}}}",optional(s.gateway.observed_at),json_string(reconcile),json_string(process),pool,listeners,defaults,custom,json_string(state),network.consecutive_failures,network.consecutive_successes,network.generation,optional((network.generation > 0).then_some(network.last_transition_ms)),network.last_round.succeeded,network.last_round.failed,optional(metrics.cpu_percent.filter(|v| v.is_finite())),optional_string(metrics.cpu_scope.map(|s| s.as_str())),optional(metrics.memory_bytes),optional_string(metrics.memory_scope.map(|s| s.as_str())))
}
fn stream_authorized(head: &str, m: &Manager, authentication_required: bool) -> bool {
    !authentication_required || authorization_token(head).is_some_and(|token| token == m.token())
}
fn development_request_allowed(method: &str, path: &str, head: &str) -> bool {
    let host = header_values(head, "host");
    if host.len() != 1 || !matches!(host[0].as_str(), "127.0.0.1:28782" | "localhost:28782") {
        return false;
    }
    let origins = header_values(head, "origin");
    if origins.len() > 1 {
        return false;
    }
    if let Some(origin) = origins.first() {
        let expected = format!("http://{}", host[0]);
        if origin != &expected {
            return false;
        }
    }
    let fetch_site = header_values(head, "sec-fetch-site");
    if fetch_site.len() > 1 {
        return false;
    }
    let is_api = path.starts_with("/api/");
    let state_changing = method != "GET" && method != "HEAD";
    if state_changing {
        return origins.len() == 1 && fetch_site.first().is_some_and(|site| site == "same-origin");
    }
    if is_api {
        return fetch_site.first().is_some_and(|site| site == "same-origin");
    }
    fetch_site
        .first()
        .is_none_or(|site| site == "none" || site == "same-origin")
}
fn header_values(head: &str, wanted: &str) -> Vec<String> {
    head.lines()
        .skip(1)
        .filter_map(|line| {
            let (name, value) = line.trim().split_once(':')?;
            name.trim()
                .eq_ignore_ascii_case(wanted)
                .then(|| value.trim().to_owned())
        })
        .collect()
}
fn snapshot(m: &Manager) -> (u64, String) {
    loop {
        let before = m.revision();
        let body = m.status_json();
        let after = m.revision();
        if before == after {
            return (after, body);
        }
    }
}
fn write_sse<W: Write>(writer: &mut W, event: &str, id: &str, data: &str) -> std::io::Result<()> {
    write!(writer, "id: {id}\nevent: {event}\ndata: {data}\n\n")?;
    writer.flush()
}
fn stream_events(mut stream: TcpStream, m: &Manager) -> std::io::Result<()> {
    stream.set_write_timeout(Some(std::time::Duration::from_secs(10)))?;
    stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream; charset=utf-8\r\nCache-Control: no-cache, no-store\r\nConnection: keep-alive\r\nX-Accel-Buffering: no\r\n\r\n")?;
    let (mut revision, body) = snapshot(m);
    let mut id = format!("{}:{revision}", m.stream_id());
    write_sse(&mut stream, "sync", &id, &body)?;
    loop {
        let next = m.wait_for_update(revision, std::time::Duration::from_secs(15));
        if next > revision {
            let (actual, body) = snapshot(m);
            revision = actual;
            id = format!("{}:{revision}", m.stream_id());
            write_sse(&mut stream, "state", &id, &body)?;
        } else {
            write_sse(&mut stream, "heartbeat", &id, "{}")?;
        }
    }
}
#[cfg(test)]
fn route(
    method: &str,
    path: &str,
    head: &str,
    body: &str,
    m: &Arc<Manager>,
) -> (u16, &'static str, String) {
    route_with_options(method, path, head, body, m, true)
}
fn route_with_options(
    method: &str,
    path: &str,
    head: &str,
    body: &str,
    m: &Arc<Manager>,
    authentication_required: bool,
) -> (u16, &'static str, String) {
    let authorized = !authentication_required
        || authorization_token(head).is_some_and(|token| token == m.token());
    if method == "GET" && path == "/" {
        let html = HTML.replace(
            "__CHETOR_AUTH_REQUIRED__",
            if authentication_required {
                "true"
            } else {
                "false"
            },
        );
        return (200, "text/html; charset=utf-8", html);
    }
    if method == "GET" {
        let asset = match path {
            "/assets/app.css" => Some(("text/css; charset=utf-8", APP_CSS)),
            "/assets/app.js" => Some(("text/javascript; charset=utf-8", APP_JS)),
            "/assets/bridge-selection.js" => {
                Some(("text/javascript; charset=utf-8", BRIDGE_SELECTION_JS))
            }
            "/assets/ui-utils.js" => Some(("text/javascript; charset=utf-8", UI_UTILS_JS)),
            _ => None,
        };
        if let Some((content_type, body)) = asset {
            return (200, content_type, body.to_string());
        }
    }
    if method == "POST" && path == "/api/login" {
        return if body.trim() == m.token() {
            (200, "application/json", "{\"ok\":true}".into())
        } else {
            (
                401,
                "application/json",
                "{\"error\":\"invalid management token\"}".into(),
            )
        };
    }
    if !authorized {
        return (
            401,
            "application/json",
            "{\"error\":\"unauthorized\"}".into(),
        );
    }
    match (method, path) {
        ("GET", "/api/status") => (200, "application/json", m.status_json()),
        ("POST", "/api/initialize") => match m.initialize_pool() {
            Ok(()) => (202, "application/json", "{\"initialized\":true}".into()),
            Err(_) => (
                409,
                "application/json",
                "{\"error\":\"worker pool initialization failed\"}".into(),
            ),
        },
        ("POST", "/api/refresh") => {
            let id = if body.trim().is_empty() {
                None
            } else {
                match body.trim().parse::<usize>() {
                    Ok(i) if (1..=m.serving_worker_count()).contains(&i) => Some(i),
                    _ => {
                        return (
                            400,
                            "application/json",
                            format!(
                                "{{\"error\":\"worker must be 1 through {}\"}}",
                                m.serving_worker_count()
                            ),
                        )
                    }
                }
            };
            m.refresh(id);
            (202, "application/json", "{\"queued\":true}".into())
        }
        ("POST", "/api/rotate") => {
            let id = match body.trim().parse::<usize>() {
                Ok(i) if (1..=m.serving_worker_count()).contains(&i) => i,
                _ => {
                    return (
                        400,
                        "application/json",
                        format!(
                            "{{\"error\":\"worker must be 1 through {}\"}}",
                            m.serving_worker_count()
                        ),
                    )
                }
            };
            m.rotate_worker(id);
            (202, "application/json", "{\"queued\":true}".into())
        }
        ("POST", "/api/settings") => match m.update_settings(body) {
            Ok(()) => (200, "application/json", "{\"ok\":true}".into()),
            Err(_) => (
                400,
                "application/json",
                "{\"error\":\"invalid settings\"}".into(),
            ),
        },
        ("POST", "/api/test-all") => {
            m.test_all();
            (202, "application/json", "{\"queued\":true}".into())
        }
        ("POST", "/api/tester-toggle") => {
            m.toggle_tester();
            (200, "application/json", "{\"ok\":true}".into())
        }
        ("POST", "/api/bridges") => match m.add_bridges(body) {
            Ok(n) => (
                200,
                "application/json",
                format!(
                    "{{\"added\":{},\"duplicate\":{},\"rejected\":{},\"invalid\":{}}}",
                    n.added, n.duplicate, n.rejected, n.invalid
                ),
            ),
            Err(_) => (
                400,
                "application/json",
                "{\"error\":\"invalid bridge input\"}".into(),
            ),
        },
        ("POST", "/api/remove") => match m.remove_bridge(body.trim()) {
            Ok(()) => (200, "application/json", "{\"ok\":true}".into()),
            Err(_) => (
                409,
                "application/json",
                "{\"error\":\"bridge cannot be removed or identifier invalid\"}".into(),
            ),
        },
        ("POST", "/api/remove-confirmed") => {
            match m.remove_bridge_with_confirmation(body.trim(), true) {
                Ok(()) => (200, "application/json", "{\"ok\":true}".into()),
                Err(_) => (
                    409,
                    "application/json",
                    "{\"error\":\"bridge cannot be removed or identifier invalid\"}".into(),
                ),
            }
        }
        ("POST", "/api/recover") => match m.recover_bridge(body) {
            Ok(()) => (200, "application/json", "{\"ok\":true}".into()),
            Err(_) => (
                400,
                "application/json",
                "{\"error\":\"bridge recovery rejected\"}".into(),
            ),
        },
        ("POST", "/api/test-selected") => {
            let ids = body
                .split(',')
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
                .collect::<Vec<_>>();
            match m.queue_tests(&ids) {
                Ok(n) => (202, "application/json", format!("{{\"queued\":{n}}}")),
                Err(_) => (
                    400,
                    "application/json",
                    "{\"error\":\"invalid selected bridges\"}".into(),
                ),
            }
        }
        ("POST", "/api/test") => match m.queue_test(body.trim()) {
            Ok(()) => (202, "application/json", "{\"queued\":true}".into()),
            Err(_) => (
                400,
                "application/json",
                "{\"error\":\"invalid bridge index\"}".into(),
            ),
        },
        _ => (404, "application/json", "{\"error\":\"not found\"}".into()),
    }
}
fn authorization_token<'a>(head: &'a str) -> Option<&'a str> {
    head.lines().skip(1).find_map(|line| {
        let (name, value) = line.split_once(':')?;
        if !name.trim().eq_ignore_ascii_case("authorization") {
            return None;
        }
        let mut parts = value.trim().splitn(2, char::is_whitespace);
        let scheme = parts.next()?;
        if !scheme.eq_ignore_ascii_case("bearer") {
            return None;
        }
        let token = parts.next()?.trim();
        (!token.is_empty()).then_some(token)
    })
}
fn respond(s: &mut TcpStream, status: u16, ctype: &str, body: &str) -> std::io::Result<()> {
    write!(s,"HTTP/1.1 {status} {}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n{body}",if status==200{"OK"}else if status==202{"Accepted"}else if status==401{"Unauthorized"}else if status==409{"Conflict"}else if status==400{"Bad Request"}else if status==413{"Payload Too Large"}else{"Not Found"},body.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, time::Duration};

    #[test]
    fn combined_status_authentication_schema_redaction_and_concurrent_reads() {
        let manager = manager();
        let facade = crate::combined::CombinedManagementFacade::test_facade(Arc::clone(&manager));
        let auth = format!(
            "GET /api/v2/status HTTP/1.1\r\nAuthorization: Bearer {}\r\n\r\n",
            manager.token()
        );
        assert_eq!(combined_status("", &manager, true, Some(&facade)).0, 401);
        assert_eq!(
            combined_status(
                "GET /api/v2/status HTTP/1.1\r\nAuthorization: Bearer invalid\r\n",
                &manager,
                true,
                Some(&facade)
            )
            .0,
            401
        );
        assert_eq!(combined_status(&auth, &manager, true, None).0, 404);
        let (code, json) = combined_status(&auth, &manager, true, Some(&facade));
        assert_eq!(code, 200);
        assert!(json.contains("\"eligible_workers\":null"));
        assert!(json.contains("\"reconciled_eligibility\":false"));
        assert!(json.contains("\"configured_listeners\":null"));
        assert!(json.contains("\"cpu_scope\":"));
        assert!(json.contains("\"memory_scope\":"));
        assert!(!json.contains(manager.token()));
        assert!(!json.contains("cert=one"));
        assert!(!json.contains("one.example"));
        let threads: Vec<_> = (0..4)
            .map(|_| {
                let manager = Arc::clone(&manager);
                let facade = facade.clone();
                let auth = auth.clone();
                std::thread::spawn(move || {
                    for _ in 0..50 {
                        assert_eq!(combined_status(&auth, &manager, true, Some(&facade)).0, 200);
                    }
                })
            })
            .collect();
        for thread in threads {
            thread.join().unwrap();
        }
        assert!(route("GET", "/api/status", &auth, "", &manager)
            .1
            .contains("application/json"));
    }

    #[test]
    fn combined_status_http_has_json_and_no_store() {
        let manager = manager();
        let facade = crate::combined::CombinedManagementFacade::test_facade(Arc::clone(&manager));
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let token = manager.token().to_string();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            handle_with_facade(stream, manager, true, Some(&facade)).unwrap();
        });
        let mut client = TcpStream::connect(address).unwrap();
        write!(
            client,
            "GET /api/v2/status HTTP/1.1\r\nAuthorization: Bearer {token}\r\n\r\n"
        )
        .unwrap();
        let mut response = String::new();
        client.read_to_string(&mut response).unwrap();
        server.join().unwrap();
        assert!(response.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(response.contains("Content-Type: application/json\r\n"));
        assert!(response.contains("Cache-Control: no-store\r\n"));
        assert!(response.contains("\"mode\":\"combined\""));
    }

    #[test]
    fn combined_json_distinguishes_empty_pool_and_escapes_control_characters() {
        let manager = manager();
        let facade = crate::combined::CombinedManagementFacade::test_facade(manager);
        let mut snapshot = facade.snapshot();
        snapshot.gateway.eligible_workers = Some(Vec::new());
        snapshot.gateway.reconciliation = crate::combined::ReconciliationState::Succeeded;
        let json = combined_snapshot_json(&snapshot);
        assert!(json.contains("\"eligible_workers\":[]"));
        assert!(json.contains("\"reconciliation\":\"succeeded\""));
        assert_eq!(
            json_string("a\n\"\\\u{0001}"),
            "\"a\\u000a\\\"\\\\\\u0001\""
        );
    }

    fn manager() -> Arc<Manager> {
        let root = std::env::temp_dir().join(format!(
            "chetor-api-auth-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(root.join("config")).unwrap();
        fs::write(
            root.join("config/bridges.txt"),
            "obfs4 one.example:443 cert=one\nobfs4 two.example:443 cert=two\nwebtunnel three.example:443 url=https://three.example/\nobfs4 four.example:443 cert=four\n",
        )
        .unwrap();
        Arc::new(Manager::load(root).unwrap())
    }

    fn empty_manager() -> Arc<Manager> {
        let root = std::env::temp_dir().join(format!(
            "chetor-api-empty-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(root.join("config")).unwrap();
        fs::write(root.join("config/bridges.txt"), "").unwrap();
        Arc::new(Manager::load(root).unwrap())
    }

    #[test]
    fn empty_inventory_dashboard_imports_and_requires_authenticated_pool_initialization() {
        let m = empty_manager();
        assert!(m
            .status_json()
            .contains("\"pool_state\":\"setup-required\""));
        assert_eq!(
            request_status(&m, "POST /api/initialize HTTP/1.1\r\n\r\n"),
            401
        );
        let (status, _, _) = route(
            "POST",
            "/api/initialize",
            &format!(
                "POST /api/initialize HTTP/1.1\r\nAuthorization: Bearer {}\r\n\r\n",
                m.token()
            ),
            "",
            &m,
        );
        assert_eq!(status, 202);
        m.shutdown();
        let (status, _, result) = route(
            "POST", "/api/bridges",
            &format!("POST /api/bridges HTTP/1.1\r\nAuthorization: Bearer {}\r\n\r\n", m.token()),
            "obfs4 a.example:443 cert=a\nobfs4 b.example:443 cert=b\nwebtunnel c.example:443 url=https://c.example/\nobfs4 d.example:443 cert=d",
            &m,
        );
        assert_eq!(status, 200);
        assert!(result.contains("\"added\":4"));
        assert!(m.status_json().contains("\"pool_state\":\"ready\""));
        assert!(m.status_json().contains("\"pool_can_initialize\":true"));
        fs::remove_dir_all(&m.root).unwrap();
    }

    #[test]
    fn custom_worker_actions_reject_ids_outside_configured_serving_range() {
        let m = empty_manager();
        let root = m.root.clone();
        m.update_settings("custom_serving_workers=1\ncustom_tester_workers=0")
            .unwrap();
        assert_eq!(m.serving_worker_count(), 4, "count applies after restart");
        m.shutdown();
        let m = Arc::new(Manager::load(root.clone()).unwrap());
        assert_eq!(m.serving_worker_count(), 1);
        let (status, _, body) = route(
            "POST",
            "/api/rotate",
            &format!(
                "POST /api/rotate HTTP/1.1\r\nAuthorization: Bearer {}\r\n\r\n",
                m.token()
            ),
            "2",
            &m,
        );
        assert_eq!(status, 400);
        assert!(body.contains("worker must be 1 through 1"));
        m.shutdown();
        fs::remove_dir_all(&m.root).unwrap();
    }

    fn request(manager: &Arc<Manager>, request: &str) -> (u16, String) {
        let (head, body) = request.split_once("\r\n\r\n").unwrap_or((request, ""));
        let mut first = head.lines().next().unwrap().split_whitespace();
        let method = first.next().unwrap();
        let path = first.next().unwrap();
        let (status, _, output) = route(method, path, head, body, manager);
        (status, output)
    }

    #[test]
    fn root_is_public_and_serves_login_only() {
        let m = manager();
        let (status, html) = request(&m, "GET / HTTP/1.1\r\nHost: localhost\r\n\r\n");
        assert_eq!(status, 200);
        assert!(html.contains("id=\"login-form\""));
        assert!(html.contains("Management token"));
        assert!(html.contains("data-view=\"settings\""));
        assert!(html.contains("/assets/app.js"));
        assert!(html.contains("/assets/app.css"));
        assert!(!html.contains("localStorage"));
        assert!(!html.contains("prompt("));
        assert!(html.contains("id=\"view-root\""));
        fs::remove_dir_all(&m.root).unwrap();
    }

    #[test]
    fn static_frontend_assets_are_public_but_operational_data_remains_protected() {
        let m = manager();
        for (path, expected) in [
            ("/assets/app.css", "--purple"),
            ("/assets/app.js", "connectLive"),
            ("/assets/bridge-selection.js", "reconcile"),
            ("/assets/ui-utils.js", "validateSettings"),
        ] {
            let (status, _, body) = route("GET", path, "GET / HTTP/1.1\r\n\r\n", "", &m);
            assert_eq!(status, 200, "{path}");
            assert!(body.contains(expected), "{path}");
        }
        assert_eq!(request_status(&m, "GET /api/status HTTP/1.1\r\n\r\n"), 401);
        fs::remove_dir_all(&m.root).unwrap();
    }

    #[test]
    fn management_api_rejects_missing_and_invalid_credentials_without_actions() {
        let m = manager();
        let (status, _) = request(&m, "GET /api/status HTTP/1.1\r\nHost: localhost\r\n\r\n");
        assert_eq!(status, 401);
        let (status, _) = request(
            &m,
            "POST /api/test-all HTTP/1.1\r\nHost: localhost\r\nContent-Length: 0\r\n\r\n",
        );
        assert_eq!(status, 401);
        assert!(m.status_json().contains("\"tester_queue\":4"));
        let (status, body) = request(
            &m,
            "POST /api/login HTTP/1.1\r\nHost: localhost\r\nContent-Length: 5\r\n\r\nwrong",
        );
        assert_eq!(status, 401);
        assert!(body.contains("invalid management token"));
        fs::remove_dir_all(&m.root).unwrap();
    }

    #[test]
    fn authless_mode_defaults_on_and_container_mode_requires_explicit_opt_in() {
        let local = "127.0.0.1:28780";
        assert!(authentication_required("", "development", "", local));
        assert!(authentication_required("true", "development", "", local));
        assert!(!authentication_required("false", "development", "", local));
        assert!(authentication_required("false", "", "true", local));
        assert!(authentication_required(
            "false",
            "production",
            "true",
            local
        ));
        assert!(authentication_required(
            "false",
            "development",
            "",
            "0.0.0.0:28780"
        ));
        assert!(authentication_required(
            "false",
            "development",
            "",
            "192.168.1.4:28780"
        ));
        assert!(authentication_required(
            "false",
            "development",
            "",
            "[::]:28780"
        ));
        assert!(!authentication_required(
            "false",
            "development",
            "true",
            "0.0.0.0:28780"
        ));
        assert!(authentication_required(
            "false",
            "development",
            "true",
            "0.0.0.0:28781"
        ));
        assert!(authentication_required(
            "false",
            "development",
            "false",
            "0.0.0.0:28780"
        ));
    }

    #[test]
    fn production_auth_stays_required_for_status_actions_and_sse() {
        let m = manager();
        let auth_required =
            authentication_required("false", "production", "true", "127.0.0.1:28780");
        assert!(auth_required);
        let request = "GET /api/status HTTP/1.1\r\nHost: localhost\r\n\r\n";
        assert_eq!(request_status(&m, request), 401);
        assert!(!stream_authorized(
            "GET /api/events HTTP/1.1\r\n\r\n",
            &m,
            auth_required
        ));
        let (status, _, _) = route_with_options(
            "POST",
            "/api/tester-toggle",
            "POST /api/tester-toggle HTTP/1.1\r\n\r\n",
            "",
            &m,
            auth_required,
        );
        assert_eq!(status, 401);
        assert!(m.status_json().contains("\"tester_paused\":false"));
        fs::remove_dir_all(&m.root).unwrap();
    }

    #[test]
    fn configured_loopback_development_authless_mode_loads_ui_status_sse_and_actions() {
        let m = manager();
        assert!(!authentication_required(
            "false",
            "development",
            "",
            "127.0.0.1:28780"
        ));
        let same_origin = "GET /api/status HTTP/1.1\r\nHost: 127.0.0.1:28782\r\nOrigin: http://127.0.0.1:28782\r\nSec-Fetch-Site: same-origin\r\n\r\n";
        let (status, _, html) =
            route_with_options("GET", "/", "GET / HTTP/1.1\r\n\r\n", "", &m, false);
        assert_eq!(status, 200);
        assert!(html.contains("window.ChetorAuthenticationRequired = false"));
        assert!(html.contains("classList.add('authless-dev')"));
        assert!(stream_authorized(same_origin, &m, false));
        let (status, _, body) =
            route_with_options("GET", "/api/status", same_origin, "", &m, false);
        assert_eq!(status, 200);
        assert!(body.contains("\"workers\""));
        let (status, _, _) = route_with_options(
            "POST",
            "/api/tester-toggle",
            "POST /api/tester-toggle HTTP/1.1\r\nHost: 127.0.0.1:28782\r\nOrigin: http://127.0.0.1:28782\r\nSec-Fetch-Site: same-origin\r\n\r\n",
            "",
            &m,
            false,
        );
        assert_eq!(status, 200);
        assert!(m.status_json().contains("\"tester_paused\":true"));
        fs::remove_dir_all(&m.root).unwrap();
    }

    #[test]
    fn token_free_mode_rejects_cross_origin_and_unexpected_hosts() {
        assert!(!development_request_allowed("POST", "/api/refresh", "POST /api/refresh HTTP/1.1\r\nHost: 127.0.0.1:28782\r\nOrigin: http://evil.example\r\nSec-Fetch-Site: cross-site\r\n\r\n"));
        assert!(!development_request_allowed("POST", "/api/refresh", "POST /api/refresh HTTP/1.1\r\nHost: evil.example\r\nOrigin: http://127.0.0.1:28782\r\nSec-Fetch-Site: same-origin\r\n\r\n"));
        assert!(!development_request_allowed("POST", "/api/refresh", "POST /api/refresh HTTP/1.1\r\nHost: 127.0.0.1:28782\r\nOrigin: http://127.0.0.1:28782\r\nSec-Fetch-Site: cross-site\r\n\r\n"));
        assert!(!development_request_allowed("POST", "/api/refresh", "POST /api/refresh HTTP/1.1\r\nHost: localhost:28782\r\nOrigin: http://127.0.0.1:28782\r\nSec-Fetch-Site: same-origin\r\n\r\n"));
        assert!(!development_request_allowed("POST", "/api/refresh", "POST /api/refresh HTTP/1.1\r\nHost: 127.0.0.1:28782\r\nOrigin: http://127.0.0.1:28782\r\nOrigin: http://127.0.0.1:28782\r\nSec-Fetch-Site: same-origin\r\n\r\n"));
        assert!(development_request_allowed("POST", "/api/refresh", "POST /api/refresh HTTP/1.1\r\nHost: 127.0.0.1:28782\r\nOrigin: http://127.0.0.1:28782\r\nSec-Fetch-Site: same-origin\r\n\r\n"));
        assert!(!development_request_allowed(
            "GET",
            "/api/status",
            "GET /api/status HTTP/1.1\r\nHost: 127.0.0.1:28782\r\n\r\n"
        ));
        assert!(development_request_allowed(
            "GET",
            "/api/status",
            "GET /api/status HTTP/1.1\r\nHost: 127.0.0.1:28782\r\nSec-Fetch-Site: same-origin\r\n\r\n"
        ));
        assert!(development_request_allowed(
            "GET",
            "/",
            "GET / HTTP/1.1\r\nHost: 127.0.0.1:28782\r\n\r\n"
        ));
        assert!(development_request_allowed(
            "GET",
            "/",
            "GET / HTTP/1.1\r\nHost: 127.0.0.1:28782\r\nSec-Fetch-Site: none\r\n\r\n"
        ));
        assert!(!development_request_allowed(
            "GET",
            "/api/status",
            "GET /api/status HTTP/1.1\r\nHost: 127.0.0.1:28782\r\nOrigin: http://127.0.0.1:28782\r\nSec-Fetch-Site: none\r\n\r\n"
        ));
    }

    fn request_status(m: &Arc<Manager>, request: &str) -> u16 {
        let (head, body) = request.split_once("\r\n\r\n").unwrap();
        let (status, _, _) = route("GET", "/api/status", head, body, m);
        status
    }

    #[test]
    fn valid_login_and_case_insensitive_bearer_header_authorize_status() {
        let m = manager();
        let token = m.token().to_owned();
        let (status, _) = request(
            &m,
            &format!(
                "POST /api/login HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\n\r\n{token}",
                token.len()
            ),
        );
        assert_eq!(status, 200);
        let (status, body) = request(
            &m,
            &format!(
                "GET /api/status HTTP/1.1\r\naUtHoRiZaTiOn: bEaReR {token}\r\nHost: localhost\r\n\r\n"
            ),
        );
        assert_eq!(status, 200);
        assert!(body.contains("\"workers\""));
        fs::remove_dir_all(&m.root).unwrap();
    }

    #[test]
    fn cli_keeps_sending_authenticated_bearer_requests() {
        let m = manager();
        let token = m.token().to_owned();
        let request = cli_request_bytes("GET", "/api/status", "", &token);
        assert_eq!(authorization_token(&request), Some(token.as_str()));
        fs::remove_dir_all(&m.root).unwrap();
    }

    #[test]
    fn event_stream_requires_bearer_header_and_never_accepts_url_credentials() {
        let m = manager();
        assert!(!stream_authorized(
            "GET /api/events HTTP/1.1\r\n\r\n",
            &m,
            true
        ));
        assert!(!stream_authorized(
            "GET /api/events?token=secret HTTP/1.1\r\n\r\n",
            &m,
            true
        ));
        assert!(!stream_authorized(
            "GET /api/events HTTP/1.1\r\nAuthorization: Bearer bad\r\n\r\n",
            &m,
            true
        ));
        let request = format!(
            "GET /api/events HTTP/1.1\r\n aUtHoRiZaTiOn: bEaReR {}\r\n\r\n",
            m.token()
        );
        assert!(stream_authorized(&request, &m, true));
        fs::remove_dir_all(&m.root).unwrap();
    }

    #[test]
    fn reconnect_always_gets_full_sync_after_disconnect() {
        let m = manager();
        let (revision, first) = snapshot(&m);
        assert!(first.contains("\"workers\""));
        assert!(first.contains("\"stream_id\""));
        m.publish_update();
        let (next_revision, reconnect) = snapshot(&m);
        assert!(next_revision > revision);
        assert!(reconnect.contains("\"workers\""));
        assert!(reconnect.contains(m.stream_id()));
        let mut frame = Vec::new();
        write_sse(&mut frame, "sync", "session:1", &reconnect).unwrap();
        assert!(String::from_utf8(frame)
            .unwrap()
            .starts_with("id: session:1\nevent: sync\ndata: {"));
        fs::remove_dir_all(&m.root).unwrap();
    }

    #[test]
    fn event_stream_write_failure_ends_stream_cleanly() {
        struct Closed;
        impl Write for Closed {
            fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
                Err(std::io::ErrorKind::BrokenPipe.into())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        assert_eq!(
            write_sse(&mut Closed, "state", "session:1", "{} ")
                .unwrap_err()
                .kind(),
            std::io::ErrorKind::BrokenPipe
        );
    }

    #[test]
    fn manager_waiters_wake_on_state_change_and_survive_timeout() {
        let m = manager();
        assert_eq!(m.wait_for_update(0, Duration::from_millis(1)), 0);
        m.publish_update();
        assert_eq!(m.wait_for_update(0, Duration::from_secs(1)), 1);
        fs::remove_dir_all(&m.root).unwrap();
    }
}
