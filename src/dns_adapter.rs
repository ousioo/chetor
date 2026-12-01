//! Loopback SOCKS5 adapter that resolves names through one paired Tor DNSPort
//! and connects through that same Tor worker using a validated numeric address.

use std::fs::File;
use std::io::{self, Read, Write};
use std::net::{
    IpAddr, Ipv4Addr, Ipv6Addr, Shutdown, SocketAddr, TcpListener, TcpStream, UdpSocket,
};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

const MAX_DNS_PACKET: usize = 4096;
const MAX_DNS_RECORDS: usize = 256;
const MAX_ADDRESS_CANDIDATES: usize = 16;
const MAX_DNS_TIMEOUT: Duration = Duration::from_secs(60);
const MAX_DNS_RESOLUTION_TIMEOUT: Duration = Duration::from_secs(120);
const MAX_CONNECT_TIMEOUT: Duration = Duration::from_secs(120);
const MAX_IO_TIMEOUT: Duration = Duration::from_secs(120);
const IO_POLL: Duration = Duration::from_millis(100);
const MAX_DAEMON_CONNECTIONS: usize = 128;
static ACTIVE_DAEMON_CONNECTIONS: AtomicUsize = AtomicUsize::new(0);
#[cfg(test)]
pub(crate) static ADAPTER_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
pub(crate) fn active_daemon_connections_for_test() -> usize {
    ACTIVE_DAEMON_CONNECTIONS.load(Ordering::Acquire)
}

#[derive(Clone, Debug)]
pub struct AdapterConfig {
    /// Stable internal worker ID; never a destination or secret.
    pub worker_id: String,
    pub(crate) diagnostics: Arc<Mutex<Option<Arc<crate::diagnostics::Diagnostics>>>>,
    /// Must be an IPv4 or IPv6 loopback address.
    pub bind: SocketAddr,
    /// This worker's loopback-only Tor DNSPort.
    pub tor_dns: SocketAddr,
    /// This same worker's loopback-only Tor SOCKS listener.
    pub tor_socks: SocketAddr,
    pub max_connections: usize,
    pub dns_timeout: Duration,
    pub dns_resolution_timeout: Duration,
    pub connect_timeout: Duration,
    pub handshake_timeout: Duration,
}

#[derive(Clone, Copy, Debug)]
pub struct AdapterTimeouts {
    pub dns_query: Duration,
    pub dns_resolution: Duration,
    pub tor_socks_connect: Duration,
    pub tor_socks_handshake: Duration,
}

impl Default for AdapterTimeouts {
    fn default() -> Self {
        Self {
            dns_query: Duration::from_secs(30),
            dns_resolution: Duration::from_secs(60),
            tor_socks_connect: Duration::from_secs(30),
            tor_socks_handshake: Duration::from_secs(30),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdapterFailureCategory {
    DnsTimeout,
    InvalidDnsResponse,
    ProhibitedAddress,
    EmptyDnsResponse,
    UpstreamSocksFailure,
    WorkerUnavailable,
    Cancellation,
}

impl AdapterFailureCategory {
    fn as_str(self) -> &'static str {
        match self {
            Self::DnsTimeout => "dns_timeout",
            Self::InvalidDnsResponse => "invalid_dns_response",
            Self::ProhibitedAddress => "prohibited_address",
            Self::EmptyDnsResponse => "empty_dns_response",
            Self::UpstreamSocksFailure => "upstream_socks_failure",
            Self::WorkerUnavailable => "worker_unavailable",
            Self::Cancellation => "cancellation",
        }
    }
}

fn record_failure(
    config: &AdapterConfig,
    stage: &str,
    category: AdapterFailureCategory,
    elapsed: Duration,
) {
    let worker = config.worker_id.as_bytes();
    let safe_id = if !worker.is_empty()
        && worker.len() <= 32
        && worker
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(*b, b'-' | b'_'))
    {
        config.worker_id.as_str()
    } else {
        "unknown"
    };
    if let Some(history) = config.diagnostics.lock().unwrap().as_ref() {
        history.record(
            "dns_adapter",
            Some(safe_id.to_string()),
            "failure",
            category.as_str(),
        );
    }
    eprintln!(
        "dns-adapter failure worker={safe_id} stage={stage} category={} elapsed_ms={}",
        category.as_str(),
        elapsed.as_millis()
    );
}

fn classify_dns_error(error: &io::Error) -> AdapterFailureCategory {
    if matches!(
        error.kind(),
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
    ) {
        AdapterFailureCategory::DnsTimeout
    } else {
        let message = error.to_string();
        if message.contains("prohibited address") {
            AdapterFailureCategory::ProhibitedAddress
        } else if message.contains("no usable address") || message.contains("no address") {
            AdapterFailureCategory::EmptyDnsResponse
        } else if error.kind() == io::ErrorKind::InvalidData {
            AdapterFailureCategory::InvalidDnsResponse
        } else {
            AdapterFailureCategory::WorkerUnavailable
        }
    }
}

impl AdapterConfig {
    fn validate(&self) -> io::Result<()> {
        if !self.bind.ip().is_loopback()
            || !self.tor_dns.ip().is_loopback()
            || !self.tor_socks.ip().is_loopback()
            || self.tor_dns.port() == 0
            || self.tor_socks.port() == 0
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "adapter and Tor endpoints must be loopback addresses",
            ));
        }
        if self.max_connections == 0 || self.max_connections > 64 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "max_connections must be between 1 and 64",
            ));
        }
        if [
            self.dns_timeout,
            self.connect_timeout,
            self.handshake_timeout,
        ]
        .iter()
        .any(Duration::is_zero)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "adapter timeouts must be non-zero",
            ));
        }
        if self.dns_timeout > MAX_DNS_TIMEOUT
            || self.dns_resolution_timeout > MAX_DNS_RESOLUTION_TIMEOUT
            || self.dns_resolution_timeout < self.dns_timeout
            || self.connect_timeout > MAX_CONNECT_TIMEOUT
            || self.handshake_timeout > MAX_IO_TIMEOUT
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "adapter timeout exceeds its configured safety bound",
            ));
        }
        Ok(())
    }
}

pub struct AdapterHandle {
    #[cfg(test)]
    local_addr: SocketAddr,
    #[cfg(test)]
    active_connections: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
    accept_thread: Option<JoinHandle<()>>,
}

impl AdapterHandle {
    #[cfg(test)]
    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    pub fn is_running(&self) -> bool {
        !self.stop.load(Ordering::Acquire)
            && self
                .accept_thread
                .as_ref()
                .is_some_and(|thread| !thread.is_finished())
    }

    /// Stop accepting, cancel active relays, and join all owned threads.
    pub fn shutdown(mut self) -> io::Result<()> {
        self.stop.store(true, Ordering::Release);
        if let Some(handle) = self.accept_thread.take() {
            handle
                .join()
                .map_err(|_| io::Error::other("adapter accept thread panicked"))?;
        }
        Ok(())
    }
}

impl Drop for AdapterHandle {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(handle) = self.accept_thread.take() {
            let _ = handle.join();
        }
    }
}

pub fn start(config: AdapterConfig) -> io::Result<AdapterHandle> {
    config.validate()?;
    let listener = TcpListener::bind(config.bind)?;
    listener.set_nonblocking(true)?;
    #[cfg(test)]
    let local_addr = listener.local_addr()?;
    let active_connections = Arc::new(AtomicUsize::new(0));
    let thread_active_connections = Arc::clone(&active_connections);
    let stop = Arc::new(AtomicBool::new(false));
    let thread_stop = Arc::clone(&stop);
    let accept_thread = thread::Builder::new()
        .name("chetor-dns-adapter".into())
        .spawn(move || accept_loop(listener, config, thread_stop, thread_active_connections))?;
    Ok(AdapterHandle {
        #[cfg(test)]
        local_addr,
        #[cfg(test)]
        active_connections,
        stop,
        accept_thread: Some(accept_thread),
    })
}

fn accept_loop(
    listener: TcpListener,
    config: AdapterConfig,
    stop: Arc<AtomicBool>,
    active: Arc<AtomicUsize>,
) {
    let mut connections: Vec<JoinHandle<()>> = Vec::new();
    while !stop.load(Ordering::Acquire) {
        let mut running = Vec::with_capacity(connections.len());
        for handle in connections.drain(..) {
            if handle.is_finished() {
                let _ = handle.join();
            } else {
                running.push(handle);
            }
        }
        connections = running;
        match listener.accept() {
            Ok((stream, _)) => {
                if !reserve_daemon_connection() {
                    drop(stream);
                    continue;
                }
                let now = active.fetch_add(1, Ordering::AcqRel);
                if now >= config.max_connections {
                    active.fetch_sub(1, Ordering::AcqRel);
                    ACTIVE_DAEMON_CONNECTIONS.fetch_sub(1, Ordering::AcqRel);
                    drop(stream);
                    continue;
                }
                let worker_config = config.clone();
                let worker_stop = Arc::clone(&stop);
                let worker_active = Arc::clone(&active);
                match thread::Builder::new()
                    .name("chetor-dns-adapter-client".into())
                    .spawn(move || {
                        let _guard = ActiveGuard(worker_active);
                        let _ = handle_client(stream, &worker_config, &worker_stop);
                    }) {
                    Ok(handle) => connections.push(handle),
                    Err(_) => {
                        active.fetch_sub(1, Ordering::AcqRel);
                        ACTIVE_DAEMON_CONNECTIONS.fetch_sub(1, Ordering::AcqRel);
                    }
                }
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(10));
            }
            Err(_) => thread::sleep(Duration::from_millis(25)),
        }
    }
    for handle in connections {
        let _ = handle.join();
    }
}

