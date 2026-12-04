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
    if method == "POST" && (path == "/api/web/login" || path == "/api/web/logout") {
        if !browser_mutation_allowed(head) {
            return respond(
                &mut stream,
                403,
                "application/json",
                "{\"error\":\"request rejected\"}",
            );
        }
        if path == "/api/web/logout" {
            if let Some(session) = session_cookie(head) {
                m.web_auth.logout(session);
            }
            return respond_session(
                &mut stream,
                200,
                "{\"ok\":true}",
                "__Host-chetor=; Path=/; Max-Age=0; Secure; HttpOnly; SameSite=Strict",
            );
        }
        let Some((username, password)) = body.split_once('\n') else {
            return respond(
                &mut stream,
                400,
                "application/json",
                "{\"error\":\"invalid credentials\"}",
            );
        };
        return match m.web_auth.login(username.trim(), password.trim_end_matches('\r')) {
            Ok(session) => respond_session(&mut stream, 200, "{\"ok\":true}", &format!("__Host-chetor={session}; Path=/; Max-Age=28800; Secure; HttpOnly; SameSite=Strict")),
            Err(crate::web_auth::LoginError::RateLimited) => respond(&mut stream, 429, "application/json", "{\"error\":\"try again later\"}"),
            Err(_) => respond(&mut stream, 401, "application/json", "{\"error\":\"invalid credentials\"}"),
        };
    }
    if method != "GET"
        && method != "HEAD"
        && !authorization_token(head).is_some_and(|token| token == m.token())
        && session_cookie(head).is_some()
        && !browser_mutation_allowed(head)
    {
        return respond(
            &mut stream,
            403,
            "application/json",
            "{\"error\":\"request rejected\"}",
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
        return stream_events(stream, &m, session_cookie(head).map(str::to_owned));
    }
    if method == "GET" && path == "/api/v2/events" {
        if !stream_authorized(head, &m, authentication_required) {
            return respond(
                &mut stream,
                401,
                "application/json",
                "{\"error\":\"unauthorized\"}",
            );
        }
        let Some(facade) = facade else {
            return respond(
                &mut stream,
                404,
                "application/json",
                "{\"error\":\"combined events unavailable\"}",
            );
        };
        let Some(_slot) = CombinedSubscription::acquire(Arc::clone(&facade.subscriptions)) else {
            return respond(
                &mut stream,
                503,
                "application/json",
                "{\"error\":\"subscription limit reached\"}",
            );
        };
        return stream_combined_events_inner(
            stream,
            &m,
            facade,
            || facade.snapshot(),
            session_cookie(head).map(str::to_owned),
        );
    }
    if (path == "/api/v2/vless" && (method == "GET" || method == "POST"))
        || (path == "/api/v2/vless/rotate" && method == "POST")
    {
        let (status, body) = combined_vless(
            method,
            path,
            head,
            body,
            &m,
            authentication_required,
            facade,
        );
        return respond(&mut stream, status, "application/json", &body);
    }
    if method == "GET" && path == "/api/v2/diagnostics" {
        let (status, body) = combined_diagnostics(head, &m, authentication_required, facade);
        return respond(&mut stream, status, "application/json", &body);
    }
    if path == "/api/v2/settings" && (method == "GET" || method == "POST") {
        let (status, body) =
            combined_settings(method, head, body, &m, authentication_required, facade);
        return respond(&mut stream, status, "application/json", &body);
    }
    if method == "POST" && path.starts_with("/api/v2/default-workers/") {
        let (status, body) = combined_power(head, &m, authentication_required, facade, path, body);
        return respond(&mut stream, status, "application/json", &body);
    }
    if method == "GET" && path == "/api/v2/status" {
        let (status, body) = combined_status(head, &m, authentication_required, facade);
        return respond(&mut stream, status, "application/json", &body);
    }
    let (status, ctype, out) =
        route_with_options(method, path, head, body, &m, authentication_required);
    respond(&mut stream, status, ctype, &out)
}

const COMBINED_SUBSCRIPTION_LIMIT: usize = 16;
struct CombinedSubscription(Arc<std::sync::atomic::AtomicUsize>);
impl CombinedSubscription {
    fn acquire(count: Arc<std::sync::atomic::AtomicUsize>) -> Option<Self> {
        use std::sync::atomic::Ordering;
        let mut current = count.load(Ordering::Acquire);
        loop {
            if current >= COMBINED_SUBSCRIPTION_LIMIT {
                return None;
            }
            match count.compare_exchange_weak(
                current,
                current + 1,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => break,
                Err(actual) => current = actual,
            }
        }
        Some(Self(count))
    }
}
impl Drop for CombinedSubscription {
    fn drop(&mut self) {
        self.0.fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
    }
}

#[cfg(test)]
fn stream_combined_events(
    stream: TcpStream,
    manager: &Manager,
    facade: &crate::combined::CombinedManagementFacade,
) -> std::io::Result<()> {
    stream_combined_events_inner(stream, manager, facade, || facade.snapshot(), None)
}

#[cfg(test)]
fn stream_combined_events_with_hook(
    stream: TcpStream,
    manager: &Manager,
    facade: &crate::combined::CombinedManagementFacade,
    after_initial_revision: impl FnOnce(),
) -> std::io::Result<()> {
    stream_combined_events_inner(
        stream,
        manager,
        facade,
        || facade.snapshot_with_hook(after_initial_revision),
        None,
    )
}

fn stream_combined_events_inner(
    mut stream: TcpStream,
    manager: &Manager,
    facade: &crate::combined::CombinedManagementFacade,
    initial_snapshot: impl FnOnce() -> crate::combined::CombinedManagementSnapshot,
    session: Option<String>,
) -> std::io::Result<()> {
    use crate::revision::WaitResult;
    use std::time::Duration;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream; charset=utf-8\r\nCache-Control: no-store\r\nConnection: keep-alive\r\nX-Accel-Buffering: no\r\n\r\n")?;
    let mut revision = facade.notifier.revision();
    let body = combined_snapshot_json(&initial_snapshot());
    write_sse(
        &mut stream,
        "sync",
        &format!("{}:{revision}", manager.stream_id()),
        &body,
    )?;
    loop {
        if session
            .as_deref()
            .is_some_and(|id| !manager.web_auth.authorized(id))
        {
            return Ok(());
        }
        match facade
            .notifier
            .wait_after(revision, Duration::from_secs(15))
        {
            WaitResult::Shutdown(_) => return Ok(()),
            WaitResult::TimedOut(_) => {
                stream.write_all(b": keepalive\n\n")?;
                stream.flush()?;
            }
            WaitResult::Changed(_) => {
                if session
                    .as_deref()
                    .is_some_and(|id| !manager.web_auth.authorized(id))
                {
                    return Ok(());
                }
                std::thread::sleep(Duration::from_millis(250));
                if matches!(
                    facade.notifier.wait_after(0, Duration::ZERO),
                    WaitResult::Shutdown(_)
                ) {
                    return Ok(());
                }
                revision = facade.notifier.revision();
                let body = combined_snapshot_json(&facade.snapshot());
                write_sse(
                    &mut stream,
                    "state",
                    &format!("{}:{revision}", manager.stream_id()),
                    &body,
                )?;
            }
        }
    }
}

fn combined_vless(
    method: &str,
    path: &str,
    head: &str,
    body: &str,
    manager: &Manager,
    _auth: bool,
    facade: Option<&crate::combined::CombinedManagementFacade>,
) -> (u16, String) {
    if !stream_authorized(head, manager, true) {
        return (401, "{\"error\":\"unauthorized\"}".into());
    }
    let Some(facade) = facade else {
        return (404, "{\"error\":\"combined gateway unavailable\"}".into());
    };
    if path == "/api/v2/vless/rotate" {
        let request = match crate::vless::parse_unique(body.as_bytes()) {
            Ok(value) => value,
            Err(_) => return (400, "{\"error\":\"invalid request\"}".into()),
        };
        if request.as_object().is_none_or(|o| {
            o.len() != 1 || o.get("confirm") != Some(&serde_json::Value::Bool(true))
        }) {
            return (400, "{\"error\":\"explicit confirmation required\"}".into());
        }
        return match facade.rotate_vless() {
            Ok(()) => (200, "{\"rotated\":true}".into()),
            Err(message) => (503, format!("{{\"error\":{}}}", json_string(message))),
        };
    }
    let request = if method == "GET" {
        serde_json::json!({})
    } else {
        match crate::vless::parse_unique(body.as_bytes()) {
            Ok(value) => value,
            Err(_) => return (400, "{\"error\":\"invalid request\"}".into()),
        }
    };
    match facade.vless_client(&request) {
        Ok(value) => (200, value.to_string()),
        Err(message) if message.starts_with("invalid") => {
            (400, format!("{{\"error\":{}}}", json_string(message)))
        }
        Err(message) => (503, format!("{{\"error\":{}}}", json_string(message))),
    }
}

