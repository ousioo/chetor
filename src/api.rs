use crate::manager::Manager;
use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    sync::Arc,
    thread,
};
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
    let l = TcpListener::bind(addr)?;
    eprintln!("CHETOR management listening at {addr}");
    for c in l.incoming() {
        if let Ok(s) = c {
            let x = Arc::clone(&m);
            thread::spawn(move || {
                let _ = handle(s, x);
            });
        }
    }
    Ok(())
}
fn handle(mut stream: TcpStream, m: Arc<Manager>) -> std::io::Result<()> {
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
    let (status, ctype, out) = route(method, path, head, body, &m);
    respond(&mut stream, status, ctype, &out)
}
fn route(
    method: &str,
    path: &str,
    head: &str,
    body: &str,
    m: &Arc<Manager>,
) -> (u16, &'static str, String) {
    let authorized = authorization_token(head).is_some_and(|token| token == m.token());
    if method == "GET" && path == "/" {
        return (200, "text/html; charset=utf-8", HTML.to_string());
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
        ("POST", "/api/refresh") => {
            let id = if body.trim().is_empty() {
                None
            } else {
                match body.trim().parse::<usize>() {
                    Ok(i) if (1..=4).contains(&i) => Some(i),
                    _ => {
                        return (
                            400,
                            "application/json",
                            "{\"error\":\"worker must be 1 through 4\"}".into(),
                        )
                    }
                }
            };
            m.refresh(id);
            (202, "application/json", "{\"queued\":true}".into())
        }
        ("POST", "/api/rotate") => {
            let id = match body.trim().parse::<usize>() {
                Ok(i) if (1..=4).contains(&i) => i,
                _ => {
                    return (
                        400,
                        "application/json",
                        "{\"error\":\"worker must be 1 through 4\"}".into(),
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
const HTML: &str = r##"<!doctype html>
<meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>CHETOR</title>
<style>
:root{color-scheme:dark;font:15px/1.5 system-ui,-apple-system,"Segoe UI",sans-serif;background:#0b1217;color:#e4edf0;--panel:#121e24;--panel-raised:#17262d;--line:#2a3c44;--muted:#adbec4;--accent:#64e0c0;--accent-ink:#06231d;--danger:#ff9b88;--focus:#f4c96b}*{box-sizing:border-box}body{max-width:1480px;margin:0 auto;padding:clamp(16px,3vw,36px)}h1,h2,h3,p{margin-top:0}h1{font-size:clamp(1.5rem,3vw,2rem);line-height:1.15;margin:0;color:#f2f7f8}h2{font-size:1.2rem;margin:0 0 14px}h3{font-size:1rem;margin:24px 0 8px}.eyebrow{color:var(--accent);font-size:.72rem;font-weight:750;letter-spacing:.13em;text-transform:uppercase;margin:0 0 5px}.topbar{display:flex;justify-content:space-between;align-items:center;gap:20px;padding-bottom:22px;border-bottom:1px solid var(--line);margin-bottom:22px}.top-actions,.button-row{display:flex;flex-wrap:wrap;align-items:center;gap:8px}.top-actions{justify-content:flex-end}.primary,button,select{font:inherit;border:1px solid var(--line);border-radius:8px;min-height:42px;padding:9px 13px;background:var(--panel-raised);color:#e4edf0}button{cursor:pointer;transition:background-color .15s,border-color .15s,color .15s}button:hover:not(:disabled){border-color:#68828b;background:#20343c}button:disabled{opacity:.55;cursor:wait}.primary{background:var(--accent);border-color:var(--accent);color:var(--accent-ink);font-weight:750}.primary:hover:not(:disabled){background:#8cebd4;border-color:#8cebd4;color:var(--accent-ink)}.danger{color:var(--danger)}button:focus-visible,input:focus-visible,textarea:focus-visible,select:focus-visible,summary:focus-visible{outline:3px solid var(--focus);outline-offset:2px}#summary{background:#12261f;border:1px solid #285546;color:#c9f5e8;border-radius:10px;padding:14px 16px;margin:0 0 24px;font-variant-numeric:tabular-nums}.section{margin:0 0 30px}.worker-grid{display:grid;grid-template-columns:repeat(3,minmax(0,1fr));gap:12px}.card{min-width:0;background:var(--panel);border:1px solid var(--line);border-radius:10px;padding:16px}.card strong{font-size:1rem}.card p{margin:10px 0}.card small{display:block;color:var(--muted);line-height:1.7}.state{display:inline-flex;align-items:center;gap:7px;font-weight:700}.state:before{content:"";width:8px;height:8px;border-radius:50%;background:currentColor}.ok{color:var(--accent)}.bad{color:var(--danger)}progress{display:block;width:100%;height:8px;margin:8px 0 12px;border:0;border-radius:99px;overflow:hidden;background:#26383f;accent-color:var(--accent)}progress::-webkit-progress-bar{background:#26383f;border-radius:99px}progress::-webkit-progress-value{background:var(--accent);border-radius:99px}progress::-moz-progress-bar{background:var(--accent);border-radius:99px}.scroll{overflow:auto;border:1px solid var(--line);border-radius:10px;background:var(--panel)}table{width:100%;min-width:1080px;border-collapse:collapse;font-size:.88rem}th,td{text-align:left;vertical-align:top;padding:11px 10px;border-bottom:1px solid var(--line)}th{position:sticky;top:0;background:#17262d;color:#c5d6db;font-size:.75rem;letter-spacing:.04em;text-transform:uppercase;white-space:nowrap}tr:last-child td{border-bottom:0}tbody tr:hover{background:#17252b}td small{color:var(--muted)}input,textarea{width:100%;min-height:42px;border:1px solid #40545d;border-radius:7px;background:#0c161b;color:#eef5f6;padding:10px;font:inherit}textarea{min-height:120px;resize:vertical}.form-grid{display:grid;grid-template-columns:repeat(2,minmax(0,1fr));gap:12px 16px}.form-grid label{display:grid;gap:5px;color:#c7d5d9;font-size:.88rem}.inline-label{display:flex!important;align-items:center;gap:9px}.inline-label input{width:20px;min-height:20px;accent-color:var(--accent)}.section-tools h2{margin:0}.section-tools{display:flex;align-items:center;justify-content:space-between;gap:12px;flex-wrap:wrap;margin-bottom:12px}.section-tools label{display:flex;align-items:center;gap:8px;color:var(--muted)}.section-tools select{min-width:180px}#login{max-width:430px;margin:12vh auto;background:var(--panel);border:1px solid var(--line);border-radius:14px;padding:clamp(22px,4vw,34px);box-shadow:0 18px 55px #0005}#login h1{margin-bottom:10px}#login p{color:var(--muted)}#login input[type=password]{margin:7px 0 12px}#login form button{width:100%}#login-error,#action-message{min-height:1.5em;color:var(--danger)}#action-message{margin:0 0 14px}[hidden]{display:none!important}details{background:var(--panel);border:1px solid var(--line);border-radius:10px;padding:16px}.sr-only{position:absolute;width:1px;height:1px;padding:0;margin:-1px;overflow:hidden;clip:rect(0,0,0,0);white-space:nowrap;border:0}.worker-head{display:flex;justify-content:space-between;align-items:flex-start;gap:10px}.worker-kind{color:var(--muted);font-size:.75rem;font-weight:700;text-transform:uppercase;letter-spacing:.06em}.worker-tag{border:1px solid var(--line);border-radius:99px;padding:3px 8px;color:var(--muted);font-size:.72rem;white-space:nowrap}.worker-stats{display:grid;grid-template-columns:repeat(2,minmax(0,1fr));gap:8px 12px;margin:12px 0}.worker-stats div{min-width:0}.worker-stats dt{color:var(--muted);font-size:.72rem;text-transform:uppercase;letter-spacing:.05em}.worker-stats dd{margin:2px 0 0;font-variant-numeric:tabular-nums;overflow-wrap:anywhere}.progress-label{display:flex;justify-content:space-between;color:var(--muted);font-size:.8rem}.status-detail{border-top:1px solid var(--line);padding-top:10px;margin-top:10px!important}summary{cursor:pointer;font-weight:700}#rejected ul{padding-left:20px;color:var(--muted)}#import-result{color:var(--accent);margin-left:8px}.muted{color:var(--muted)}.toolbar-note{font-size:.82rem;color:var(--muted);margin:8px 0 0}
@media(max-width:900px){.worker-grid{grid-template-columns:repeat(2,minmax(0,1fr))}}
@media(max-width:620px){body{padding:14px}.topbar{align-items:flex-start;flex-direction:column}.top-actions{justify-content:flex-start;width:100%}.top-actions button{flex:1 1 42%}.worker-grid,.form-grid{grid-template-columns:1fr}.card{padding:14px}.section-tools{align-items:flex-start}.section-tools label{width:100%;justify-content:space-between}.section-tools select{flex:1;min-width:0}.scroll{margin-inline:-2px}td,th{padding:9px 8px}.button-row button{flex:1 1 auto}}
@media(prefers-reduced-motion:reduce){*,*:before,*:after{scroll-behavior:auto!important;transition:none!important}}
</style>
<section id="login" aria-labelledby="login-title"><p class="eyebrow">Private network control</p><h1 id="login-title">CHETOR sign in</h1><p>Enter the management token to view worker and bridge status.</p><form id="login-form"><label for="token">Management token</label><input id="token" type="password" autocomplete="current-password" required><button class="primary" type="submit">Sign in</button></form><p id="login-error" role="alert" aria-live="assertive"></p></section>
<main id="app" hidden>
<header class="topbar"><div><p class="eyebrow">Tor network operations</p><h1>CHETOR pool</h1></div><div class="top-actions"><button onclick="load()">Refresh status</button><button class="primary" onclick="post('/api/refresh','')">Refresh connections</button><button onclick="post('/api/test-all','')">Retest bridges</button><button onclick="logout()">Log out</button></div></header>
<p id="action-message" role="status" aria-live="polite"></p><p id="summary" aria-live="polite">Loading pool status…</p>
<section class="section" aria-labelledby="workers-heading"><h2 id="workers-heading">Worker pool <span class="muted">· 4 serving, 2 testing</span></h2><div id="workers" class="worker-grid"></div></section>
<section class="section" aria-labelledby="bridges-heading"><div class="section-tools"><h2 id="bridges-heading">Bridge inventory</h2><label for="sort">Sort bridges <select id="sort" onchange="renderBridges()"><option value="rank">Rank / score</option><option value="latency">Latency</option><option value="reliability">Reliability</option><option value="last_test">Last tested</option></select></label></div>
<div class="scroll" role="region" aria-label="Bridge inventory table" tabindex="0"><table><thead><tr><th scope="col">Select</th><th scope="col">Identifier</th><th scope="col">Endpoint</th><th scope="col">Transport</th><th scope="col">Rank</th><th scope="col">Latency history</th><th scope="col">Success / failures</th><th scope="col">Reliability</th><th scope="col">Last tested</th><th scope="col">Result</th><th scope="col">Assigned</th><th scope="col"><span class="muted">Actions</span></th></tr></thead><tbody id="bridges"></tbody></table></div>
<div class="button-row" style="margin-top:12px"><button onclick="testSelected()">Test selected</button><button class="danger" onclick="removeSelected()">Remove selected</button></div></section>
<section class="section card" aria-labelledby="add-heading"><h2 id="add-heading">Add bridges</h2><p class="muted">Paste one or more obfs4 or WebTunnel lines. New bridges enter the shared tester queue.</p><label class="sr-only" for="input">Bridge lines</label><textarea id="input" placeholder="Paste bridge lines" spellcheck="false"></textarea><div class="button-row" style="margin-top:10px"><button class="primary" onclick="addBridges()">Add and queue bridges</button><span id="import-result" role="status" aria-live="polite"></span></div></section>
<section class="section card" aria-labelledby="rejected-heading"><h2 id="rejected-heading">Quarantined bridges</h2><p class="muted">Restore requires the complete bridge line and management authentication. Saved score history remains.</p><label for="recover-input">Bridge line</label><input id="recover-input" type="password" autocomplete="off" placeholder="Paste rejected bridge line"><button style="margin-top:9px" onclick="recoverBridge()">Restore bridge</button><div id="rejected"></div></section>
<details class="section"><summary>Settings and testers</summary><p class="toolbar-note">Both testers share one synchronized queue. Neither tester routes client traffic.</p><form id="settings" class="form-grid"><label>Health-check interval (seconds)<input name="health_check_seconds" type="number" min="5" max="3600"></label><label>Connection failure threshold<input name="failure_threshold" type="number" min="1" max="20"></label><label>Slow latency threshold (ms)<input name="slow_latency_ms" type="number" min="100" max="60000"></label><label>Excellent latency threshold (ms)<input name="excellent_latency_ms" type="number" min="100" max="60000"></label><label>Slow checks before recovery<input name="slow_checks_threshold" type="number" min="1" max="10"></label><label>Good checks to recover<input name="recovery_success_checks" type="number" min="1" max="10"></label><label>Bootstrap timeout (seconds)<input name="bootstrap_timeout_seconds" type="number" min="30" max="3600"></label><label>Tester interval (seconds)<input name="tester_interval_seconds" type="number" min="5" max="86400"></label><label>Bridge cooldown (seconds)<input name="bridge_cooldown_seconds" type="number" min="0" max="86400"></label><label>Minimum tests before quarantine<input name="auto_remove_min_tests" type="number" min="3" max="100"></label><label>Quarantine below score<input name="auto_remove_below_score" type="number" min="0" max="100"></label><label class="inline-label"><input name="auto_remove_low_score" type="checkbox">Automatically quarantine low-ranked bridges</label><label class="inline-label"><input name="automatic_rotation" type="checkbox">Rotate unhealthy workers automatically</label><label>Preferred Xray strategy<select name="selection_strategy"><option>leastPing</option><option>leastLoad</option></select></label><div class="button-row"><button class="primary" type="button" onclick="saveSettings()">Save settings</button><button id="tester-toggle" type="button" onclick="post('/api/tester-toggle','')">Pause testers</button></div></form></details>
</main>
<script>

let token='';const login=document.querySelector('#login'),app=document.querySelector('#app'),error=document.querySelector('#login-error');let dashboardData=null;
function showMessage(message,isError=false){const el=document.querySelector('#action-message');el.textContent=message;el.style.color=isError?'var(--danger)':'var(--accent)';}
function showLogin(message=''){token='';app.hidden=true;login.hidden=false;error.textContent=message;document.querySelector('#token').value='';document.querySelector('#workers').replaceChildren();document.querySelector('#bridges').replaceChildren();document.querySelector('#rejected').replaceChildren();document.querySelector('#summary').textContent='';document.querySelector('#action-message').textContent='';document.querySelector('#input').value='';document.querySelector('#recover-input').value='';document.querySelector('#settings').reset();dashboardData=null;}
function escapeHtml(value){return String(value??'').replace(/[&<>"']/g,char=>({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[char]));}
function endpoint(bridge){const host=String(bridge.endpoint_host||'');return `${host.includes(':')?'['+escapeHtml(host)+']':escapeHtml(host)}:${bridge.endpoint_port??'?'}`;}
function formatTime(epoch){return epoch?new Date(epoch*1000).toLocaleString():'Never';}
async function request(url,options={}){options.headers={...(options.headers||{})};if(token)options.headers.Authorization='Bearer '+token;return fetch(url,options);}
async function call(url,options={}){try{const response=await request(url,options);if(response.status===401){showLogin('Session expired or token rejected. Sign in again.');return null;}return response;}catch(_){showMessage('Cannot reach CHETOR. Check the connection and try again.',true);return null;}}
async function post(url,body){const button=document.activeElement instanceof HTMLButtonElement?document.activeElement:null;if(button)button.disabled=true;try{const response=await call(url,{method:'POST',body});if(!response)return null;const data=await response.json().catch(()=>({}));if(!response.ok){showMessage(data.error||'Request failed. Check the settings and retry.',true);return null;}showMessage(url==='/api/refresh'?'Connection refresh queued.':url==='/api/test-all'?'Bridge retests queued.':url==='/api/tester-toggle'?'Tester control updated.':'Request completed.');await load();return data;}finally{if(button)button.disabled=false;}}
async function logout(){showLogin('You have been logged out.');}
document.querySelector('#login-form').addEventListener('submit',async event=>{event.preventDefault();error.textContent='';const supplied=document.querySelector('#token').value;try{const response=await request('/api/login',{method:'POST',body:supplied});if(!response.ok){showLogin('Invalid management token. Try again.');return;}token=supplied;document.querySelector('#token').value='';login.hidden=true;app.hidden=false;await load();}catch(_){showLogin('Cannot reach CHETOR. Check the connection and try again.');}});
async function addBridges(){const result=await post('/api/bridges',document.querySelector('#input').value);if(result){document.querySelector('#import-result').textContent=`Added ${result.added}; duplicates ${result.duplicate}; rejected ${result.rejected}; invalid ${result.invalid}.`;document.querySelector('#input').value='';}}
async function recoverBridge(){const input=document.querySelector('#recover-input');const line=input.value.trim();if(!line){showMessage('Paste a complete bridge line to restore it.',true);return;}const result=await post('/api/recover',line);if(result)input.value='';}
async function testSelected(){const ids=[...document.querySelectorAll('#bridges input:checked')].map(input=>input.dataset.id);if(!ids.length){showMessage('Select one or more bridges first.',true);return;}const result=await post('/api/test-selected',ids.join(','));if(result)showMessage(`${result.queued??0} selected bridge tests queued.`);}
async function removeSelected(){const ids=[...document.querySelectorAll('#bridges input:checked')].map(input=>input.dataset.id);if(!ids.length){showMessage('Select one or more bridges first.',true);return;}for(const id of ids){const response=await call('/api/remove',{method:'POST',body:id});if(!response)return;if(!response.ok){const data=await response.json().catch(()=>({}));showMessage(data.error||'Bridge removal failed.',true);await load();return;}}showMessage(`${ids.length} bridge${ids.length===1?'':'s'} removed.`);await load();}
async function saveSettings(){const form=document.querySelector('#settings');const keys=['health_check_seconds','failure_threshold','slow_latency_ms','excellent_latency_ms','slow_checks_threshold','recovery_success_checks','bootstrap_timeout_seconds','tester_interval_seconds','bridge_cooldown_seconds','auto_remove_min_tests','auto_remove_below_score'];const rows=keys.map(key=>`${key}=${form.elements[key].value}`);rows.push(`auto_remove_low_score=${form.elements.auto_remove_low_score.checked}`,`automatic_rotation=${form.elements.automatic_rotation.checked}`,`selection_strategy=${form.elements.selection_strategy.value}`);const result=await post('/api/settings',rows.join('\n'));if(result)showMessage('Settings saved.');}
function sortedBridges(items){const key=document.querySelector('#sort').value;return [...items].sort((a,b)=>{if(key==='latency')return (a.avg_latency_ms??Infinity)-(b.avg_latency_ms??Infinity);if(key==='reliability'){const rate=x=>x.successes/Math.max(1,x.successes+x.connection_failures+x.bootstrap_failures);return rate(b)-rate(a);}if(key==='last_test')return b.last_test-a.last_test;return b.score-a.score;});}
function renderBridges(){if(!dashboardData)return;const body=document.querySelector('#bridges');const bridges=sortedBridges(dashboardData.bridges||[]);if(!bridges.length){body.innerHTML='<tr><td colspan="12" class="muted">No eligible bridges. Add bridge lines above to start testing.</td></tr>';return;}body.innerHTML=bridges.map(bridge=>`<tr><td><input type="checkbox" aria-label="Select ${escapeHtml(bridge.short_id)}" data-id="${escapeHtml(bridge.id)}"></td><td><strong>${escapeHtml(bridge.short_id)}</strong></td><td>${endpoint(bridge)}${bridge.webtunnel_host?`<br><small>WebTunnel host: ${escapeHtml(bridge.webtunnel_host)}</small>`:''}</td><td>${escapeHtml(bridge.type)}${bridge.transport_mode?`<br><small>Mode: ${escapeHtml(bridge.transport_mode)}</small>`:''}<br><small>Credentials hidden</small></td><td><strong>${escapeHtml(bridge.rank)}</strong> · ${bridge.score}/100<br><small>weighted ${Number(bridge.rank_score).toFixed(1)}</small></td><td>${(bridge.latency_history||[]).filter(sample=>sample.latency_ms!=null).map(sample=>`${sample.latency_ms} ms`).join('<br>')||'—'}</td><td>${bridge.successes} / ${bridge.connection_failures+bridge.bootstrap_failures}<br><small>${bridge.tester_tests} independent tests</small></td><td>Bootstrap ${Math.round(bridge.bootstrap_reliability*100)}%<br>Connectivity ${Math.round(bridge.connectivity_reliability*100)}%<br><small>Failure streak ${bridge.failure_streak}</small></td><td>${formatTime(bridge.last_test)}</td><td>${escapeHtml(bridge.result)}</td><td>${bridge.assigned_worker??'—'}</td><td><div class="button-row"><button aria-label="Test ${escapeHtml(bridge.short_id)}" onclick="post('/api/test','${escapeHtml(bridge.id)}')">Test</button><button class="danger" aria-label="Remove ${escapeHtml(bridge.short_id)}" onclick="post('/api/remove','${escapeHtml(bridge.id)}')">Remove</button></div></td></tr>`).join('');}
function renderWorkers(data){const el=document.querySelector('#workers');el.innerHTML=(data.workers||[]).map(worker=>{const bridge=(data.bridges||[]).find(candidate=>candidate.id===worker.bridge_key);const tester=worker.id>=5;const statusOkay=/healthy|acceptable|passed|success/i.test(worker.status);return `<section class="card"><div class="worker-head"><div><span class="worker-kind">${tester?'Bridge tester':'Serving worker'}</span><br><strong>Tor ${worker.id}</strong></div><span class="worker-tag">${escapeHtml(worker.bridge_type||'No bridge')}</span></div><p class="state ${statusOkay?'ok':'bad'}">${escapeHtml(worker.status)}</p><label class="progress-label" for="bootstrap-${worker.id}"><span>Bootstrap</span><strong>${worker.bootstrap}%</strong></label><progress id="bootstrap-${worker.id}" max="100" value="${worker.bootstrap}" aria-label="Tor ${worker.id} bootstrap progress">${worker.bootstrap}%</progress><dl class="worker-stats"><div><dt>Bridge</dt><dd>${escapeHtml(worker.bridge_id||'—')}</dd></div><div><dt>Latency</dt><dd>${worker.latency_ms==null?'—':`${worker.latency_ms} ms`}</dd></div><div><dt>Endpoint</dt><dd>${bridge?endpoint(bridge):'—'}</dd></div><div><dt>Failures</dt><dd>${worker.failures} total · ${worker.connection_failures} connection</dd></div><div><dt>Reliability</dt><dd>${escapeHtml(worker.reliability_state)} · ${worker.slow_checks} slow</dd></div><div><dt>Recovery</dt><dd>${worker.recovery_checks}/${worker.recovery_required} checks</dd></div><div><dt>Stage</dt><dd>${escapeHtml(worker.stage||'—')}</dd></div><div><dt>Rotations / last</dt><dd>${worker.rotations} · ${formatTime(worker.last_rotation)}</dd></div></dl><small class="status-detail">${tester?`Queue ${data.tester_queue} · ${data.active_tests} tests active`:`Rotation: ${escapeHtml(worker.rotation_reason||'—')}`}<br>Last check ${formatTime(worker.last_check)}</small><div class="button-row" style="margin-top:10px">${tester?(worker.bridge_key?`<button onclick="post('/api/test','${escapeHtml(worker.bridge_key)}')">Retest candidate</button>`:''):`<button onclick="post('/api/refresh','${worker.id}')">Refresh worker</button><button onclick="post('/api/rotate','${worker.id}')">Rotate bridge</button>`}</div></section>`;}).join('');}
function renderRejected(items){const el=document.querySelector('#rejected');if(!items?.length){el.innerHTML='<p class="muted">No quarantined bridges.</p>';return;}el.innerHTML='<ul>'+items.map(bridge=>`<li><strong>${escapeHtml(bridge.id)}</strong> · ${bridge.score}/100 (${escapeHtml(bridge.rank)}) · ${escapeHtml(bridge.reason)} · ${formatTime(bridge.rejected_at)}</li>`).join('')+'</ul>';}
async function load(){if(!token)return;const response=await call('/api/status');if(!response)return;if(!response.ok){showMessage('Status refresh failed. Try again.',true);return;}try{const data=await response.json();dashboardData=data;document.querySelector('#summary').textContent=`${data.healthy_workers}/4 serving healthy · ${data.bridge_count} eligible bridges · ${data.active_tests} tests active · queue ${data.tester_queue} · testers ${data.tester_paused?'paused':'running'} · Xray ${data.xray_running?'up':'down'} · preferred ${data.xray_selected||'unknown'} · uptime ${data.uptime_seconds}s · CPU ${data.metrics.cpu_percent??'—'}% · memory ${data.metrics.memory_bytes?Math.round(data.metrics.memory_bytes/1048576)+' MiB':'—'}`;renderWorkers(data);renderBridges();renderRejected(data.rejected_bridges);for(const [key,value] of Object.entries(data.settings)){const field=document.querySelector('#settings').elements[key];if(!field)continue;if(field.type==='checkbox')field.checked=value;else if(!field.matches(':focus'))field.value=value;}document.querySelector('#tester-toggle').textContent=data.tester_paused?'Resume testers':'Pause testers';}catch(_){showMessage('CHETOR returned an unreadable status response.',true);}}
setInterval(()=>{if(token)load();},5000);

</script>"##;

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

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
        assert!(html.contains("onclick=\"logout()\""));
        assert!(!html.contains("localStorage"));
        assert!(!html.contains("prompt("));
        assert!(!html.contains("worker data"));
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
}