struct ActiveGuard(Arc<AtomicUsize>);
impl Drop for ActiveGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
        ACTIVE_DAEMON_CONNECTIONS.fetch_sub(1, Ordering::AcqRel);
    }
}

fn reserve_daemon_connection() -> bool {
    reserve_connection(&ACTIVE_DAEMON_CONNECTIONS, MAX_DAEMON_CONNECTIONS)
}

fn reserve_connection(active_count: &AtomicUsize, limit: usize) -> bool {
    let mut active = active_count.load(Ordering::Acquire);
    loop {
        if active >= limit {
            return false;
        }
        match active_count.compare_exchange_weak(
            active,
            active + 1,
            Ordering::AcqRel,
            Ordering::Acquire,
        ) {
            Ok(_) => return true,
            Err(current) => active = current,
        }
    }
}

fn handle_client(
    mut client: TcpStream,
    config: &AdapterConfig,
    stop: &AtomicBool,
) -> io::Result<()> {
    let connection_started = std::time::Instant::now();
    set_stream_timeouts(&client, Some(IO_POLL))?;
    let client_deadline = std::time::Instant::now() + config.handshake_timeout;
    let mut hello = [0u8; 2];
    read_cancellable(&mut client, &mut hello, client_deadline, stop)?;
    if hello[0] != 5 || hello[1] == 0 {
        return Err(invalid_data("invalid SOCKS5 greeting"));
    }
    let mut methods = vec![0; hello[1] as usize];
    read_cancellable(&mut client, &mut methods, client_deadline, stop)?;
    if !methods.contains(&0) {
        write_cancellable(&mut client, &[5, 0xff], client_deadline, stop)?;
        return Ok(());
    }
    write_cancellable(&mut client, &[5, 0], client_deadline, stop)?;

    let mut head = [0u8; 4];
    read_cancellable(&mut client, &mut head, client_deadline, stop)?;
    if head[0] != 5 || head[2] != 0 || head[1] != 1 {
        socks_reply(&mut client, 7, None, client_deadline, stop)?;
        return Ok(());
    }
    let host = read_socks_host(&mut client, head[3], client_deadline, stop)?;
    let mut port = [0u8; 2];
    read_cancellable(&mut client, &mut port, client_deadline, stop)?;
    let port = u16::from_be_bytes(port);
    if port == 0 {
        socks_reply(&mut client, 1, None, client_deadline, stop)?;
        return Ok(());
    }

    let parsed_ip = host.parse::<IpAddr>().ok();
    let onion = if parsed_ip.is_none() {
        valid_v3_onion(&host)
    } else {
        false
    };
    if parsed_ip.is_none() && host.ends_with(".onion") && !onion {
        record_failure(
            config,
            "address_policy",
            AdapterFailureCategory::ProhibitedAddress,
            connection_started.elapsed(),
        );
        socks_reply(&mut client, 2, None, client_deadline, stop)?;
        return Ok(());
    }

    let upstream = if let Some(ip) = parsed_ip {
        let connect_started = std::time::Instant::now();
        let ip = normalize_ip(ip);
        if !is_public_destination(ip) {
            record_failure(
                config,
                "address_policy",
                AdapterFailureCategory::ProhibitedAddress,
                connection_started.elapsed(),
            );
            socks_reply(&mut client, 2, None, client_deadline, stop)?;
            return Ok(());
        }
        match connect_numeric(config, ip, port, stop, config.connect_timeout) {
            Ok(stream) => stream,
            Err(error) => {
                record_failure(
                    config,
                    "tor_socks",
                    classify_connect_error(&error, stop),
                    connect_started.elapsed(),
                );
                socks_reply(
                    &mut client,
                    socks_error_reply_code(&error),
                    None,
                    client_deadline,
                    stop,
                )?;
                return Ok(());
            }
        }
    } else if onion {
        let connect_started = std::time::Instant::now();
        match connect_onion(config, &host, port, stop) {
            Ok(stream) => stream,
            Err(error) => {
                record_failure(
                    config,
                    "tor_socks",
                    classify_connect_error(&error, stop),
                    connect_started.elapsed(),
                );
                socks_reply(
                    &mut client,
                    socks_error_reply_code(&error),
                    None,
                    client_deadline,
                    stop,
                )?;
                return Ok(());
            }
        }
    } else {
        let dns_started = std::time::Instant::now();
        let addresses = match resolve_through_tor(config, &host, stop) {
            Ok(addresses) => addresses,
            Err(error) => {
                let category = if stop.load(Ordering::Acquire) {
                    AdapterFailureCategory::Cancellation
                } else {
                    classify_dns_error(&error)
                };
                record_failure(config, "dns", category, dns_started.elapsed());
                if category == AdapterFailureCategory::Cancellation {
                    return Ok(());
                }
                let reply = if category == AdapterFailureCategory::ProhibitedAddress {
                    2
                } else {
                    4
                };
                socks_reply(&mut client, reply, None, client_deadline, stop)?;
                return Ok(());
            }
        };
        let connect_started = std::time::Instant::now();
        let deadline = std::time::Instant::now() + config.connect_timeout;
        let mut connected = None;
        let mut last_connect_error = None;
        for ip in addresses {
            if stop.load(Ordering::Acquire) {
                return Ok(());
            }
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            if remaining.is_zero() {
                break;
            }
            match connect_numeric(config, ip, port, stop, remaining) {
                Ok(stream) => {
                    connected = Some(stream);
                    break;
                }
                Err(error) => last_connect_error = Some(error),
            }
        }
        match connected {
            Some(stream) => stream,
            None => {
                let error = last_connect_error.unwrap_or_else(|| {
                    io::Error::new(io::ErrorKind::TimedOut, "Tor SOCKS connection timed out")
                });
                let category = classify_connect_error(&error, stop);
                record_failure(config, "tor_socks", category, connect_started.elapsed());
                socks_reply(
                    &mut client,
                    socks_error_reply_code(&error),
                    None,
                    client_deadline,
                    stop,
                )?;
                return Ok(());
            }
        }
    };

    socks_reply(
        &mut client,
        0,
        Some(upstream.local_addr()?.ip()),
        client_deadline,
        stop,
    )?;
    relay(client, upstream, stop, config.handshake_timeout)
}

fn read_socks_host(
    stream: &mut TcpStream,
    atyp: u8,
    deadline: std::time::Instant,
    stop: &AtomicBool,
) -> io::Result<String> {
    let bytes = match atyp {
        1 => {
            let mut bytes = [0; 4];
            read_cancellable(stream, &mut bytes, deadline, stop)?;
            bytes.to_vec()
        }
        4 => {
            let mut bytes = [0; 16];
            read_cancellable(stream, &mut bytes, deadline, stop)?;
            bytes.to_vec()
        }
        3 => {
            let mut length = [0];
            read_cancellable(stream, &mut length, deadline, stop)?;
            if length[0] == 0 {
                return Err(invalid_data("empty SOCKS5 destination name"));
            }
            let mut bytes = vec![0; length[0] as usize];
            read_cancellable(stream, &mut bytes, deadline, stop)?;
            bytes
        }
        _ => return Err(invalid_data("unsupported SOCKS5 address type")),
    };
    if atyp == 1 {
        let ip = Ipv4Addr::new(bytes[0], bytes[1], bytes[2], bytes[3]);
        return Ok(ip.to_string());
    }
    if atyp == 4 {
        let octets: [u8; 16] = bytes.try_into().expect("fixed IPv6 length");
        return Ok(Ipv6Addr::from(octets).to_string());
    }
    let name = String::from_utf8(bytes).map_err(|_| invalid_data("non-ASCII destination name"))?;
    if name.is_empty() || !name.is_ascii() || name.bytes().any(|b| b.is_ascii_control()) {
        return Err(invalid_data("invalid destination name"));
    }
    Ok(name.trim_end_matches('.').to_ascii_lowercase())
}

fn resolve_through_tor(
    config: &AdapterConfig,
    hostname: &str,
    stop: &AtomicBool,
) -> io::Result<Vec<IpAddr>> {
    validate_dns_name(hostname)?;
    let resolution_deadline = std::time::Instant::now() + config.dns_resolution_timeout;
    let mut addresses = Vec::new();
    let mut got_a_nxdomain = false;
    for qtype in [1u16, 28u16] {
        if stop.load(Ordering::Acquire) {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "adapter stopping",
            ));
        }
        let remaining = resolution_deadline.saturating_duration_since(std::time::Instant::now());
        if remaining.is_zero() {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "DNS resolution deadline elapsed",
            ));
        }
        let reply = dns_query(
            config.tor_dns,
            hostname,
            qtype,
            config.dns_timeout.min(remaining),
            stop,
        )?;
        if reply.nxdomain {
            got_a_nxdomain |= qtype == 1;
        }
        addresses.extend(reply.addresses);
    }
    if got_a_nxdomain || addresses.is_empty() {
        return Err(invalid_data("Tor DNS returned no usable address"));
    }
    let mut normalized = Vec::new();
    for ip in addresses {
        let ip = normalize_ip(ip);
        if !is_public_destination(ip) {
            return Err(invalid_data("Tor DNS returned a prohibited address"));
        }
        if !normalized.contains(&ip) {
            normalized.push(ip);
            if normalized.len() > MAX_ADDRESS_CANDIDATES {
                return Err(invalid_data(
                    "Tor DNS returned too many destination addresses",
                ));
            }
        }
    }
    Ok(normalized)
}