fn combined_diagnostics(
    head: &str,
    manager: &Manager,
    auth: bool,
    facade: Option<&crate::combined::CombinedManagementFacade>,
) -> (u16, String) {
    if !stream_authorized(head, manager, auth) {
        return (401, "{\"error\":\"unauthorized\"}".into());
    }
    let Some(facade) = facade else {
        return (
            404,
            "{\"error\":\"combined diagnostics unavailable\"}".into(),
        );
    };
    let events = facade.notifier.diagnostics.snapshot();
    let events = events
        .iter()
        .map(|event| {
            format!(
                "{{\"timestamp\":{},\"source\":{},\"worker\":{},\"category\":{},\"detail\":{}}}",
                optional(event.timestamp),
                json_string(event.source),
                optional_string(event.worker.as_deref()),
                json_string(event.category),
                json_string(event.detail)
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    (200, format!("{{\"events\":[{events}]}}"))
}

fn combined_settings(
    method: &str,
    head: &str,
    body: &str,
    manager: &Manager,
    auth: bool,
    facade: Option<&crate::combined::CombinedManagementFacade>,
) -> (u16, String) {
    if !stream_authorized(head, manager, auth) {
        return (401, "{\"error\":\"unauthorized\"}".into());
    }
    let Some(facade) = facade else {
        return (404, "{\"error\":\"combined settings unavailable\"}".into());
    };
    if method == "POST" {
        // Power must pass through the worker lifecycle, not the general settings writer.
        if body.trim().is_empty()
            || body.lines().any(|line| {
                let Some((key, _)) = line.split_once('=') else {
                    return true;
                };
                key.trim().starts_with("default_worker_") || key.trim().is_empty()
            })
        {
            return (400, "{\"error\":\"invalid settings input\"}".into());
        }
        let Some((mut candidate, _, _, _)) = facade.settings_snapshot() else {
            return (503, "{\"error\":\"settings unavailable\"}".into());
        };
        if candidate.update(body).is_err() {
            return (400, "{\"error\":\"invalid settings input\"}".into());
        }
        if facade.update_settings(body).is_err() {
            return (
                503,
                "{\"error\":\"settings update failed\",\"application_status\":\"unknown\"}".into(),
            );
        }
    }
    let Some((configured, live, initial_custom, initial_default)) = facade.settings_snapshot()
    else {
        return (503, "{\"error\":\"settings unavailable\"}".into());
    };
    let parse = |settings: &crate::config::Settings| -> std::collections::BTreeMap<String, String> {
        settings
            .as_toml()
            .lines()
            .filter_map(|line| {
                let (key, value) = line.split_once('=')?;
                Some((
                    key.trim().to_owned(),
                    value.trim().trim_matches('"').to_owned(),
                ))
            })
            .collect()
    };
    let (configured, live, initial_custom, initial_default) = (
        parse(&configured),
        parse(&live),
        parse(&initial_custom),
        parse(&initial_default),
    );
    let mut fields = Vec::new();
    for (key, value) in configured
        .iter()
        .filter(|(k, _)| !k.starts_with("default_worker_"))
    {
        let custom_fixed = matches!(
            key.as_str(),
            "custom_serving_workers"
                | "custom_tester_workers"
                | "dns_query_timeout_seconds"
                | "dns_resolution_timeout_seconds"
                | "tor_socks_connect_timeout_seconds"
                | "tor_socks_handshake_timeout_seconds"
        );
        let default_fixed = matches!(
            key.as_str(),
            "failure_threshold"
                | "restart_cooldown_seconds"
                | "dns_query_timeout_seconds"
                | "dns_resolution_timeout_seconds"
                | "tor_socks_connect_timeout_seconds"
                | "tor_socks_handshake_timeout_seconds"
                | "worker_connectivity_probe_timeout_seconds"
        );
        let uncertain = matches!(key.as_str(), "selection_strategy" | "network_identity_id");
        let custom_value = if uncertain || key == "restart_cooldown_seconds" {
            None
        } else if custom_fixed {
            initial_custom.get(key)
        } else {
            live.get(key)
        };
        let default_value = if default_fixed {
            initial_default.get(key)
        } else {
            None
        };
        let restart_required = if uncertain {
            "null"
        } else if (custom_fixed && custom_value != Some(value))
            || (default_fixed && default_value != Some(value))
        {
            "true"
        } else {
            "false"
        };
        fields.push(format!("{}:{{\"configured\":{},\"effective_custom\":{},\"effective_default\":{},\"restart_required\":{}}}", json_string(key), json_string(value), optional_string(custom_value.map(String::as_str)), optional_string(default_value.map(String::as_str)), restart_required));
    }
    (200, format!("{{\"settings\":{{{}}}}}", fields.join(",")))
}

fn combined_power(
    head: &str,
    manager: &Manager,
    auth: bool,
    facade: Option<&crate::combined::CombinedManagementFacade>,
    path: &str,
    body: &str,
) -> (u16, String) {
    if !stream_authorized(head, manager, auth) {
        return (401, "{\"error\":\"unauthorized\"}".into());
    }
    let Some(facade) = facade else {
        return (404, "{\"error\":\"combined control unavailable\"}".into());
    };
    let Some(id) = path
        .strip_prefix("/api/v2/default-workers/")
        .and_then(|p| p.strip_suffix("/power"))
    else {
        return (404, "{\"error\":\"not found\"}".into());
    };
    if !["direct", "obfs4", "snowflake", "snowflake-amp", "meek"].contains(&id) {
        return (404, "{\"error\":\"unknown worker\"}".into());
    }
    let enabled = match body.trim() {
        "true" => true,
        "false" => false,
        _ => return (400, "{\"error\":\"expected boolean\"}".into()),
    };
    match facade.set_default_power(id, enabled) {
        Ok(()) => (200, "{\"ok\":true}".into()),
        Err(error) if error.starts_with("power preference saved; runtime application failed:") => (
            503,
            "{\"error\":\"runtime application failed\",\"preference_saved\":true}".into(),
        ),
        Err(_) => (
            503,
            "{\"error\":\"power update failed\",\"preference_saved\":null}".into(),
        ),
    }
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
    !authentication_required
        || authorization_token(head).is_some_and(|token| token == m.token())
        || session_cookie(head).is_some_and(|id| m.web_auth.authorized(id))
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
fn stream_events(
    mut stream: TcpStream,
    m: &Manager,
    session: Option<String>,
) -> std::io::Result<()> {
    stream.set_write_timeout(Some(std::time::Duration::from_secs(10)))?;
    stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream; charset=utf-8\r\nCache-Control: no-cache, no-store\r\nConnection: keep-alive\r\nX-Accel-Buffering: no\r\n\r\n")?;
    let (mut revision, body) = snapshot(m);
    let mut id = format!("{}:{revision}", m.stream_id());
    write_sse(&mut stream, "sync", &id, &body)?;
    loop {
        if session
            .as_deref()
            .is_some_and(|id| !m.web_auth.authorized(id))
        {
            return Ok(());
        }
        let next = m.wait_for_update(revision, std::time::Duration::from_secs(15));
        if session
            .as_deref()
            .is_some_and(|id| !m.web_auth.authorized(id))
        {
            return Ok(());
        }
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
    let authorized = stream_authorized(head, m, authentication_required);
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
fn session_cookie(head: &str) -> Option<&str> {
    let mut result = None;
    for line in head.lines().skip(1) {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        if !name.trim().eq_ignore_ascii_case("cookie") {
            continue;
        }
        for cookie in value.split(';') {
            if let Some(("__Host-chetor", value)) = cookie.trim().split_once('=') {
                if result.is_some() {
                    return None;
                }
                result = Some(value);
            }
        }
    }
    result
}
fn browser_mutation_allowed(head: &str) -> bool {
    let hosts = header_values(head, "host");
    let origins = header_values(head, "origin");
    let sites = header_values(head, "sec-fetch-site");
    let marker = header_values(head, "x-chetor-csrf");
    if hosts.len() != 1
        || origins.len() != 1
        || sites.as_slice() != ["same-origin"]
        || marker.as_slice() != ["1"]
    {
        return false;
    }
    let host = &hosts[0];
    let loopback = host == "localhost"
        || host
            .strip_prefix("localhost:")
            .is_some_and(|port| port.parse::<u16>().is_ok())
        || host
            .parse::<std::net::SocketAddr>()
            .is_ok_and(|address| address.ip().is_loopback());
    origins[0] == format!("https://{host}") || (loopback && origins[0] == format!("http://{host}"))
}
fn respond_session(
    stream: &mut TcpStream,
    status: u16,
    body: &str,
    cookie: &str,
) -> std::io::Result<()> {
    write!(stream, "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nCache-Control: no-store\r\nSet-Cookie: {cookie}\r\nConnection: close\r\n\r\n{body}", body.len())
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
    write!(s,"HTTP/1.1 {status} {}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n{body}",if status==200{"OK"}else if status==202{"Accepted"}else if status==401{"Unauthorized"}else if status==409{"Conflict"}else if status==400{"Bad Request"}else if status==413{"Payload Too Large"}else if status==503{"Service Unavailable"}else if status==429{"Too Many Requests"}else if status==403{"Forbidden"}else{"Not Found"},body.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, time::Duration};

    #[cfg(target_os = "linux")]
    #[test]
    fn combined_events_backpressure_from_sse_only() {
        use std::{
            io::BufRead,
            os::fd::AsRawFd,
            sync::{
                atomic::{AtomicBool, Ordering},
                mpsc,
            },
            time::Instant,
        };
        unsafe extern "C" {
            fn setsockopt(
                fd: i32,
                level: i32,
                name: i32,
                value: *const std::ffi::c_void,
                len: u32,
            ) -> i32;
        }
        fn small_buffer(socket: &TcpStream, option: i32) {
            let size: i32 = 4096;
            assert_eq!(
                unsafe {
                    setsockopt(
                        socket.as_raw_fd(),
                        1,
                        option,
                        (&size as *const i32).cast(),
                        std::mem::size_of::<i32>() as u32,
                    )
                },
                0
            );
        }
        let manager = manager();
        let root = manager.root.clone();
        let token = manager.token().to_string();
        let facade = crate::combined::CombinedManagementFacade::test_facade(Arc::clone(&manager));
        let notifier = Arc::clone(&facade.notifier);
        let count = Arc::clone(&facade.subscriptions);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let (done_tx, done_rx) = mpsc::channel();
        let server_manager = Arc::clone(&manager);
        let server_facade = facade.clone();
        let server = std::thread::spawn(move || {
            let mut workers = Vec::new();
            for i in 0..4 {
                let (stream, _) = listener.accept().unwrap();
                if i == 0 {
                    small_buffer(&stream, 7);
                }
                let manager = Arc::clone(&server_manager);
                let facade = server_facade.clone();
                let done = done_tx.clone();
                workers.push(std::thread::spawn(move || {
                    let result = handle_with_facade(stream, manager, true, Some(&facade));
                    done.send((i, result.err().map(|e| e.kind()))).unwrap();
                }));
            }
            for worker in workers {
                worker.join().unwrap();
            }
        });
        let request =
            |path: &str| format!("GET {path} HTTP/1.1\r\nAuthorization: Bearer {token}\r\n\r\n");
        let mut stalled = TcpStream::connect(address).unwrap();
        small_buffer(&stalled, 8);
        stalled
            .write_all(request("/api/v2/events").as_bytes())
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        while count.load(Ordering::Acquire) != 1 && Instant::now() < deadline {
            std::thread::yield_now();
        }
        assert_eq!(count.load(Ordering::Acquire), 1);
        let mut healthy = TcpStream::connect(address).unwrap();
        healthy
            .set_read_timeout(Some(Duration::from_secs(20)))
            .unwrap();
        healthy
            .write_all(request("/api/v2/events").as_bytes())
            .unwrap();
        let (healthy_tx, healthy_rx) = mpsc::channel();
        let healthy_thread = std::thread::spawn(move || {
            let mut reader = std::io::BufReader::new(healthy);
            loop {
                let mut line = String::new();
                match reader.read_line(&mut line) {
                    Ok(0) | Err(_) => break,
                    Ok(_) if line == "event: state\n" => {
                        let _ = healthy_tx.send(());
                    }
                    _ => {}
                }
            }
        });
        let deadline = Instant::now() + Duration::from_secs(3);
        while count.load(Ordering::Acquire) != 2 && Instant::now() < deadline {
            std::thread::yield_now();
        }
        assert_eq!(count.load(Ordering::Acquire), 2);
        let publishing = Arc::new(AtomicBool::new(true));
        let flag = Arc::clone(&publishing);
        let publisher = Arc::clone(&notifier);
        let producer = std::thread::spawn(move || {
            let mut n = 0;
            while flag.load(Ordering::Acquire) {
                publisher.notify();
                n += 1;
                std::thread::sleep(Duration::from_millis(100));
            }
            n
        });
        healthy_rx.recv_timeout(Duration::from_secs(3)).unwrap();
        let mut status = TcpStream::connect(address).unwrap();
        status
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        status
            .write_all(request("/api/v2/status").as_bytes())
            .unwrap();
        let mut response = String::new();
        status.read_to_string(&mut response).unwrap();
        assert!(response.starts_with("HTTP/1.1 200"));
        let started = Instant::now();
        let (id, error) = done_rx.recv_timeout(Duration::from_secs(25)).unwrap();
        assert_eq!(id, 2, "status request should finish first");
        assert_eq!(error, None);
        let (id, error) = done_rx.recv_timeout(Duration::from_secs(25)).unwrap();
        assert_eq!(id, 0);
        assert!(matches!(
            error,
            Some(std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut)
        ));
        let elapsed = started.elapsed();
        assert!(count.load(Ordering::Acquire) <= 1);
        assert!(
            healthy_rx.try_iter().count() > 0,
            "healthy subscriber did not continue receiving updates"
        );
        publishing.store(false, Ordering::Release);
        let publications = producer.join().unwrap();
        assert!(publications > 3);
        eprintln!(
            "SSE-only blocked subscriber timed out after {elapsed:?}; notifications={publications}"
        );
        let mut replacement = TcpStream::connect(address).unwrap();
        replacement
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        replacement
            .write_all(request("/api/v2/events").as_bytes())
            .unwrap();
        let mut replacement_response = [0; 512];
        let n = replacement.read(&mut replacement_response).unwrap();
        assert!(std::str::from_utf8(&replacement_response[..n])
            .unwrap()
            .contains("200 OK"));
        assert_eq!(count.load(Ordering::Acquire), 2);
        let shutdown = Instant::now();
        notifier.shutdown();
        server.join().unwrap();
        healthy_thread.join().unwrap();
        assert!(shutdown.elapsed() < Duration::from_secs(6));
        assert_eq!(count.load(Ordering::Acquire), 0);
        drop((stalled, replacement, facade, manager));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn combined_events_keepalive_and_resource_cache() {
        const CHILD: &str = "CHETOR_SSE_TIMING_TEST_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "api::tests::combined_events_keepalive_and_resource_cache",
                    "--nocapture",
                ])
                .env(CHILD, "1")
                .status()
                .unwrap();
            assert!(status.success(), "isolated timing test failed: {status}");
            return;
        }
        use std::{
            io::BufRead,
            net::Shutdown,
            sync::{atomic::Ordering, mpsc, Barrier},
            time::Instant,
        };
        fn frame(reader: &mut std::io::BufReader<TcpStream>) -> String {
            let mut out = String::new();
            loop {
                let mut line = String::new();
                assert!(reader.read_line(&mut line).unwrap() > 0);
                out.push_str(&line);
                if line == "\n" {
                    return out;
                }
            }
        }
        crate::metrics::reset_management_sample_count();
        let manager = manager();
        let root = manager.root.clone();
        let token = manager.token().to_string();
        let facade = crate::combined::CombinedManagementFacade::test_facade(Arc::clone(&manager));
        let notifier = Arc::clone(&facade.notifier);
        let count = Arc::clone(&facade.subscriptions);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let (done_tx, done_rx) = mpsc::channel();
        let server_manager = Arc::clone(&manager);
        let server_facade = facade.clone();
        let server = std::thread::spawn(move || {
            let mut handles = Vec::new();
            for _ in 0..4 {
                let (stream, _) = listener.accept().unwrap();
                let manager = Arc::clone(&server_manager);
                let facade = server_facade.clone();
                let done = done_tx.clone();
                handles.push(std::thread::spawn(move || {
                    let result = handle_with_facade(stream, manager, true, Some(&facade));
                    done.send(result.is_err()).unwrap();
                }));
            }
            for handle in handles {
                handle.join().unwrap();
            }
        });
        let connect = || {
            let mut socket = TcpStream::connect(address).unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(19)))
                .unwrap();
            write!(
                socket,
                "GET /api/v2/events HTTP/1.1\r\nAuthorization: Bearer {token}\r\n\r\n"
            )
            .unwrap();
            let mut reader = std::io::BufReader::new(socket);
            let sync = frame(&mut reader);
            assert!(sync.contains("event: sync\n"));
            reader
        };
        let mut a = connect();
        let mut b = connect();
        let idle = connect();
        assert_eq!(crate::metrics::management_sample_count(), 1);
        let revision = notifier.revision();
        let start = Instant::now();
        idle.get_ref().shutdown(Shutdown::Both).unwrap();
        drop(idle);
        let barrier = Arc::new(Barrier::new(9));
        let handles: Vec<_> = (0..8)
            .map(|_| {
                let facade = facade.clone();
                let barrier = Arc::clone(&barrier);
                std::thread::spawn(move || {
                    barrier.wait();
                    facade.snapshot().resources
                })
            })
            .collect();
        barrier.wait();
        for handle in handles {
            let _ = handle.join().unwrap();
        }
        assert_eq!(crate::metrics::management_sample_count(), 1);
        std::thread::sleep(Duration::from_millis(5200));
        let barrier = Arc::new(Barrier::new(9));
        let handles: Vec<_> = (0..8)
            .map(|_| {
                let facade = facade.clone();
                let barrier = Arc::clone(&barrier);
                std::thread::spawn(move || {
                    barrier.wait();
                    facade.snapshot().resources
                })
            })
            .collect();
        barrier.wait();
        for handle in handles {
            let _ = handle.join().unwrap();
        }
        assert_eq!(crate::metrics::management_sample_count(), 2);
        let keepalive = frame(&mut a);
        let first = start.elapsed();
        assert_eq!(keepalive, ": keepalive\n\n");
        assert_eq!(notifier.revision(), revision);
        assert!(first >= Duration::from_secs(14) && first < Duration::from_secs(19));
        assert_eq!(crate::metrics::management_sample_count(), 2);
        assert_eq!(frame(&mut b), ": keepalive\n\n");
        assert!(done_rx.recv_timeout(Duration::from_secs(19)).unwrap());
        assert_eq!(count.load(Ordering::Acquire), 2);
        let mut replacement = connect();
        assert_eq!(count.load(Ordering::Acquire), 3);
        let before_state = crate::metrics::management_sample_count();
        manager
            .update_settings("default_worker_direct_enabled=false")
            .unwrap();
        notifier.notify().unwrap();
        for reader in [&mut a, &mut b, &mut replacement] {
            let state = loop {
                let event = frame(reader);
                if event.contains("event: state\n") {
                    break event;
                }
                assert_eq!(event, ": keepalive\n\n");
            };
            assert!(state.contains(
                "\"id\":\"direct\",\"transport\":\"direct\",\"configured_enabled\":false"
            ));
        }
        let after_state = crate::metrics::management_sample_count();
        assert!(after_state <= before_state + 1);
        let after_event = Instant::now();
        let keepalive = frame(&mut a);
        let second = after_event.elapsed();
        assert_eq!(keepalive, ": keepalive\n\n");
        assert!(second >= Duration::from_secs(14) && second < Duration::from_secs(19));
        assert_eq!(crate::metrics::management_sample_count(), after_state);
        let shutdown = Instant::now();
        notifier.shutdown();
        server.join().unwrap();
        let shutdown_elapsed = shutdown.elapsed();
        assert!(shutdown_elapsed < Duration::from_secs(2));
        assert_eq!(count.load(Ordering::Acquire), 0);
        eprintln!("keepalive intervals: {first:?}, {second:?}; samples: initial=1, cached=1, expired=2, after-state={after_state}; shutdown={shutdown_elapsed:?}");
        drop((a, b, replacement, facade, manager));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn combined_events_revision_during_snapshot_bursts_and_reconnect() {
        use std::{io::BufRead, net::Shutdown, sync::mpsc, time::Instant};
        fn frame(reader: &mut std::io::BufReader<TcpStream>) -> String {
            let mut out = String::new();
            loop {
                let mut line = String::new();
                assert!(reader.read_line(&mut line).unwrap() > 0);
                out.push_str(&line);
                if line == "\n" {
                    return out;
                }
            }
        }
        fn event_revision(frame: &str) -> u64 {
            frame
                .lines()
                .find_map(|line| {
                    line.strip_prefix("id: ")
                        .and_then(|id| id.rsplit_once(':'))
                        .and_then(|(_, n)| n.parse().ok())
                })
                .unwrap()
        }
        let manager = manager();
        let root = manager.root.clone();
        let facade = crate::combined::CombinedManagementFacade::test_facade(Arc::clone(&manager));
        let notifier = Arc::clone(&facade.notifier);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let (ready_tx, ready_rx) = mpsc::channel();
        let (resume_tx, resume_rx) = mpsc::channel();
        let server_manager = Arc::clone(&manager);
        let server_facade = facade.clone();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            stream_combined_events_with_hook(stream, &server_manager, &server_facade, || {
                ready_tx.send(()).unwrap();
                resume_rx.recv().unwrap();
            })
        });
        let stream = TcpStream::connect(address).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let mut reader = std::io::BufReader::new(stream);
        ready_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        manager
            .update_settings("default_worker_direct_enabled=false")
            .unwrap();
        assert_eq!(notifier.notify(), Some(1));
        resume_tx.send(()).unwrap();
        let sync = frame(&mut reader);
        assert!(sync.contains("event: sync\n"));
        assert_eq!(event_revision(&sync), 0);
        assert!(sync
            .contains("\"id\":\"direct\",\"transport\":\"direct\",\"configured_enabled\":false"));
        let state = frame(&mut reader);
        assert!(state.contains("event: state\n"));
        let previous = event_revision(&state);
        assert_eq!(previous, 1);
        let start = Instant::now();
        let barrier = Arc::new(std::sync::Barrier::new(5));
        let threads: Vec<_> = (0..4)
            .map(|i| {
                let manager = Arc::clone(&manager);
                let notifier = Arc::clone(&notifier);
                let barrier = Arc::clone(&barrier);
                std::thread::spawn(move || {
                    barrier.wait();
                    manager
                        .update_settings(&format!("default_worker_direct_enabled={}", i % 2 == 0))
                        .unwrap();
                    notifier.notify().unwrap();
                })
            })
            .collect();
        barrier.wait();
        for thread in threads {
            thread.join().unwrap();
        }
        manager
            .update_settings("default_worker_direct_enabled=true")
            .unwrap();
        notifier.notify().unwrap();
        let final_revision = notifier.revision();
        let state = frame(&mut reader);
        assert!(start.elapsed() >= Duration::from_millis(200));
        assert_eq!(event_revision(&state), final_revision);
        assert!(final_revision > previous);
        assert!(state
            .contains("\"id\":\"direct\",\"transport\":\"direct\",\"configured_enabled\":true"));
        reader.get_ref().shutdown(Shutdown::Both).unwrap();
        drop(reader);
        let deadline = Instant::now() + Duration::from_secs(5);
        while !server.is_finished() && Instant::now() < deadline {
            notifier.notify();
            std::thread::sleep(Duration::from_millis(300));
        }
        assert!(server.is_finished(), "disconnected stream did not exit");
        let _ = server.join().unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server_manager = Arc::clone(&manager);
        let server_facade = facade.clone();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            stream_combined_events(stream, &server_manager, &server_facade)
        });
        let stream = TcpStream::connect(address).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let mut reader = std::io::BufReader::new(stream);
        let sync = frame(&mut reader);
        assert!(sync.contains("event: sync\n"));
        assert_eq!(event_revision(&sync), notifier.revision());
        assert!(
            sync.contains("\"id\":\"direct\",\"transport\":\"direct\",\"configured_enabled\":true")
        );
        notifier.shutdown();
        server.join().unwrap().unwrap();
        drop(reader);
        drop(facade);
        drop(manager);
        let _ = fs::remove_dir_all(root);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn combined_events_blocked_socket_timeout_and_shutdown() {
        use std::{
            io::BufRead,
            os::fd::AsRawFd,
            sync::{atomic::Ordering, mpsc},
            time::Instant,
        };
        unsafe extern "C" {
            fn setsockopt(
                fd: i32,
                level: i32,
                name: i32,
                value: *const std::ffi::c_void,
                len: u32,
            ) -> i32;
        }
        let manager = manager();
        let root = manager.root.clone();
        let token = manager.token().to_string();
        let facade = crate::combined::CombinedManagementFacade::test_facade(Arc::clone(&manager));
        let count = Arc::clone(&facade.subscriptions);
        let notifier = Arc::clone(&facade.notifier);
        let blocked = |manager: Arc<Manager>, facade: crate::combined::CombinedManagementFacade| {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let address = listener.local_addr().unwrap();
            let (ready_tx, ready_rx) = mpsc::channel();
            let (done_tx, done_rx) = mpsc::channel();
            let (gate_tx, gate_rx) = mpsc::channel();
            let thread = std::thread::spawn(move || {
                let (mut socket, _) = listener.accept().unwrap();
                gate_rx.recv().unwrap();
                let bytes: i32 = 4096;
                assert_eq!(
                    unsafe {
                        setsockopt(
                            socket.as_raw_fd(),
                            1,
                            7,
                            (&bytes as *const i32).cast(),
                            std::mem::size_of::<i32>() as u32,
                        )
                    },
                    0
                );
                socket.set_nonblocking(true).unwrap();
                let block = [b'x'; 8192];
                let mut filled = 0usize;
                loop {
                    match socket.write(&block) {
                        Ok(n) if n > 0 => {
                            filled += n;
                            assert!(filled < 8 * 1024 * 1024);
                        }
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => break,
                        other => panic!("failed to establish backpressure: {other:?}"),
                    }
                }
                socket.set_nonblocking(false).unwrap();
                ready_tx.send(filled).unwrap();
                let started = Instant::now();
                let result = handle_with_facade(socket, manager, true, Some(&facade));
                done_tx
                    .send((started.elapsed(), result.err().map(|error| error.kind())))
                    .unwrap();
            });
            (address, gate_tx, ready_rx, done_rx, thread)
        };
        let request =
            |path: &str| format!("GET {path} HTTP/1.1\r\nAuthorization: Bearer {token}\r\n\r\n");
        let (address, gate, ready, done, thread) = blocked(Arc::clone(&manager), facade.clone());
        let mut stalled = TcpStream::connect(address).unwrap();
        let receive_bytes: i32 = 4096;
        assert_eq!(
            unsafe {
                setsockopt(
                    stalled.as_raw_fd(),
                    1,
                    8,
                    (&receive_bytes as *const i32).cast(),
                    std::mem::size_of::<i32>() as u32,
                )
            },
            0
        );
        stalled
            .write_all(request("/api/v2/events").as_bytes())
            .unwrap();
        gate.send(()).unwrap();
        let filled = ready.recv_timeout(Duration::from_secs(3)).unwrap();
        assert!(filled > 0);
        let deadline = Instant::now() + Duration::from_secs(2);
        while count.load(Ordering::Acquire) != 1 && Instant::now() < deadline {
            std::thread::yield_now();
        }
        assert_eq!(count.load(Ordering::Acquire), 1);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let healthy_address = listener.local_addr().unwrap();
        let healthy_manager = Arc::clone(&manager);
        let healthy_facade = facade.clone();
        let healthy_thread = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            handle_with_facade(stream, healthy_manager, true, Some(&healthy_facade))
        });
        let mut healthy = TcpStream::connect(healthy_address).unwrap();
        healthy
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        healthy
            .write_all(request("/api/v2/events").as_bytes())
            .unwrap();
        let mut healthy = std::io::BufReader::new(healthy);
        let mut line = String::new();
        loop {
            line.clear();
            assert!(healthy.read_line(&mut line).unwrap() > 0);
            if line == "\n" {
                break;
            }
        }
        let published = Instant::now();
        notifier.notify();
        assert!(published.elapsed() < Duration::from_secs(1));
        // Deliberately pause this subscriber's reads while the blocked peer is active.
        std::thread::sleep(Duration::from_millis(400));
        loop {
            line.clear();
            assert!(healthy.read_line(&mut line).unwrap() > 0);
            if line == "event: state\n" {
                break;
            }
        }
        let status_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let status_address = status_listener.local_addr().unwrap();
        let status_manager = Arc::clone(&manager);
        let status_facade = facade.clone();
        let status_thread = std::thread::spawn(move || {
            let (stream, _) = status_listener.accept().unwrap();
            handle_with_facade(stream, status_manager, true, Some(&status_facade)).unwrap();
        });
        let mut status = TcpStream::connect(status_address).unwrap();
        status
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        status
            .write_all(request("/api/v2/status").as_bytes())
            .unwrap();
        let mut response = String::new();
        status.read_to_string(&mut response).unwrap();
        assert!(response.starts_with("HTTP/1.1 200"));
        status_thread.join().unwrap();
        let (elapsed, error) = done.recv_timeout(Duration::from_secs(7)).unwrap();
        assert!(matches!(
            error,
            Some(std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut)
        ));
        assert!(
            elapsed >= Duration::from_secs(4) && elapsed < Duration::from_secs(7),
            "write timeout elapsed {elapsed:?}"
        );
        thread.join().unwrap();
        assert_eq!(count.load(Ordering::Acquire), 1);
        eprintln!("backpressure bytes={filled}, write timeout={elapsed:?}");
        // A newly authenticated stream uses the released subscription slot.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let replacement_manager = Arc::clone(&manager);
        let replacement_facade = facade.clone();
        let (reset_tx, reset_rx) = mpsc::channel();
        let replacement = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let result =
                handle_with_facade(stream, replacement_manager, true, Some(&replacement_facade));
            reset_tx.send(result.is_err()).unwrap();
        });
        let mut client = TcpStream::connect(address).unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        client
            .write_all(request("/api/v2/events").as_bytes())
            .unwrap();
        let mut buf = [0; 512];
        let n = client.read(&mut buf).unwrap();
        assert!(std::str::from_utf8(&buf[..n]).unwrap().contains("200 OK"));
        assert_eq!(count.load(Ordering::Acquire), 2);
        #[repr(C)]
        struct Linger {
            active: i32,
            seconds: i32,
        }
        let linger = Linger {
            active: 1,
            seconds: 0,
        };
        assert_eq!(
            unsafe {
                setsockopt(
                    client.as_raw_fd(),
                    1,
                    13,
                    (&linger as *const Linger).cast(),
                    std::mem::size_of::<Linger>() as u32,
                )
            },
            0
        );
        drop(client);
        notifier.notify();
        assert!(reset_rx.recv_timeout(Duration::from_secs(3)).unwrap());
        replacement.join().unwrap();
        assert_eq!(count.load(Ordering::Acquire), 1);
        // Shutdown while a second authenticated stream is actually blocked.
        let (address, gate, ready, done, thread2) = blocked(Arc::clone(&manager), facade.clone());
        let mut stalled2 = TcpStream::connect(address).unwrap();
        assert_eq!(
            unsafe {
                setsockopt(
                    stalled2.as_raw_fd(),
                    1,
                    8,
                    (&receive_bytes as *const i32).cast(),
                    std::mem::size_of::<i32>() as u32,
                )
            },
            0
        );
        stalled2
            .write_all(request("/api/v2/events").as_bytes())
            .unwrap();
        gate.send(()).unwrap();
        assert!(ready.recv_timeout(Duration::from_secs(3)).unwrap() > 0);
        let deadline = Instant::now() + Duration::from_secs(2);
        while count.load(Ordering::Acquire) != 2 && Instant::now() < deadline {
            std::thread::yield_now();
        }
        assert_eq!(count.load(Ordering::Acquire), 2);
        let start = Instant::now();
        notifier.shutdown();
        let (_, error) = done.recv_timeout(Duration::from_secs(7)).unwrap();
        assert!(matches!(
            error,
            Some(std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut)
        ));
        thread2.join().unwrap();
        healthy_thread.join().unwrap().unwrap();
        let shutdown_elapsed = start.elapsed();
        assert!(shutdown_elapsed < Duration::from_secs(7));
        assert_eq!(count.load(Ordering::Acquire), 0);
        eprintln!("blocked shutdown={shutdown_elapsed:?}");
        drop((healthy, stalled, stalled2, status, facade, manager));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn combined_events_reuses_disconnected_slots_and_resyncs() {
        use std::{
            io::BufRead,
            net::Shutdown,
            sync::{atomic::Ordering, mpsc},
            time::Instant,
        };
        let manager = manager();
        let root = manager.root.clone();
        let token = manager.token().to_string();
        let facade = crate::combined::CombinedManagementFacade::test_facade(Arc::clone(&manager));
        let notifier = Arc::clone(&facade.notifier);
        let count = Arc::clone(&facade.subscriptions);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let (done_tx, done_rx) = mpsc::channel();
        let server_manager = Arc::clone(&manager);
        let server = std::thread::spawn(move || {
            let mut workers = Vec::new();
            for _ in 0..19 {
                let (stream, _) = listener.accept().unwrap();
                let manager = Arc::clone(&server_manager);
                let facade = facade.clone();
                let done = done_tx.clone();
                workers.push(std::thread::spawn(move || {
                    let result = handle_with_facade(stream, manager, true, Some(&facade));
                    done.send(result.is_err()).unwrap();
                }));
            }
            for worker in workers {
                worker.join().unwrap();
            }
        });
        let connect = || {
            let mut stream = TcpStream::connect(address).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            write!(
                stream,
                "GET /api/v2/events HTTP/1.1\r\nAuthorization: Bearer {token}\r\n\r\n"
            )
            .unwrap();
            let mut reader = std::io::BufReader::new(stream);
            let mut response = String::new();
            loop {
                let mut line = String::new();
                assert!(reader.read_line(&mut line).unwrap() > 0);
                response.push_str(&line);
                if line == "\n" {
                    break;
                }
            }
            assert!(response.starts_with("HTTP/1.1 200 OK\r\n"));
            assert!(response.contains("event: sync\n"));
            (reader, response)
        };
        let mut clients: Vec<_> = (0..16).map(|_| connect().0).collect();
        assert_eq!(count.load(Ordering::Acquire), 16);
        for cycle in 0..3 {
            let client = clients.pop().unwrap();
            client.get_ref().shutdown(Shutdown::Both).unwrap();
            drop(client);
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                notifier.notify();
                match done_rx.recv_timeout(Duration::from_millis(350)) {
                    Ok(failed_write) => {
                        assert!(failed_write);
                        break;
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) if Instant::now() < deadline => {}
                    other => panic!("disconnected subscription was not released: {other:?}"),
                }
            }
            assert_eq!(count.load(Ordering::Acquire), 15);
            let enabled = cycle % 2 != 0;
            manager
                .update_settings(&format!("default_worker_direct_enabled={enabled}"))
                .unwrap();
            notifier.notify();
            let revision = notifier.revision();
            let (client, sync) = connect();
            assert!(sync.contains(&format!(":{revision}\nevent: sync\n")));
            assert!(sync.contains("\"mode\":\"combined\""));
            assert!(sync.contains(&format!(
                "\"id\":\"direct\",\"transport\":\"direct\",\"configured_enabled\":{enabled}"
            )));
            clients.push(client);
            assert_eq!(count.load(Ordering::Acquire), 16);
        }
        notifier.shutdown();
        server.join().unwrap();
        assert_eq!(count.load(Ordering::Acquire), 0);
        drop(clients);
        drop(manager);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn combined_events_saturation_preserves_status_and_shutdown_cleans_slots() {
        use std::sync::atomic::Ordering;
        let manager = manager();
        let token = manager.token().to_string();
        let facade = crate::combined::CombinedManagementFacade::test_facade(Arc::clone(&manager));
        let count = Arc::clone(&facade.subscriptions);
        let notifier = Arc::clone(&facade.notifier);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let mut workers = Vec::new();
            for _ in 0..19 {
                let (stream, _) = listener.accept().unwrap();
                let manager = Arc::clone(&manager);
                let facade = facade.clone();
                workers.push(std::thread::spawn(move || {
                    handle_with_facade(stream, manager, true, Some(&facade))
                }));
            }
            for worker in workers {
                let _ = worker.join();
            }
        });
        let mut clients = Vec::new();
        for _ in 0..16 {
            let mut client = TcpStream::connect(address).unwrap();
            client
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            write!(
                client,
                "GET /api/v2/events HTTP/1.1\r\nAuthorization: Bearer {token}\r\n\r\n"
            )
            .unwrap();
            let mut buf = [0; 8192];
            let n = client.read(&mut buf).unwrap();
            assert!(std::str::from_utf8(&buf[..n]).unwrap().contains("200 OK"));
            clients.push(client);
        }
        assert_eq!(count.load(Ordering::Acquire), 16);
        for (request, expected) in [
            (
                format!("GET /api/v2/events HTTP/1.1\r\nAuthorization: Bearer {token}\r\n\r\n"),
                "503",
            ),
            ("GET /api/v2/events HTTP/1.1\r\n\r\n".to_string(), "401"),
            (
                format!("GET /api/v2/status HTTP/1.1\r\nAuthorization: Bearer {token}\r\n\r\n"),
                "200",
            ),
        ] {
            let mut client = TcpStream::connect(address).unwrap();
            client
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            client.write_all(request.as_bytes()).unwrap();
            let mut response = String::new();
            client.read_to_string(&mut response).unwrap();
            assert!(response.starts_with(&format!("HTTP/1.1 {expected}")));
        }
        assert_eq!(count.load(Ordering::Acquire), 16);
        let start = std::time::Instant::now();
        notifier.shutdown();
        server.join().unwrap();
        assert!(start.elapsed() < Duration::from_secs(6));
        assert_eq!(count.load(Ordering::Acquire), 0);
        drop(clients);
    }

    #[test]
    fn combined_events_query_token_does_not_authorize() {
        let manager = manager();
        let token = manager.token().to_string();
        let facade = crate::combined::CombinedManagementFacade::test_facade(Arc::clone(&manager));
        let count = Arc::clone(&facade.subscriptions);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            handle_with_facade(stream, manager, true, Some(&facade)).unwrap();
        });
        let mut client = TcpStream::connect(address).unwrap();
        write!(client, "GET /api/v2/events?token={token} HTTP/1.1\r\n\r\n").unwrap();
        let mut response = String::new();
        client.read_to_string(&mut response).unwrap();
        server.join().unwrap();
        assert!(response.starts_with("HTTP/1.1 401"));
        assert_eq!(count.load(std::sync::atomic::Ordering::Acquire), 0);
    }

    #[test]
    fn browser_mutations_require_same_origin_and_csrf_header() {
        let safe="POST /api/web/login HTTP/1.1\r\nHost: localhost:38782\r\nOrigin: http://localhost:38782\r\nSec-Fetch-Site: same-origin\r\nX-CHETOR-CSRF: 1\r\n";
        assert!(browser_mutation_allowed(safe));
        assert!(!browser_mutation_allowed(
            &safe.replace("http://localhost:38782", "https://attacker.example")
        ));
        assert!(!browser_mutation_allowed(
            &safe.replace("X-CHETOR-CSRF: 1\r\n", "")
        ));
        assert!(!browser_mutation_allowed(
            &safe.replace("same-origin", "cross-site")
        ));
        assert!(!browser_mutation_allowed(
            &safe.replace("localhost:38782", "public.example")
        ));
        assert!(browser_mutation_allowed(
            &safe.replace("http://localhost:38782", "https://localhost:38782")
        ));
        assert!(
            session_cookie("GET / HTTP/1.1\r\nCookie: __Host-chetor=a; __Host-chetor=b\r\n")
                .is_none()
        );
    }

    #[test]
    fn browser_sessions_authenticate_sse_and_logout() {
        let manager = manager();
        crate::web_auth::set_credentials(&manager.root, "operator", "synthetic-password-one")
            .unwrap();
        let facade = crate::combined::CombinedManagementFacade::test_facade(Arc::clone(&manager));
        let notifier = Arc::clone(&facade.notifier);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server_manager = Arc::clone(&manager);
        let server = std::thread::spawn(move || {
            let mut workers = Vec::new();
            for _ in 0..7 {
                let (stream, _) = listener.accept().unwrap();
                let manager = Arc::clone(&server_manager);
                let facade = facade.clone();
                workers.push(std::thread::spawn(move || {
                    let _ = handle_with_facade(stream, manager, true, Some(&facade));
                }));
            }
            for worker in workers {
                worker.join().unwrap();
            }
        });
        let send = |request: &str| {
            let mut stream = TcpStream::connect(addr).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(8)))
                .unwrap();
            stream.write_all(request.as_bytes()).unwrap();
            let mut response = String::new();
            stream.read_to_string(&mut response).unwrap();
            response
        };
        let prefix="Host: localhost\r\nOrigin: http://localhost\r\nSec-Fetch-Site: same-origin\r\nX-CHETOR-CSRF: 1\r\n";
        assert!(
            send("GET /api/v2/status HTTP/1.1\r\nHost: localhost\r\n\r\n")
                .starts_with("HTTP/1.1 401")
        );
        let invalid = "operator\nwrong";
        assert!(send(&format!(
            "POST /api/web/login HTTP/1.1\r\n{prefix}Content-Length: {}\r\n\r\n{invalid}",
            invalid.len()
        ))
        .starts_with("HTTP/1.1 401"));
        let body = "operator\nsynthetic-password-one";
        let response = send(&format!(
            "POST /api/web/login HTTP/1.1\r\n{prefix}Content-Length: {}\r\n\r\n{body}",
            body.len()
        ));
        assert!(response.starts_with("HTTP/1.1 200"));
        assert!(response.contains("Secure; HttpOnly; SameSite=Strict"));
        let cookie = response
            .lines()
            .find_map(|line| line.strip_prefix("Set-Cookie: "))
            .unwrap()
            .split(';')
            .next()
            .unwrap();
        assert!(send(&format!(
            "GET /api/v2/status HTTP/1.1\r\nHost: localhost\r\nCookie: {cookie}\r\n\r\n"
        ))
        .starts_with("HTTP/1.1 200"));
        let mut sse = TcpStream::connect(addr).unwrap();
        sse.set_read_timeout(Some(Duration::from_secs(8))).unwrap();
        write!(
            sse,
            "GET /api/v2/events HTTP/1.1\r\nHost: localhost\r\nCookie: {cookie}\r\n\r\n"
        )
        .unwrap();
        let mut first = [0; 8192];
        let mut received = String::new();
        while !received.contains("event: sync\n") {
            let n = sse.read(&mut first).unwrap();
            assert!(n > 0);
            received.push_str(std::str::from_utf8(&first[..n]).unwrap());
        }
        assert!(received.contains("200 OK"));
        assert!(send(&format!("POST /api/web/logout HTTP/1.1\r\n{prefix}Cookie: {cookie}\r\nContent-Length: 0\r\n\r\n")).contains("Max-Age=0"));
        notifier.notify();
        let mut remaining = String::new();
        sse.read_to_string(&mut remaining).unwrap();
        assert!(!remaining.contains("event: state"));
        assert!(send(&format!(
            "GET /api/v2/status HTTP/1.1\r\nHost: localhost\r\nCookie: {cookie}\r\n\r\n"
        ))
        .starts_with("HTTP/1.1 401"));
        notifier.shutdown();
        server.join().unwrap();
        let _ = fs::remove_dir_all(&manager.root);
    }

    #[test]
    fn vless_api_requires_auth_and_rejects_bad_requests() {
        let manager = manager();
        let facade = crate::combined::CombinedManagementFacade::test_facade(Arc::clone(&manager));
        let head = format!(
            "GET / HTTP/1.1\r\nAuthorization: Bearer {}\r\n",
            manager.token()
        );
        assert_eq!(
            combined_vless(
                "GET",
                "/api/v2/vless",
                "",
                "",
                &manager,
                false,
                Some(&facade)
            )
            .0,
            401
        );
        assert_eq!(
            combined_vless(
                "GET",
                "/api/v2/vless",
                "",
                "",
                &manager,
                true,
                Some(&facade)
            )
            .0,
            401
        );
        assert_eq!(
            combined_vless("GET", "/api/v2/vless", &head, "", &manager, true, None).0,
            404
        );
        assert_eq!(
            combined_vless(
                "POST",
                "/api/v2/vless",
                &head,
                "invalid",
                &manager,
                true,
                Some(&facade)
            )
            .0,
            400
        );
        assert_eq!(
            combined_vless(
                "POST",
                "/api/v2/vless/rotate",
                &head,
                "{}",
                &manager,
                true,
                Some(&facade)
            )
            .0,
            400
        );
        let (status, body) = combined_vless(
            "GET",
            "/api/v2/vless",
            &head,
            "",
            &manager,
            true,
            Some(&facade),
        );
        assert_eq!(status, 503);
        assert!(!body.contains(manager.token()));
        let _ = fs::remove_dir_all(&manager.root);
    }

    #[test]
    fn combined_diagnostics_authentication_and_redaction() {
        let manager = manager();
        let facade = crate::combined::CombinedManagementFacade::test_facade(Arc::clone(&manager));
        let head = format!(
            "GET / HTTP/1.1\r\nAuthorization: Bearer {}\r\n",
            manager.token()
        );
        facade.notifier.diagnostics.record(
            "dns_adapter",
            Some("private.bridge.example".into()),
            "failure",
            "dns_timeout",
        );
        assert_eq!(
            combined_diagnostics("", &manager, true, Some(&facade)).0,
            401
        );
        assert_eq!(combined_diagnostics(&head, &manager, true, None).0, 404);
        let (status, body) = combined_diagnostics(&head, &manager, true, Some(&facade));
        assert_eq!(status, 200);
        assert!(body.contains("dns_timeout"));
        assert!(body.contains("\"worker\":null"));
        assert!(!body.contains("private.bridge.example"));
        assert!(!body.contains(manager.token()));
    }

    #[test]
    fn combined_settings_validate_persist_and_report_effective_values() {
        let manager = manager();
        let facade = crate::combined::CombinedManagementFacade::test_facade(Arc::clone(&manager));
        let head = format!(
            "POST / HTTP/1.1\r\nAuthorization: Bearer {}\r\n",
            manager.token()
        );
        assert_eq!(
            combined_settings("GET", "", "", &manager, true, Some(&facade)).0,
            401
        );
        assert_eq!(
            combined_settings("GET", &head, "", &manager, true, None).0,
            404
        );
        assert_eq!(
            combined_settings(
                "POST",
                &head,
                "default_worker_direct_enabled=false",
                &manager,
                true,
                Some(&facade)
            )
            .0,
            400
        );
        assert_eq!(
            combined_settings(
                "POST",
                &head,
                "custom_serving_workers=99",
                &manager,
                true,
                Some(&facade)
            )
            .0,
            400
        );
        let revision = facade.notifier.revision();
        let (status, json) = combined_settings(
            "POST",
            &head,
            "custom_serving_workers=7\nhealth_check_seconds=25",
            &manager,
            true,
            Some(&facade),
        );
        assert_eq!(status, 200);
        assert!(json.contains("\"custom_serving_workers\":{\"configured\":\"7\",\"effective_custom\":\"4\",\"effective_default\":null,\"restart_required\":true}"));
        assert!(json.contains("\"health_check_seconds\":{\"configured\":\"25\",\"effective_custom\":\"25\",\"effective_default\":null,\"restart_required\":false}"));
        assert!(facade.notifier.revision() > revision);
        let saved =
            crate::config::Settings::load(&manager.root.join("config/chetor.toml")).unwrap();
        assert_eq!(saved.custom_serving_workers, 7);
        assert_eq!(saved.health_check_seconds, 25);
        assert!(saved.default_worker_direct_enabled);
    }

    #[test]
    fn combined_settings_storage_failure_is_reported_without_secrets() {
        let manager = manager();
        let facade = crate::combined::CombinedManagementFacade::test_facade(Arc::clone(&manager));
        let head = format!(
            "POST / HTTP/1.1\r\nAuthorization: Bearer {}\r\n",
            manager.token()
        );
        let path = manager.root.join("config/chetor.toml");
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        let (status, response) = combined_settings(
            "POST",
            &head,
            "health_check_seconds=25",
            &manager,
            true,
            Some(&facade),
        );
        assert_eq!(status, 503);
        assert!(response.contains("settings update failed"));
        assert!(!response.contains(manager.token()));
        fs::remove_dir(&path).unwrap();
        let _ = fs::remove_dir_all(&manager.root);
    }

    #[test]
    fn combined_settings_concurrent_updates_preserve_each_other() {
        let manager = manager();
        let facade = crate::combined::CombinedManagementFacade::test_facade(Arc::clone(&manager));
        let head = format!(
            "POST / HTTP/1.1\r\nAuthorization: Bearer {}\r\n",
            manager.token()
        );
        let barrier = Arc::new(std::sync::Barrier::new(3));
        let handles: Vec<_> = ["custom_serving_workers=6", "health_check_seconds=40"]
            .into_iter()
            .map(|body| {
                let manager = Arc::clone(&manager);
                let facade = facade.clone();
                let head = head.clone();
                let barrier = Arc::clone(&barrier);
                std::thread::spawn(move || {
                    barrier.wait();
                    combined_settings("POST", &head, body, &manager, true, Some(&facade)).0
                })
            })
            .collect();
        barrier.wait();
        for handle in handles {
            assert_eq!(handle.join().unwrap(), 200);
        }
        let saved =
            crate::config::Settings::load(&manager.root.join("config/chetor.toml")).unwrap();
        assert_eq!(saved.custom_serving_workers, 6);
        assert_eq!(saved.health_check_seconds, 40);
    }

    #[test]
    fn combined_power_authentication_validation_and_persistence() {
        let manager = manager();
        let facade = crate::combined::CombinedManagementFacade::test_facade(Arc::clone(&manager));
        let path = "/api/v2/default-workers/direct/power";
        let authorized = format!(
            "POST / HTTP/1.1\r\nAuthorization: Bearer {}\r\n",
            manager.token()
        );
        assert_eq!(
            combined_power("", &manager, true, Some(&facade), path, "false").0,
            401
        );
        assert_eq!(
            combined_power(&authorized, &manager, true, None, path, "false").0,
            404
        );
        assert_eq!(
            combined_power(&authorized, &manager, true, Some(&facade), path, "invalid").0,
            400
        );
        assert_eq!(
            combined_power(&authorized, &manager, true, Some(&facade), path, "false").0,
            200
        );
        let settings =
            crate::config::Settings::load(&manager.root.join("config/chetor.toml")).unwrap();
        assert!(!settings.default_worker_direct_enabled);
        assert!(settings.default_worker_obfs4_enabled);
    }

    #[test]
    fn combined_subscription_limit_releases_slots() {
        let count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let mut slots: Vec<_> = (0..COMBINED_SUBSCRIPTION_LIMIT)
            .map(|_| CombinedSubscription::acquire(Arc::clone(&count)).unwrap())
            .collect();
        assert!(CombinedSubscription::acquire(Arc::clone(&count)).is_none());
        slots.pop();
        assert!(CombinedSubscription::acquire(Arc::clone(&count)).is_some());
        drop(slots);
        assert_eq!(count.load(std::sync::atomic::Ordering::Acquire), 0);
    }

    #[test]
    fn combined_events_send_initial_update_and_shutdown() {
        let manager = manager();
        let facade = crate::combined::CombinedManagementFacade::test_facade(Arc::clone(&manager));
        let notifier = Arc::clone(&facade.notifier);
        let token = manager.token().to_string();
        let count = Arc::clone(&facade.subscriptions);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            handle_with_facade(stream, manager, true, Some(&facade)).unwrap();
        });
        let mut client = TcpStream::connect(addr).unwrap();
        write!(
            client,
            "GET /api/v2/events HTTP/1.1\r\nAuthorization: Bearer {token}\r\n\r\n"
        )
        .unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let mut pending = String::new();
        let mut buffer = [0; 8192];
        while !pending.contains("event: sync\n") || !pending.contains("\n\n") {
            let n = client.read(&mut buffer).unwrap();
            assert!(n > 0);
            pending.push_str(std::str::from_utf8(&buffer[..n]).unwrap());
        }
        assert!(pending.contains("Cache-Control: no-store"));
        assert!(pending.contains("event: sync"));
        assert!(pending.contains("\"mode\":\"combined\""));
        notifier.notify();
        while !pending.contains("event: state\n") {
            let n = client.read(&mut buffer).unwrap();
            assert!(n > 0);
            pending.push_str(std::str::from_utf8(&buffer[..n]).unwrap());
        }
        notifier.shutdown();
        server.join().unwrap();
        assert_eq!(count.load(std::sync::atomic::Ordering::Acquire), 0);
        assert!(!pending.contains("cert=one"));
    }

    #[test]
    fn combined_events_rejects_unauthorized_and_standalone_requests() {
        let manager = manager();
        let token = manager.token().to_string();
        let facade = crate::combined::CombinedManagementFacade::test_facade(Arc::clone(&manager));
        let count = Arc::clone(&facade.subscriptions);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            for i in 0..3 {
                let (stream, _) = listener.accept().unwrap();
                handle_with_facade(
                    stream,
                    Arc::clone(&manager),
                    true,
                    if i == 2 { None } else { Some(&facade) },
                )
                .unwrap();
            }
        });
        for (auth, expected) in [
            ("".to_string(), "401"),
            ("Authorization: Bearer invalid\r\n".to_string(), "401"),
            (format!("Authorization: Bearer {token}\r\n"), "404"),
        ] {
            let mut client = TcpStream::connect(addr).unwrap();
            write!(client, "GET /api/v2/events HTTP/1.1\r\n{auth}\r\n").unwrap();
            let mut response = String::new();
            client.read_to_string(&mut response).unwrap();
            assert!(response.starts_with(&format!("HTTP/1.1 {expected}")));
            assert!(response.contains("Cache-Control: no-store"));
        }
        server.join().unwrap();
        assert_eq!(count.load(std::sync::atomic::Ordering::Acquire), 0);
    }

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
        assert!(html.contains("Username"));
        assert!(html.contains("Password"));
        assert!(html.contains("id=\"nav\""));
        assert!(html.contains("/assets/app.js"));
        assert!(html.contains("/assets/app.css"));
        assert!(!html.contains("localStorage"));
        assert!(!html.contains("prompt("));
        assert!(html.contains("id=\"main\""));
        fs::remove_dir_all(&m.root).unwrap();
    }

    #[test]
    fn static_frontend_assets_are_public_but_operational_data_remains_protected() {
        let m = manager();
        for (path, expected) in [
            ("/assets/app.css", "--accent"),
            ("/assets/app.js", "/api/v2/events"),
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
        assert!(html.contains("id=\"login\""));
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