struct DnsReply {
    addresses: Vec<IpAddr>,
    nxdomain: bool,
}

fn dns_query(
    server: SocketAddr,
    name: &str,
    qtype: u16,
    timeout: Duration,
    stop: &AtomicBool,
) -> io::Result<DnsReply> {
    let id = random_dns_id()?;
    let request = make_dns_query(name, qtype, id)?;
    let bind = if server.is_ipv4() {
        SocketAddr::from(([127, 0, 0, 1], 0))
    } else {
        SocketAddr::from(([0, 0, 0, 0, 0, 0, 0, 1], 0))
    };
    let socket = UdpSocket::bind(bind)?;
    socket.connect(server)?;
    socket.set_read_timeout(Some(IO_POLL.min(timeout)))?;
    socket.set_write_timeout(Some(timeout))?;
    socket.send(&request)?;
    let mut response = vec![0u8; u16::MAX as usize];
    let deadline = std::time::Instant::now() + timeout;
    let len = loop {
        if stop.load(Ordering::Acquire) {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "adapter stopping",
            ));
        }
        match socket.recv(&mut response) {
            Ok(len) => break len,
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
                ) =>
            {
                if std::time::Instant::now() >= deadline {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "Tor DNS query timed out",
                    ));
                }
            }
            Err(error) => return Err(error),
        }
    };
    if len > MAX_DNS_PACKET {
        return Err(invalid_data("DNS response exceeds configured packet bound"));
    }
    parse_dns_response(&response[..len], name, qtype, id)
}

fn random_dns_id() -> io::Result<u16> {
    let mut bytes = [0u8; 2];
    File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(u16::from_be_bytes(bytes))
}

fn make_dns_query(name: &str, qtype: u16, id: u16) -> io::Result<Vec<u8>> {
    validate_dns_name(name)?;
    let mut packet = Vec::with_capacity(name.len() + 18);
    packet.extend_from_slice(&id.to_be_bytes());
    packet.extend_from_slice(&[0x01, 0x00]); // RD; DNSPort performs recursive lookup.
    packet.extend_from_slice(&1u16.to_be_bytes());
    packet.extend_from_slice(&0u16.to_be_bytes());
    packet.extend_from_slice(&0u16.to_be_bytes());
    packet.extend_from_slice(&0u16.to_be_bytes());
    for label in name.trim_end_matches('.').split('.') {
        if label.is_empty() || label.len() > 63 {
            return Err(invalid_data("invalid DNS label"));
        }
        packet.push(label.len() as u8);
        packet.extend_from_slice(label.as_bytes());
    }
    packet.push(0);
    packet.extend_from_slice(&qtype.to_be_bytes());
    packet.extend_from_slice(&1u16.to_be_bytes());
    Ok(packet)
}

fn validate_dns_name(name: &str) -> io::Result<()> {
    let name = name.trim_end_matches('.');
    if name.is_empty() || name.len() > 253 || !name.is_ascii() {
        return Err(invalid_data("invalid or unsupported DNS name"));
    }
    for label in name.split('.') {
        if label.is_empty()
            || label.len() > 63
            || label.starts_with('-')
            || label.ends_with('-')
            || !label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            return Err(invalid_data("invalid DNS hostname label"));
        }
    }
    Ok(())
}

struct DnsRecord {
    owner: String,
    kind: u16,
    data: Vec<u8>,
    section: u8,
    cname: Option<String>,
}

fn parse_dns_response(packet: &[u8], name: &str, qtype: u16, id: u16) -> io::Result<DnsReply> {
    if packet.len() < 12 || packet.len() > MAX_DNS_PACKET {
        return Err(invalid_data("invalid DNS packet length"));
    }
    let got_id = u16_at(packet, 0)?;
    let flags = u16_at(packet, 2)?;
    if got_id != id || flags & 0x8000 == 0 || flags & 0x7800 != 0 || flags & 0x0200 != 0 {
        return Err(invalid_data(
            "DNS response identity, opcode or truncation invalid",
        ));
    }
    if flags & 0x0040 != 0 || u16_at(packet, 4)? != 1 {
        return Err(invalid_data("DNS response question count invalid"));
    }
    let an = u16_at(packet, 6)? as usize;
    let ns = u16_at(packet, 8)? as usize;
    let ar = u16_at(packet, 10)? as usize;
    if an + ns + ar > MAX_DNS_RECORDS {
        return Err(invalid_data("DNS response contains too many records"));
    }
    let mut offset = 12;
    let (question, after_name) = decode_dns_name(packet, offset)?;
    offset = after_name;
    if offset + 4 > packet.len()
        || !question.eq_ignore_ascii_case(name)
        || u16_at(packet, offset)? != qtype
        || u16_at(packet, offset + 2)? != 1
    {
        return Err(invalid_data("DNS response question mismatch"));
    }
    offset += 4;
    let mut records = Vec::with_capacity(an + ns + ar);
    for (section, count) in [(0u8, an), (1u8, ns), (2u8, ar)] {
        for _ in 0..count {
            let (owner, next) = decode_dns_name(packet, offset)?;
            offset = next;
            if offset + 10 > packet.len() {
                return Err(invalid_data("truncated DNS resource record"));
            }
            let kind = u16_at(packet, offset)?;
            let class = u16_at(packet, offset + 2)?;
            if matches!(kind, 1 | 28) && class != 1 {
                return Err(invalid_data("DNS address record class is not IN"));
            }
            let rdlen = u16_at(packet, offset + 8)? as usize;
            offset += 10;
            let end = offset
                .checked_add(rdlen)
                .filter(|end| *end <= packet.len())
                .ok_or_else(|| invalid_data("truncated DNS resource data"))?;
            let data = packet[offset..end].to_vec();
            if class == 1 && kind == 1 {
                if rdlen != 4 {
                    return Err(invalid_data("invalid DNS A record length"));
                }
                let ip = IpAddr::V4(Ipv4Addr::new(data[0], data[1], data[2], data[3]));
                if !is_public_destination(normalize_ip(ip)) {
                    return Err(invalid_data("DNS response contains prohibited address"));
                }
            }
            if class == 1 && kind == 28 {
                if rdlen != 16 {
                    return Err(invalid_data("invalid DNS AAAA record length"));
                }
                let octets: [u8; 16] = data.as_slice().try_into().expect("checked AAAA length");
                if !is_public_destination(normalize_ip(IpAddr::V6(Ipv6Addr::from(octets)))) {
                    return Err(invalid_data("DNS response contains prohibited address"));
                }
            }
            if section == 0 && (class != 1 || !matches!(kind, 1 | 5 | 28)) {
                return Err(invalid_data("unexpected DNS answer record type"));
            }
            let cname = if section == 0 && class == 1 && kind == 5 {
                let (target, consumed) = decode_dns_name(packet, offset)?;
                if consumed != end {
                    return Err(invalid_data("invalid DNS CNAME record length"));
                }
                Some(target.to_ascii_lowercase())
            } else {
                None
            };
            records.push(DnsRecord {
                owner: owner.to_ascii_lowercase(),
                kind,
                data,
                section,
                cname,
            });
            offset = end;
        }
    }
    if offset != packet.len() {
        return Err(invalid_data("trailing bytes in DNS response"));
    }
    let rcode = flags & 0x000f;
    if rcode != 0 && rcode != 3 {
        return Err(invalid_data("Tor DNS returned an error status"));
    }
    if rcode == 3 {
        return Ok(DnsReply {
            addresses: Vec::new(),
            nxdomain: true,
        });
    }
    let mut current = name.trim_end_matches('.').to_ascii_lowercase();
    let mut seen = Vec::new();
    let mut addresses = Vec::new();
    for _ in 0..16 {
        if seen.contains(&current) {
            return Err(invalid_data("DNS CNAME loop"));
        }
        seen.push(current.clone());
        let mut cname = None;
        for record in records
            .iter()
            .filter(|r| r.section == 0 && r.owner == current)
        {
            if record.kind == qtype {
                if qtype == 1 && record.data.len() == 4 {
                    addresses.push(IpAddr::V4(Ipv4Addr::new(
                        record.data[0],
                        record.data[1],
                        record.data[2],
                        record.data[3],
                    )));
                } else if qtype == 28 && record.data.len() == 16 {
                    let bytes: [u8; 16] = record.data.as_slice().try_into().expect("checked AAAA");
                    addresses.push(IpAddr::V6(Ipv6Addr::from(bytes)));
                }
            } else if record.kind == 5 {
                cname = record.cname.clone();
                break;
            }
        }
        match cname {
            Some(target) => current = target,
            None => break,
        }
        if seen.len() == 16 {
            return Err(invalid_data("DNS CNAME chain too long"));
        }
    }
    Ok(DnsReply {
        addresses,
        nxdomain: false,
    })
}

fn decode_dns_name(packet: &[u8], start: usize) -> io::Result<(String, usize)> {
    let mut labels = Vec::new();
    let mut cursor = start;
    let mut consumed = None;
    let mut visited = Vec::new();
    for _ in 0..128 {
        let length = *packet
            .get(cursor)
            .ok_or_else(|| invalid_data("truncated DNS name"))?;
        if length & 0xc0 == 0xc0 {
            let second = *packet
                .get(cursor + 1)
                .ok_or_else(|| invalid_data("truncated DNS compression pointer"))?;
            let target = (((length & 0x3f) as usize) << 8) | second as usize;
            if target >= packet.len() || visited.contains(&target) {
                return Err(invalid_data("invalid DNS compression pointer"));
            }
            consumed.get_or_insert(cursor + 2);
            visited.push(target);
            cursor = target;
            continue;
        }
        if length & 0xc0 != 0 {
            return Err(invalid_data("invalid DNS label encoding"));
        }
        cursor += 1;
        if length == 0 {
            let end = consumed.unwrap_or(cursor);
            return Ok((labels.join("."), end));
        }
        let end = cursor + length as usize;
        let label = packet
            .get(cursor..end)
            .ok_or_else(|| invalid_data("truncated DNS label"))?;
        if !label.is_ascii() || label.iter().any(|b| *b == 0 || b.is_ascii_control()) {
            return Err(invalid_data("invalid DNS label bytes"));
        }
        labels.push(String::from_utf8_lossy(label).into_owned());
        cursor = end;
    }
    Err(invalid_data("DNS compression depth exceeded"))
}

fn u16_at(packet: &[u8], offset: usize) -> io::Result<u16> {
    let pair = packet
        .get(offset..offset + 2)
        .ok_or_else(|| invalid_data("truncated DNS integer"))?;
    Ok(u16::from_be_bytes([pair[0], pair[1]]))
}

fn connect_numeric(
    config: &AdapterConfig,
    ip: IpAddr,
    port: u16,
    stop: &AtomicBool,
    timeout: Duration,
) -> io::Result<TcpStream> {
    if stop.load(Ordering::Acquire) || !is_public_destination(ip) {
        return Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "destination rejected",
        ));
    }
    let mut tor = TcpStream::connect_timeout(&config.tor_socks, timeout)?;
    set_stream_timeouts(&tor, Some(IO_POLL))?;
    let handshake_deadline = std::time::Instant::now() + config.handshake_timeout;
    write_cancellable(&mut tor, &[5, 1, 0], handshake_deadline, stop)?;
    let mut method = [0; 2];
    read_cancellable(&mut tor, &mut method, handshake_deadline, stop)?;
    if method != [5, 0] {
        return Err(invalid_data("paired Tor SOCKS endpoint rejected no-auth"));
    }
    let mut request = vec![5, 1, 0];
    match ip {
        IpAddr::V4(ip) => {
            request.push(1);
            request.extend_from_slice(&ip.octets());
        }
        IpAddr::V6(ip) => {
            request.push(4);
            request.extend_from_slice(&ip.octets());
        }
    }
    request.extend_from_slice(&port.to_be_bytes());
    write_cancellable(&mut tor, &request, handshake_deadline, stop)?;
    read_socks_reply(&mut tor, handshake_deadline, stop)?;
    set_stream_timeouts(&tor, Some(IO_POLL))?;
    Ok(tor)
}

fn connect_onion(
    config: &AdapterConfig,
    hostname: &str,
    port: u16,
    stop: &AtomicBool,
) -> io::Result<TcpStream> {
    if stop.load(Ordering::Acquire) || !valid_v3_onion(hostname) {
        return Err(invalid_data("invalid onion destination"));
    }
    let mut tor = TcpStream::connect_timeout(&config.tor_socks, config.connect_timeout)?;
    set_stream_timeouts(&tor, Some(IO_POLL))?;
    let handshake_deadline = std::time::Instant::now() + config.handshake_timeout;
    write_cancellable(&mut tor, &[5, 1, 0], handshake_deadline, stop)?;
    let mut method = [0; 2];
    read_cancellable(&mut tor, &mut method, handshake_deadline, stop)?;
    if method != [5, 0] {
        return Err(invalid_data("paired Tor SOCKS endpoint rejected no-auth"));
    }
    let name = hostname.as_bytes();
    let mut request = vec![5, 1, 0, 3, name.len() as u8];
    request.extend_from_slice(name);
    request.extend_from_slice(&port.to_be_bytes());
    write_cancellable(&mut tor, &request, handshake_deadline, stop)?;
    read_socks_reply(&mut tor, handshake_deadline, stop)?;
    set_stream_timeouts(&tor, Some(IO_POLL))?;
    Ok(tor)
}

fn read_socks_reply(
    stream: &mut TcpStream,
    deadline: std::time::Instant,
    stop: &AtomicBool,
) -> io::Result<()> {
    let mut reply = [0; 4];
    read_cancellable(stream, &mut reply, deadline, stop)?;
    if reply[0] != 5 || reply[2] != 0 {
        return Err(invalid_data("invalid upstream SOCKS5 reply"));
    }
    match reply[3] {
        1 => {
            let mut rest = [0; 6];
            read_cancellable(stream, &mut rest, deadline, stop)?;
        }
        4 => {
            let mut rest = [0; 18];
            read_cancellable(stream, &mut rest, deadline, stop)?;
        }
        3 => {
            let mut len = [0];
            read_cancellable(stream, &mut len, deadline, stop)?;
            let mut rest = vec![0; len[0] as usize + 2];
            read_cancellable(stream, &mut rest, deadline, stop)?;
        }
        _ => return Err(invalid_data("invalid upstream SOCKS5 bound address")),
    }
    if reply[1] != 0 {
        return Err(io::Error::new(
            io::ErrorKind::ConnectionRefused,
            format!("Tor SOCKS CONNECT failed with reply code {}", reply[1]),
        ));
    }
    Ok(())
}

fn socks_reply(
    stream: &mut TcpStream,
    code: u8,
    bound: Option<IpAddr>,
    deadline: std::time::Instant,
    stop: &AtomicBool,
) -> io::Result<()> {
    let mut reply = vec![5, code, 0];
    match bound {
        Some(IpAddr::V4(ip)) => {
            reply.push(1);
            reply.extend_from_slice(&ip.octets());
        }
        Some(IpAddr::V6(ip)) => {
            reply.push(4);
            reply.extend_from_slice(&ip.octets());
        }
        None => reply.extend_from_slice(&[1, 0, 0, 0, 0]),
    }
    reply.extend_from_slice(&0u16.to_be_bytes());
    write_cancellable(stream, &reply, deadline, stop)
}

fn read_cancellable(
    stream: &mut TcpStream,
    buffer: &mut [u8],
    deadline: std::time::Instant,
    stop: &AtomicBool,
) -> io::Result<()> {
    stream.set_read_timeout(Some(IO_POLL))?;
    let mut read = 0;
    while read < buffer.len() {
        if stop.load(Ordering::Acquire) {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "adapter stopping",
            ));
        }
        if std::time::Instant::now() >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "I/O deadline elapsed",
            ));
        }
        match stream.read(&mut buffer[read..]) {
            Ok(0) => return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "peer closed")),
            Ok(count) => read += count,
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
                ) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

fn write_cancellable(
    stream: &mut TcpStream,
    buffer: &[u8],
    deadline: std::time::Instant,
    stop: &AtomicBool,
) -> io::Result<()> {
    stream.set_write_timeout(Some(IO_POLL))?;
    let mut written = 0;
    while written < buffer.len() {
        if stop.load(Ordering::Acquire) {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "adapter stopping",
            ));
        }
        if std::time::Instant::now() >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "I/O deadline elapsed",
            ));
        }
        match stream.write(&buffer[written..]) {
            Ok(0) => return Err(io::Error::new(io::ErrorKind::WriteZero, "peer closed")),
            Ok(count) => written += count,
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
                ) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

fn classify_connect_error(error: &io::Error, stop: &AtomicBool) -> AdapterFailureCategory {
    if stop.load(Ordering::Acquire) || error.kind() == io::ErrorKind::Interrupted {
        AdapterFailureCategory::Cancellation
    } else if error.to_string().contains("Tor SOCKS CONNECT failed") {
        AdapterFailureCategory::UpstreamSocksFailure
    } else if matches!(
        error.kind(),
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
    ) {
        AdapterFailureCategory::UpstreamSocksFailure
    } else if matches!(
        error.kind(),
        io::ErrorKind::ConnectionRefused | io::ErrorKind::NotConnected
    ) {
        AdapterFailureCategory::WorkerUnavailable
    } else {
        AdapterFailureCategory::UpstreamSocksFailure
    }
}

fn socks_error_reply_code(error: &io::Error) -> u8 {
    let message = error.to_string();
    if let Some(code) = message
        .strip_prefix("Tor SOCKS CONNECT failed with reply code ")
        .and_then(|value| value.parse::<u8>().ok())
        .filter(|code| (1..=8).contains(code))
    {
        return code;
    }
    if matches!(
        error.kind(),
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
    ) {
        4
    } else if error.kind() == io::ErrorKind::ConnectionRefused {
        5
    } else {
        1
    }
}

fn relay(
    client: TcpStream,
    upstream: TcpStream,
    stop: &AtomicBool,
    timeout: Duration,
) -> io::Result<()> {
    set_stream_timeouts(&client, Some(IO_POLL))?;
    set_stream_timeouts(&upstream, Some(IO_POLL))?;
    let mut client_read = client.try_clone()?;
    let mut upstream_write = upstream.try_clone()?;
    let mut upstream_read = upstream.try_clone()?;
    let mut client_write = client.try_clone()?;
    thread::scope(|scope| {
        let to_upstream =
            scope.spawn(|| copy_cancellable(&mut client_read, &mut upstream_write, timeout, stop));
        let from_upstream =
            scope.spawn(|| copy_cancellable(&mut upstream_read, &mut client_write, timeout, stop));
        let mut client_eof = false;
        let mut upstream_eof = false;
        while !stop.load(Ordering::Acquire)
            && (!to_upstream.is_finished() || !from_upstream.is_finished())
        {
            if to_upstream.is_finished() && !client_eof {
                let _ = upstream.shutdown(Shutdown::Write);
                client_eof = true;
            }
            if from_upstream.is_finished() && !upstream_eof {
                let _ = client.shutdown(Shutdown::Write);
                upstream_eof = true;
            }
            thread::sleep(Duration::from_millis(20));
        }
        if stop.load(Ordering::Acquire) {
            let _ = client.shutdown(Shutdown::Both);
            let _ = upstream.shutdown(Shutdown::Both);
        }
        let _ = to_upstream.join();
        let _ = from_upstream.join();
    });
    Ok(())
}

fn copy_cancellable<R: Read, W: Write>(
    reader: &mut R,
    writer: &mut W,
    _timeout: Duration,
    stop: &AtomicBool,
) -> io::Result<()> {
    let mut buffer = [0u8; 16 * 1024];
    loop {
        match reader.read(&mut buffer) {
            Ok(0) => return Ok(()),
            Ok(n) => writer.write_all(&buffer[..n])?,
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock
                        | io::ErrorKind::TimedOut
                        | io::ErrorKind::Interrupted
                ) =>
            {
                if stop.load(Ordering::Acquire) {
                    return Ok(());
                }
            }
            Err(error) => return Err(error),
        }
    }
}

fn set_stream_timeouts(stream: &TcpStream, timeout: Option<Duration>) -> io::Result<()> {
    stream.set_read_timeout(timeout)?;
    stream.set_write_timeout(timeout)
}

fn normalize_ip(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6
            .to_ipv4_mapped()
            .map(IpAddr::V4)
            .unwrap_or(IpAddr::V6(v6)),
        other => other,
    }
}

/// Conservative global-unicast allow policy. Special-purpose and non-public
/// ranges fail closed; IPv4-mapped IPv6 is normalized before these checks.
pub fn is_public_destination(ip: IpAddr) -> bool {
    match normalize_ip(ip) {
        IpAddr::V4(ip) => {
            let n = u32::from(ip);
            !in_v4(n, 0x0000_0000, 8) // this network
                && !in_v4(n, 0x0a00_0000, 8)
                && !in_v4(n, 0x6440_0000, 10) // shared address space
                && !in_v4(n, 0x7f00_0000, 8)
                && !in_v4(n, 0xa9fe_0000, 16)
                && !in_v4(n, 0xac10_0000, 12)
                && !in_v4(n, 0xc000_0000, 24)
                && !in_v4(n, 0xc000_0200, 24)
                && !in_v4(n, 0xc058_6300, 24)
                && !in_v4(n, 0xc0a8_0000, 16)
                && !in_v4(n, 0xc612_0000, 15)
                && !in_v4(n, 0xc633_6400, 24)
                && !in_v4(n, 0xcb00_7100, 24)
                && !in_v4(n, 0xe000_0000, 4)
                && !in_v4(n, 0xf000_0000, 4)
        }
        IpAddr::V6(ip) => {
            let n = u128::from(ip);
            !in_v6(n, 0, 128) // unspecified
                && !in_v6(n, 1, 128) // loopback
                && !in_v6(n, 0, 96) // IPv4-compatible and other low addresses
                && !in_v6(n, 0x0064_ff9b_0000_0000_0000_0000_0000_0000, 96) // NAT64
                && !in_v6(n, 0x0064_ff9b_0001_0000_0000_0000_0000_0000, 48)
                && !in_v6(n, 0x0100_0000_0000_0000_0000_0000_0000_0000, 64) // discard
                && !in_v6(n, 0x2001_0000_0000_0000_0000_0000_0000_0000, 23) // protocol assignments
                && !in_v6(n, 0x2001_0db8_0000_0000_0000_0000_0000_0000, 32)
                && !in_v6(n, 0x2002_0000_0000_0000_0000_0000_0000_0000, 16) // 6to4
                && !in_v6(n, 0x3fff_0000_0000_0000_0000_0000_0000_0000, 20) // documentation
                && !in_v6(n, 0xfc00_0000_0000_0000_0000_0000_0000_0000, 7)
                && !in_v6(n, 0xfe80_0000_0000_0000_0000_0000_0000_0000, 10)
                && !in_v6(n, 0xfec0_0000_0000_0000_0000_0000_0000_0000, 10) // deprecated site-local
                && !in_v6(n, 0xff00_0000_0000_0000_0000_0000_0000_0000, 8)
                && !ip.is_unicast_link_local()
        }
    }
}

fn in_v4(ip: u32, network: u32, prefix: u32) -> bool {
    let mask = if prefix == 0 {
        0
    } else {
        u32::MAX << (32 - prefix)
    };
    ip & mask == network & mask
}
fn in_v6(ip: u128, network: u128, prefix: u32) -> bool {
    let mask = if prefix == 0 {
        0
    } else {
        u128::MAX << (128 - prefix)
    };
    ip & mask == network & mask
}

fn valid_v3_onion(hostname: &str) -> bool {
    let name = match hostname.strip_suffix(".onion") {
        Some(name) => name,
        None => return false,
    };
    if name.len() != 56 || !name.bytes().all(|b| matches!(b, b'a'..=b'z' | b'2'..=b'7')) {
        return false;
    }
    let decoded = match base32_decode(name) {
        Some(bytes) if bytes.len() == 35 => bytes,
        _ => return false,
    };
    let pubkey = &decoded[..32];
    let checksum = &decoded[32..34];
    let version = decoded[34];
    if version != 3 {
        return false;
    }
    let mut input = b".onion checksum".to_vec();
    input.extend_from_slice(pubkey);
    input.push(version);
    let digest = sha3_256(&input);
    checksum == &digest[..2]
}

fn base32_decode(text: &str) -> Option<Vec<u8>> {
    let mut output = Vec::with_capacity(text.len() * 5 / 8);
    let mut accumulator = 0u32;
    let mut bits = 0u8;
    for byte in text.bytes() {
        let value = match byte {
            b'a'..=b'z' => byte - b'a',
            b'2'..=b'7' => byte - b'2' + 26,
            _ => return None,
        } as u32;
        accumulator = (accumulator << 5) | value;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            output.push((accumulator >> bits) as u8);
        }
    }
    if bits != 0 && accumulator & ((1 << bits) - 1) != 0 {
        return None;
    }
    Some(output)
}

// Small, dependency-free SHA3-256 for v3 onion checksum validation.
fn sha3_256(input: &[u8]) -> [u8; 32] {
    const RC: [u64; 24] = [
        0x0000000000000001,
        0x0000000000008082,
        0x800000000000808a,
        0x8000000080008000,
        0x000000000000808b,
        0x0000000080000001,
        0x8000000080008081,
        0x8000000000008009,
        0x000000000000008a,
        0x0000000000000088,
        0x0000000080008009,
        0x000000008000000a,
        0x000000008000808b,
        0x800000000000008b,
        0x8000000000008089,
        0x8000000000008003,
        0x8000000000008002,
        0x8000000000000080,
        0x000000000000800a,
        0x800000008000000a,
        0x8000000080008081,
        0x8000000000008080,
        0x0000000080000001,
        0x8000000080008008,
    ];
    const ROT: [[u32; 5]; 5] = [
        [0, 36, 3, 41, 18],
        [1, 44, 10, 45, 2],
        [62, 6, 43, 15, 61],
        [28, 55, 25, 21, 56],
        [27, 20, 39, 8, 14],
    ];
    fn permute(a: &mut [u64; 25], rc: &[u64; 24], rot: &[[u32; 5]; 5]) {
        for round in rc {
            let mut c = [0u64; 5];
            for x in 0..5 {
                c[x] = a[x] ^ a[x + 5] ^ a[x + 10] ^ a[x + 15] ^ a[x + 20];
            }
            let mut d = [0u64; 5];
            for x in 0..5 {
                d[x] = c[(x + 4) % 5] ^ c[(x + 1) % 5].rotate_left(1);
            }
            for x in 0..5 {
                for y in 0..5 {
                    a[x + 5 * y] ^= d[x];
                }
            }
            let mut b = [0u64; 25];
            for x in 0..5 {
                for y in 0..5 {
                    b[y + 5 * ((2 * x + 3 * y) % 5)] = a[x + 5 * y].rotate_left(rot[x][y]);
                }
            }
            for x in 0..5 {
                for y in 0..5 {
                    a[x + 5 * y] =
                        b[x + 5 * y] ^ ((!b[(x + 1) % 5 + 5 * y]) & b[(x + 2) % 5 + 5 * y]);
                }
            }
            a[0] ^= round;
        }
    }
    let mut state = [0u64; 25];
    let mut padded = input.to_vec();
    padded.push(0x06);
    while padded.len() % 136 != 135 {
        padded.push(0);
    }
    padded.push(0x80);
    for block in padded.chunks_exact(136) {
        for (i, byte) in block.iter().enumerate() {
            state[i / 8] ^= (*byte as u64) << ((i % 8) * 8);
        }
        permute(&mut state, &RC, &ROT);
    }
    let mut output = [0; 32];
    for i in 0..32 {
        output[i] = (state[i / 8] >> ((i % 8) * 8)) as u8;
    }
    output
}

fn invalid_data(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::SocketAddr;
    use std::sync::mpsc;
    use std::time::Instant;

    fn config(bind: SocketAddr, dns: SocketAddr, socks: SocketAddr) -> AdapterConfig {
        AdapterConfig {
            worker_id: "fixture-worker".into(),
            diagnostics: Arc::new(Mutex::new(None)),
            bind,
            tor_dns: dns,
            tor_socks: socks,
            max_connections: 8,
            dns_timeout: Duration::from_millis(150),
            dns_resolution_timeout: Duration::from_millis(300),
            connect_timeout: Duration::from_millis(200),
            handshake_timeout: Duration::from_millis(500),
        }
    }

    #[test]
    fn diagnostics_record_typed_failure_without_error_details() {
        let address = "127.0.0.1:12345".parse().unwrap();
        let mut fixture = config(address, address, address);
        fixture.worker_id = "direct".into();
        let history = Arc::new(crate::diagnostics::Diagnostics::default());
        *fixture.diagnostics.lock().unwrap() = Some(Arc::clone(&history));
        record_failure(
            &fixture,
            "dns",
            AdapterFailureCategory::DnsTimeout,
            Duration::from_secs(2),
        );
        let events = history.snapshot();
        assert_eq!(events[0].detail, "dns_timeout");
        assert_eq!(events[0].worker.as_deref(), Some("direct"));
        assert!(!format!("{:?}", events).contains("12345"));
    }

    fn response(query: &[u8], answer: IpAddr) -> Vec<u8> {
        let mut packet = query.to_vec();
        packet[2] = 0x81;
        packet[3] = 0x80;
        packet[6..8].copy_from_slice(&1u16.to_be_bytes());
        packet.extend_from_slice(&[0xc0, 0x0c]);
        match answer {
            IpAddr::V4(ip) => {
                packet.extend_from_slice(&1u16.to_be_bytes());
                packet.extend_from_slice(&1u16.to_be_bytes());
                packet.extend_from_slice(&60u32.to_be_bytes());
                packet.extend_from_slice(&4u16.to_be_bytes());
                packet.extend_from_slice(&ip.octets());
            }
            IpAddr::V6(ip) => {
                packet.extend_from_slice(&28u16.to_be_bytes());
                packet.extend_from_slice(&1u16.to_be_bytes());
                packet.extend_from_slice(&60u32.to_be_bytes());
                packet.extend_from_slice(&16u16.to_be_bytes());
                packet.extend_from_slice(&ip.octets());
            }
        }
        packet
    }

    fn nxdomain(query: &[u8]) -> Vec<u8> {
        let mut packet = query.to_vec();
        packet[2] = 0x81;
        packet[3] = 0x83;
        packet
    }

    fn mock_tor_socks(listener: TcpListener, seen: mpsc::Sender<(u8, Vec<u8>)>) -> JoinHandle<()> {
        thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut greeting = [0; 3];
            stream.read_exact(&mut greeting).unwrap();
            assert_eq!(greeting, [5, 1, 0]);
            stream.write_all(&[5, 0]).unwrap();
            let mut head = [0; 4];
            stream.read_exact(&mut head).unwrap();
            assert_eq!(head[0..3], [5, 1, 0]);
            let address = match head[3] {
                1 => {
                    let mut bytes = vec![0; 4];
                    stream.read_exact(&mut bytes).unwrap();
                    bytes
                }
                4 => {
                    let mut bytes = vec![0; 16];
                    stream.read_exact(&mut bytes).unwrap();
                    bytes
                }
                3 => {
                    let mut len = [0];
                    stream.read_exact(&mut len).unwrap();
                    let mut bytes = vec![0; len[0] as usize];
                    stream.read_exact(&mut bytes).unwrap();
                    bytes
                }
                other => panic!("unexpected upstream address type {other}"),
            };
            let mut port = [0; 2];
            stream.read_exact(&mut port).unwrap();
            seen.send((head[3], address)).unwrap();
            stream.write_all(&[5, 0, 0, 1, 127, 0, 0, 1, 0, 0]).unwrap();
            let mut buffer = [0; 1024];
            loop {
                match stream.read(&mut buffer) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => stream.write_all(&buffer[..n]).unwrap(),
                }
            }
        })
    }

    fn client_connect(addr: SocketAddr, host: &str, atyp: u8) -> TcpStream {
        let mut client = TcpStream::connect(addr).unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        client.write_all(&[5, 1, 0]).unwrap();
        let mut method = [0; 2];
        client.read_exact(&mut method).unwrap();
        assert_eq!(method, [5, 0]);
        let mut request = vec![5, 1, 0, atyp];
        match atyp {
            3 => {
                request.push(host.len() as u8);
                request.extend_from_slice(host.as_bytes());
            }
            1 => request.extend_from_slice(&host.parse::<Ipv4Addr>().unwrap().octets()),
            4 => request.extend_from_slice(&host.parse::<Ipv6Addr>().unwrap().octets()),
            _ => panic!("unsupported test address type"),
        }
        request.extend_from_slice(&443u16.to_be_bytes());
        client.write_all(&request).unwrap();
        client
    }

    #[test]
    fn address_policy_handles_special_ranges_and_mapped_ipv6() {
        for value in [
            "10.0.0.1",
            "127.0.0.1",
            "169.254.2.3",
            "192.0.2.1",
            "224.0.0.1",
            "::1",
            "fc00::1",
            "fe80::1",
            "ff02::1",
            "::ffff:127.0.0.1",
        ] {
            assert!(!is_public_destination(value.parse().unwrap()), "{value}");
        }
        assert!(is_public_destination("8.8.8.8".parse().unwrap()));
        assert!(is_public_destination(
            "2606:4700:4700::1111".parse().unwrap()
        ));
        assert_eq!(
            normalize_ip("::ffff:8.8.8.8".parse().unwrap()),
            IpAddr::V4("8.8.8.8".parse().unwrap())
        );
    }

    #[test]
    fn dns_response_binds_id_question_and_record_type() {
        let query = make_dns_query("public.example", 1, 0x1234).unwrap();
        let packet = response(&query, "8.8.8.8".parse().unwrap());
        assert_eq!(
            parse_dns_response(&packet, "public.example", 1, 0x1234)
                .unwrap()
                .addresses,
            vec![IpAddr::V4("8.8.8.8".parse().unwrap())]
        );
        assert!(parse_dns_response(&packet, "other.example", 1, 0x1234).is_err());
        assert!(parse_dns_response(&packet, "public.example", 28, 0x1234).is_err());
        assert!(parse_dns_response(&packet, "public.example", 1, 0x4321).is_err());
        assert!(
            parse_dns_response(&packet[..packet.len() - 1], "public.example", 1, 0x1234).is_err()
        );
    }

    #[test]
    fn dns_response_rejects_private_and_mixed_public_private_records() {
        let query = make_dns_query("public.example", 1, 9).unwrap();
        let mut packet = response(&query, "8.8.8.8".parse().unwrap());
        packet[6..8].copy_from_slice(&2u16.to_be_bytes());
        packet.extend_from_slice(&[0xc0, 0x0c]);
        packet.extend_from_slice(&1u16.to_be_bytes());
        packet.extend_from_slice(&1u16.to_be_bytes());
        packet.extend_from_slice(&30u32.to_be_bytes());
        packet.extend_from_slice(&4u16.to_be_bytes());
        packet.extend_from_slice(&[10, 1, 2, 3]);
        assert!(parse_dns_response(&packet, "public.example", 1, 9).is_err());

        let query = make_dns_query("mapped.example", 28, 10).unwrap();
        let mapped = response(&query, "::ffff:192.168.1.4".parse().unwrap());
        assert!(parse_dns_response(&mapped, "mapped.example", 28, 10).is_err());
    }

    #[test]
    fn dns_cname_chain_is_parsed_and_pinned_to_terminal_address() {
        let query = make_dns_query("public.example", 1, 11).unwrap();
        let mut packet = query.clone();
        packet[2] = 0x81;
        packet[3] = 0x80;
        packet[6..8].copy_from_slice(&2u16.to_be_bytes());
        packet.extend_from_slice(&[0xc0, 0x0c]);
        packet.extend_from_slice(&5u16.to_be_bytes());
        packet.extend_from_slice(&1u16.to_be_bytes());
        packet.extend_from_slice(&30u32.to_be_bytes());
        packet.extend_from_slice(&15u16.to_be_bytes());
        packet.extend_from_slice(&[5]);
        packet.extend_from_slice(b"alias");
        packet.extend_from_slice(&[7]);
        packet.extend_from_slice(b"example");
        packet.push(0);
        packet.extend_from_slice(&[5]);
        packet.extend_from_slice(b"alias");
        packet.extend_from_slice(&[7]);
        packet.extend_from_slice(b"example");
        packet.push(0);
        packet.extend_from_slice(&1u16.to_be_bytes());
        packet.extend_from_slice(&1u16.to_be_bytes());
        packet.extend_from_slice(&30u32.to_be_bytes());
        packet.extend_from_slice(&4u16.to_be_bytes());
        packet.extend_from_slice(&[8, 8, 8, 8]);
        let result = parse_dns_response(&packet, "public.example", 1, 11).unwrap();
        assert_eq!(
            result.addresses,
            vec![IpAddr::V4("8.8.8.8".parse().unwrap())]
        );
    }

    #[test]
    fn dns_truncation_flags_and_bad_compression_fail_closed() {
        let mut query = make_dns_query("public.example", 1, 10).unwrap();
        let mut packet = response(&query, "8.8.8.8".parse().unwrap());
        packet[2] |= 0x02;
        assert!(parse_dns_response(&packet, "public.example", 1, 10).is_err());
        query[12] = 0xc0;
        query[13] = 0x0c;
        assert!(parse_dns_response(&query, "public.example", 1, 10).is_err());
    }

    #[test]
    fn v3_onion_checksum_and_sha3_are_verified() {
        assert_eq!(
            sha3_256(b""),
            [
                0xa7, 0xff, 0xc6, 0xf8, 0xbf, 0x1e, 0xd7, 0x66, 0x51, 0xc1, 0x47, 0x56, 0xa0, 0x61,
                0xd6, 0x62, 0xf5, 0x80, 0xff, 0x4d, 0xe4, 0x3b, 0x49, 0xfa, 0x82, 0xd8, 0x0a, 0x4b,
                0x80, 0xf8, 0x43, 0x4a
            ]
        );
        let key = [7u8; 32];
        let mut input = b".onion checksum".to_vec();
        input.extend_from_slice(&key);
        input.push(3);
        let digest = sha3_256(&input);
        let mut raw = key.to_vec();
        raw.extend_from_slice(&digest[..2]);
        raw.push(3);
        let mut encoded = base32_encode(&raw);
        assert_eq!(encoded.len(), 56);
        encoded.push_str(".onion");
        assert!(valid_v3_onion(&encoded));
        encoded.replace_range(0..1, "b");
        assert!(!valid_v3_onion(&encoded));
    }

    fn base32_encode(data: &[u8]) -> String {
        let alphabet = b"abcdefghijklmnopqrstuvwxyz234567";
        let mut result = String::new();
        let mut accumulator = 0u32;
        let mut bits = 0;
        for byte in data {
            accumulator = (accumulator << 8) | *byte as u32;
            bits += 8;
            while bits >= 5 {
                bits -= 5;
                result.push(alphabet[((accumulator >> bits) & 31) as usize] as char);
            }
        }
        if bits != 0 {
            result.push(alphabet[((accumulator << (5 - bits)) & 31) as usize] as char);
        }
        result
    }

    #[test]
    fn config_rejects_non_loopback_and_unbounded_capacity() {
        let local = "127.0.0.1:0".parse().unwrap();
        let mut cfg = config(local, local, local);
        cfg.bind = "0.0.0.0:0".parse().unwrap();
        assert!(cfg.validate().is_err());
        cfg.bind = local;
        cfg.max_connections = 1025;
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn daemon_connection_budget_is_atomic_and_bounded() {
        let active = AtomicUsize::new(0);
        let reservations = thread::scope(|scope| {
            (0..MAX_DAEMON_CONNECTIONS + 16)
                .map(|_| scope.spawn(|| reserve_connection(&active, 128)))
                .collect::<Vec<_>>()
                .into_iter()
                .map(|handle| handle.join().unwrap())
                .collect::<Vec<_>>()
        });
        assert_eq!(
            reservations
                .into_iter()
                .filter(|reserved| *reserved)
                .count(),
            128
        );
        assert_eq!(active.load(Ordering::Acquire), 128);
    }

    #[test]
    fn adapter_shutdown_cancels_idle_socks_session() {
        let _adapter_test = ADAPTER_TEST_LOCK.lock().unwrap();
        let dummy = "127.0.0.1:9".parse().unwrap();
        let adapter = start(config("127.0.0.1:0".parse().unwrap(), dummy, dummy)).unwrap();
        let addr = adapter.local_addr();
        let (tx, rx) = mpsc::channel();
        let client = thread::spawn(move || {
            let mut stream = TcpStream::connect(addr).unwrap();
            stream.write_all(&[5, 1, 0]).unwrap();
            let mut response = [0; 2];
            stream.read_exact(&mut response).unwrap();
            tx.send(response).unwrap();
            let mut blocked = [0; 1];
            let _ = stream.read(&mut blocked);
        });
        assert_eq!(rx.recv_timeout(Duration::from_secs(1)).unwrap(), [5, 0]);
        let before = Instant::now();
        adapter.shutdown().unwrap();
        assert!(before.elapsed() < Duration::from_secs(2));
        client.join().unwrap();
    }

    #[test]
    fn synthetic_dns_port_resolves_ipv4_and_ipv6_without_system_resolver() {
        let dns = UdpSocket::bind("127.0.0.1:0").unwrap();
        let address = dns.local_addr().unwrap();
        let dns_thread = thread::spawn(move || {
            for _ in 0..2 {
                let mut buf = [0; 1024];
                let (n, peer) = dns.recv_from(&mut buf).unwrap();
                let query = &buf[..n];
                let qtype = u16_at(query, query.len() - 4).unwrap();
                let answer = if qtype == 1 {
                    "8.8.4.4".parse().unwrap()
                } else {
                    "2606:4700:4700::1111".parse().unwrap()
                };
                thread::sleep(Duration::from_millis(120));
                dns.send_to(&response(query, answer), peer).unwrap();
            }
        });
        let mut cfg = config(
            "127.0.0.1:0".parse().unwrap(),
            address,
            "127.0.0.1:9".parse().unwrap(),
        );
        cfg.dns_timeout = Duration::from_millis(250);
        cfg.dns_resolution_timeout = Duration::from_millis(500);
        let stop = AtomicBool::new(false);
        let ips = resolve_through_tor(&cfg, "public.example", &stop).unwrap();
        assert!(ips.contains(&"8.8.4.4".parse().unwrap()));
        assert!(ips.contains(&"2606:4700:4700::1111".parse().unwrap()));
        dns_thread.join().unwrap();
    }

    #[test]
    fn tor_socks_handshake_has_deadline_separate_from_tcp_connect() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut greeting = [0; 3];
            stream.read_exact(&mut greeting).unwrap();
            thread::sleep(Duration::from_millis(150));
            stream.write_all(&[5, 0]).unwrap();
            let mut request = [0; 10];
            stream.read_exact(&mut request).unwrap();
            stream.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).unwrap();
        });
        let mut cfg = config(
            "127.0.0.1:0".parse().unwrap(),
            "127.0.0.1:9".parse().unwrap(),
            address,
        );
        cfg.connect_timeout = Duration::from_millis(50);
        cfg.handshake_timeout = Duration::from_millis(500);
        let stop = AtomicBool::new(false);
        let started = Instant::now();
        let connected = connect_numeric(
            &cfg,
            "8.8.8.8".parse().unwrap(),
            443,
            &stop,
            cfg.connect_timeout,
        )
        .unwrap();
        assert!(started.elapsed() >= Duration::from_millis(150));
        drop(connected);
        server.join().unwrap();
    }

    #[test]
    fn adapter_pins_dns_answer_to_numeric_tor_connect_and_preserves_tls_bytes() {
        let _adapter_test = ADAPTER_TEST_LOCK.lock().unwrap();
        let baseline_permits = ACTIVE_DAEMON_CONNECTIONS.load(Ordering::Acquire);
        let dns = UdpSocket::bind("127.0.0.1:0").unwrap();
        let dns_addr = dns.local_addr().unwrap();
        let dns_thread = thread::spawn(move || {
            for _ in 0..2 {
                let mut buf = [0; 1024];
                let (n, peer) = dns.recv_from(&mut buf).unwrap();
                let query = &buf[..n];
                let qtype = u16_at(query, query.len() - 4).unwrap();
                if qtype == 1 {
                    dns.send_to(&response(query, "8.8.4.4".parse().unwrap()), peer)
                        .unwrap();
                } else {
                    dns.send_to(&nxdomain(query), peer).unwrap();
                }
            }
        });
        let tor_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let tor_addr = tor_listener.local_addr().unwrap();
        let (seen_tx, seen_rx) = mpsc::channel();
        let tor_thread = mock_tor_socks(tor_listener, seen_tx);
        let adapter = start(config("127.0.0.1:0".parse().unwrap(), dns_addr, tor_addr)).unwrap();
        let adapter_addr = adapter.local_addr();
        let mut client = client_connect(adapter.local_addr(), "public.example", 3);
        let mut reply = [0; 10];
        client.read_exact(&mut reply).unwrap();
        assert_eq!(reply[1], 0);
        let (atyp, address) = seen_rx.recv_timeout(Duration::from_secs(1)).unwrap();
        assert_eq!(atyp, 1);
        assert_eq!(address, [8, 8, 4, 4]);
        let tls_client_hello = b"synthetic TLS ClientHello with SNI public.example";
        client.write_all(tls_client_hello).unwrap();
        let mut echoed = vec![0; tls_client_hello.len()];
        client.read_exact(&mut echoed).unwrap();
        assert_eq!(echoed, tls_client_hello);
        thread::sleep(Duration::from_millis(250));
        assert_eq!(adapter.active_connections.load(Ordering::Acquire), 1);
        adapter.shutdown().unwrap();
        assert_eq!(
            ACTIVE_DAEMON_CONNECTIONS.load(Ordering::Acquire),
            baseline_permits
        );
        assert!(TcpListener::bind(adapter_addr).is_ok());
        let mut byte = [0];
        assert!(matches!(client.read(&mut byte), Ok(0) | Err(_)));
        dns_thread.join().unwrap();
        tor_thread.join().unwrap();
    }

    #[test]
    fn dns_timeout_and_tor_upstream_failure_never_fall_back() {
        let _adapter_test = ADAPTER_TEST_LOCK.lock().unwrap();
        let dns = UdpSocket::bind("127.0.0.1:0").unwrap();
        let dns_addr = dns.local_addr().unwrap();
        let cfg = config(
            "127.0.0.1:0".parse().unwrap(),
            dns_addr,
            "127.0.0.1:9".parse().unwrap(),
        );
        let stop = AtomicBool::new(false);
        assert!(dns_query(
            dns_addr,
            "timeout.example",
            1,
            Duration::from_millis(40),
            &stop
        )
        .is_err());
        let mut discarded = [0; 512];
        let _ = dns.recv_from(&mut discarded).unwrap();

        let dns_thread = thread::spawn(move || {
            for _ in 0..2 {
                let mut buf = [0; 1024];
                let (n, peer) = dns.recv_from(&mut buf).unwrap();
                let query = &buf[..n];
                if u16_at(query, query.len() - 4).unwrap() == 1 {
                    dns.send_to(&response(query, "8.8.8.8".parse().unwrap()), peer)
                        .unwrap();
                } else {
                    dns.send_to(&nxdomain(query), peer).unwrap();
                }
            }
        });
        let tor_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let tor_addr = tor_listener.local_addr().unwrap();
        let tor_thread = thread::spawn(move || {
            let (mut stream, _) = tor_listener.accept().unwrap();
            // Upstream disappears before SOCKS negotiation completes.
            let mut greeting = [0; 3];
            let _ = stream.read_exact(&mut greeting);
        });
        let mut cfg = cfg;
        cfg.tor_dns = dns_addr;
        cfg.tor_socks = tor_addr;
        cfg.dns_timeout = Duration::from_millis(150);
        let adapter = start(cfg).unwrap();
        let mut client = client_connect(adapter.local_addr(), "failure.example", 3);
        client
            .set_read_timeout(Some(Duration::from_secs(1)))
            .unwrap();
        let mut reply = [0; 10];
        assert!(client.read_exact(&mut reply).is_err() || reply[1] != 0);
        adapter.shutdown().unwrap();
        dns_thread.join().unwrap();
        tor_thread.join().unwrap();
    }

    #[test]
    fn dns_query_cancellation_interrupts_long_deadline_and_releases_budget() {
        let _adapter_test = ADAPTER_TEST_LOCK.lock().unwrap();
        let dns = UdpSocket::bind("127.0.0.1:0").unwrap();
        let dns_address = dns.local_addr().unwrap();
        let (seen_tx, seen_rx) = mpsc::channel();
        let dns_thread = thread::spawn(move || {
            let mut packet = [0; 1024];
            let _ = dns.recv_from(&mut packet).unwrap();
            seen_tx.send(()).unwrap();
            thread::sleep(Duration::from_millis(200));
        });
        let mut cfg = config(
            "127.0.0.1:0".parse().unwrap(),
            dns_address,
            "127.0.0.1:9".parse().unwrap(),
        );
        cfg.dns_timeout = Duration::from_secs(30);
        cfg.dns_resolution_timeout = Duration::from_secs(60);
        let adapter = start(cfg).unwrap();
        let adapter_address = adapter.local_addr();
        let client = client_connect(adapter_address, "slow.example", 3);
        seen_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        let started = Instant::now();
        adapter.shutdown().unwrap();
        assert!(started.elapsed() < Duration::from_secs(1));
        assert_eq!(active_daemon_connections_for_test(), 0);
        drop(client);
        dns_thread.join().unwrap();
    }

    #[test]
    fn adapter_failure_categories_are_sanitized_and_distinct() {
        assert_eq!(
            classify_dns_error(&io::Error::new(io::ErrorKind::TimedOut, "timeout")),
            AdapterFailureCategory::DnsTimeout
        );
        assert_eq!(
            classify_dns_error(&invalid_data("DNS response question mismatch")),
            AdapterFailureCategory::InvalidDnsResponse
        );
        assert_eq!(
            classify_dns_error(&invalid_data("DNS response contains prohibited address")),
            AdapterFailureCategory::ProhibitedAddress
        );
        assert_eq!(
            classify_dns_error(&invalid_data("Tor DNS returned no usable address")),
            AdapterFailureCategory::EmptyDnsResponse
        );
        assert_eq!(
            classify_dns_error(&io::Error::new(io::ErrorKind::ConnectionRefused, "refused")),
            AdapterFailureCategory::WorkerUnavailable
        );
        assert_eq!(
            classify_connect_error(
                &io::Error::new(
                    io::ErrorKind::ConnectionRefused,
                    "Tor SOCKS CONNECT failed with reply code 5"
                ),
                &AtomicBool::new(false)
            ),
            AdapterFailureCategory::UpstreamSocksFailure
        );
        assert_eq!(
            socks_error_reply_code(&io::Error::new(
                io::ErrorKind::ConnectionRefused,
                "Tor SOCKS CONNECT failed with reply code 5"
            )),
            5
        );
    }

    #[test]
    fn valid_v3_onion_uses_tor_hostname_path_without_dns() {
        let _adapter_test = ADAPTER_TEST_LOCK.lock().unwrap();
        let key = [11u8; 32];
        let mut input = b".onion checksum".to_vec();
        input.extend_from_slice(&key);
        input.push(3);
        let digest = sha3_256(&input);
        let mut raw = key.to_vec();
        raw.extend_from_slice(&digest[..2]);
        raw.push(3);
        let onion = format!("{}.onion", base32_encode(&raw));

        let tor_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let tor_addr = tor_listener.local_addr().unwrap();
        let (seen_tx, seen_rx) = mpsc::channel();
        let tor_thread = mock_tor_socks(tor_listener, seen_tx);
        let adapter = start(config(
            "127.0.0.1:0".parse().unwrap(),
            "127.0.0.1:9".parse().unwrap(),
            tor_addr,
        ))
        .unwrap();
        let mut client = client_connect(adapter.local_addr(), &onion, 3);
        let mut reply = [0; 10];
        client.read_exact(&mut reply).unwrap();
        assert_eq!(reply[1], 0);
        assert_eq!(
            seen_rx.recv_timeout(Duration::from_secs(1)).unwrap(),
            (3, onion.as_bytes().to_vec())
        );
        drop(client);
        adapter.shutdown().unwrap();
        tor_thread.join().unwrap();
    }

    #[test]
    fn prohibited_literal_ip_is_rejected_before_tor_connection() {
        let _adapter_test = ADAPTER_TEST_LOCK.lock().unwrap();
        let tor_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        tor_listener.set_nonblocking(true).unwrap();
        let tor_addr = tor_listener.local_addr().unwrap();
        let adapter = start(config(
            "127.0.0.1:0".parse().unwrap(),
            "127.0.0.1:9".parse().unwrap(),
            tor_addr,
        ))
        .unwrap();
        let mut client = client_connect(adapter.local_addr(), "127.0.0.1", 1);
        let mut reply = [0; 10];
        client.read_exact(&mut reply).unwrap();
        assert_eq!(reply[1], 2);
        assert!(
            matches!(tor_listener.accept(), Err(error) if error.kind() == io::ErrorKind::WouldBlock)
        );
        adapter.shutdown().unwrap();
    }

    #[test]
    fn connection_limit_rejects_excess_clients_and_shutdown_reaps_sessions() {
        let _adapter_test = ADAPTER_TEST_LOCK.lock().unwrap();
        let dummy = "127.0.0.1:9".parse().unwrap();
        let mut cfg = config("127.0.0.1:0".parse().unwrap(), dummy, dummy);
        cfg.max_connections = 1;
        let adapter = start(cfg).unwrap();
        let mut first = TcpStream::connect(adapter.local_addr()).unwrap();
        first.write_all(&[5, 1, 0]).unwrap();
        let mut method = [0; 2];
        first.read_exact(&mut method).unwrap();
        assert_eq!(method, [5, 0]);
        thread::sleep(Duration::from_millis(30));
        let mut second = TcpStream::connect(adapter.local_addr()).unwrap();
        second
            .set_read_timeout(Some(Duration::from_secs(1)))
            .unwrap();
        let mut byte = [0; 1];
        assert_eq!(second.read(&mut byte).unwrap(), 0);
        drop(first);
        adapter.shutdown().unwrap();
    }
}
