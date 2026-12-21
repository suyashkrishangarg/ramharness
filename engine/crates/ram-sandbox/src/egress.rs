//! A loopback egress proxy with DNS pinning.
//!
//! A sandbox that may reach the network should not be allowed to reach *any*
//! address. This proxy is the cooperative half of that rule: it accepts HTTP
//! `CONNECT` and absolute-form requests, checks the destination against an
//! allowlist, resolves the name **once**, rejects private, loopback, link-local
//! and metadata addresses, and then connects to the pinned IP. Re-resolving
//! after the check is what makes a DNS-rebinding attack work; there is no
//! second lookup here.
//!
//! The proxy is intentionally not a general TLS terminator. `CONNECT` tunnels
//! bytes unchanged, so the client keeps its own TLS session and certificate
//! validation. Absolute-form HTTP is rewritten to origin-form and forwarded
//! with `Connection: close`.
//!
//! [`EgressProxy::diagnostics`] returns a JSON-safe bundle for `ramharness doctor`
//! and bug reports: the listen address, the allowlist, request/denial counts
//! and the most recent denials.

use std::io::BufRead;
use std::io::BufReader;
use std::io::Read;
use std::io::Write;
use std::net::IpAddr;
use std::net::Ipv4Addr;
use std::net::Ipv6Addr;
use std::net::Shutdown;
use std::net::SocketAddr;
use std::net::TcpListener;
use std::net::TcpStream;
use std::net::ToSocketAddrs;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;
use std::thread::JoinHandle;
use std::time::Duration;

const MAX_HEADER_BYTES: usize = 16 * 1024;
const MAX_DENIALS: usize = 16;

/// One host and port an egress policy may reach.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct HostPort {
    host: String,
    port: u16,
}

impl HostPort {
    /// Builds a destination. The host is lowercased; empty hosts and port zero
    /// are refused.
    pub fn new(host: impl Into<String>, port: u16) -> Result<Self, EgressError> {
        let host = host.into().trim().to_ascii_lowercase();
        if host.is_empty() {
            return Err(EgressError::BadRequest("empty host".to_string()));
        }
        if port == 0 {
            return Err(EgressError::BadRequest("port zero".to_string()));
        }
        if host
            .chars()
            .any(|character| character.is_control() || character.is_whitespace())
        {
            return Err(EgressError::BadRequest(format!(
                "host `{host}` contains whitespace or control characters"
            )));
        }
        Ok(Self { host, port })
    }

    pub fn host(&self) -> &str {
        &self.host
    }

    pub fn port(&self) -> u16 {
        self.port
    }
}

impl std::fmt::Display for HostPort {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}:{}", self.host, self.port)
    }
}

/// What the proxy may reach.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EgressPolicy {
    /// Exact hosts or `*.suffix` patterns, each with a port.
    pub allow: Vec<HostPort>,
    /// Permits loopback, private, link-local and metadata addresses. Off by
    /// default; only tests and explicit local-development policies should set
    /// it.
    pub allow_private: bool,
    /// Timeout for the upstream TCP connect.
    pub connect_timeout: Duration,
    /// Read/write timeout for a forwarded connection.
    pub io_timeout: Duration,
}

impl Default for EgressPolicy {
    fn default() -> Self {
        Self {
            allow: Vec::new(),
            allow_private: false,
            connect_timeout: Duration::from_secs(5),
            io_timeout: Duration::from_secs(30),
        }
    }
}

impl EgressPolicy {
    /// A policy with an explicit allowlist and private addresses denied.
    pub fn new(allow: impl IntoIterator<Item = HostPort>) -> Self {
        Self {
            allow: allow.into_iter().collect(),
            ..Self::default()
        }
    }

    /// Allows private and loopback destinations. Use only for tests.
    pub fn allow_private(mut self, allow: bool) -> Self {
        self.allow_private = allow;
        self
    }

    /// Whether `host:port` matches an allowlist entry.
    ///
    /// `*.example.com` matches `api.example.com` but not `example.com`; the
    /// suffix match requires at least one label in front of the dot.
    pub fn allows(&self, host: &str, port: u16) -> bool {
        let host = host.to_ascii_lowercase();
        self.allow.iter().any(|entry| {
            if entry.port != port {
                return false;
            }
            if entry.host == host {
                return true;
            }
            entry.host.strip_prefix("*.").is_some_and(|suffix| {
                host.strip_suffix(suffix)
                    .is_some_and(|prefix| prefix.ends_with('.') && !prefix.is_empty())
            })
        })
    }
}

/// Why an egress request was refused or could not be served.
#[derive(Debug, thiserror::Error)]
pub enum EgressError {
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid proxy request: {0}")]
    BadRequest(String),
    #[error("egress denied: {0}")]
    Denied(String),
    #[error("no addresses resolved for {0}")]
    NoAddresses(String),
}

/// Resolves a hostname for the proxy. Injectable so tests can pin an answer
/// without touching the host resolver.
pub trait Resolver: Send + Sync + std::fmt::Debug {
    fn resolve(&self, host: &str, port: u16) -> std::io::Result<Vec<IpAddr>>;
}

/// The operating system resolver.
#[derive(Debug, Default)]
pub struct SystemResolver;

impl Resolver for SystemResolver {
    fn resolve(&self, host: &str, port: u16) -> std::io::Result<Vec<IpAddr>> {
        let addresses: Vec<IpAddr> = (host, port)
            .to_socket_addrs()?
            .map(|address| address.ip())
            .collect();
        Ok(addresses)
    }
}

/// One refused request, kept for diagnostics.
#[derive(Debug, Clone, serde::Serialize)]
pub struct EgressDenial {
    pub host: String,
    pub port: u16,
    pub reason: String,
}

/// A JSON-safe snapshot of the proxy's state.
#[derive(Debug, Clone, serde::Serialize)]
pub struct EgressDiagnostics {
    pub listen: String,
    pub allowed: Vec<String>,
    pub allow_private: bool,
    pub requests: u64,
    pub denied: u64,
    pub forwarded: u64,
    pub last_denials: Vec<EgressDenial>,
}

#[derive(Debug, Default)]
struct Counters {
    requests: AtomicU64,
    denied: AtomicU64,
    forwarded: AtomicU64,
    last_denials: Mutex<Vec<EgressDenial>>,
}

/// A running loopback proxy. Dropping it stops the accept loop.
pub struct EgressProxy {
    addr: SocketAddr,
    policy: EgressPolicy,
    shutdown: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
    counters: Arc<Counters>,
}

impl EgressProxy {
    /// Binds a loopback port and starts serving with the host resolver.
    pub fn start(policy: EgressPolicy) -> Result<Self, EgressError> {
        Self::start_with_resolver(policy, Arc::new(SystemResolver))
    }

    /// Starts with an injected resolver, for tests and split-horizon setups.
    pub fn start_with_resolver(
        policy: EgressPolicy,
        resolver: Arc<dyn Resolver>,
    ) -> Result<Self, EgressError> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        listener.set_nonblocking(true)?;
        let addr = listener.local_addr()?;
        let shutdown = Arc::new(AtomicBool::new(false));
        let counters = Arc::new(Counters::default());
        let handle = {
            let shutdown = Arc::clone(&shutdown);
            let counters = Arc::clone(&counters);
            let policy = policy.clone();
            std::thread::Builder::new()
                .name("ramharness-egress-proxy".to_string())
                .spawn(move || {
                    while !shutdown.load(Ordering::SeqCst) {
                        match listener.accept() {
                            Ok((stream, _peer)) => {
                                let _ = stream.set_nonblocking(false);
                                let policy = policy.clone();
                                let resolver = Arc::clone(&resolver);
                                let counters = Arc::clone(&counters);
                                let _ = std::thread::Builder::new()
                                    .name("ramharness-egress-connection".to_string())
                                    .spawn(move || {
                                        let _ =
                                            serve(stream, &policy, resolver.as_ref(), &counters);
                                    });
                            }
                            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                                std::thread::sleep(Duration::from_millis(10));
                            }
                            Err(_) => return,
                        }
                    }
                })
                .map_err(EgressError::Io)?
        };
        Ok(Self {
            addr,
            policy,
            shutdown,
            handle: Some(handle),
            counters,
        })
    }

    /// The address the proxy listens on.
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// The URL to hand a sandbox policy.
    pub fn url(&self) -> String {
        format!("http://{}", self.addr)
    }

    /// A JSON-safe snapshot for the diagnostics bundle.
    pub fn diagnostics(&self) -> EgressDiagnostics {
        EgressDiagnostics {
            listen: self.addr.to_string(),
            allowed: self.policy.allow.iter().map(ToString::to_string).collect(),
            allow_private: self.policy.allow_private,
            requests: self.counters.requests.load(Ordering::SeqCst),
            denied: self.counters.denied.load(Ordering::SeqCst),
            forwarded: self.counters.forwarded.load(Ordering::SeqCst),
            last_denials: self
                .counters
                .last_denials
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone(),
        }
    }

    /// Stops the accept loop and waits for it.
    pub fn shutdown(mut self) {
        self.stop();
    }

    fn stop(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for EgressProxy {
    fn drop(&mut self) {
        self.stop();
    }
}

impl std::fmt::Debug for EgressProxy {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("EgressProxy")
            .field("addr", &self.addr)
            .field("policy", &self.policy)
            .finish_non_exhaustive()
    }
}

struct Request {
    method: String,
    target: String,
    version: String,
    headers: Vec<(String, String)>,
    leftover: Vec<u8>,
}

/// Records a denial and answers the client with `403 Forbidden`.
///
/// The denial is recorded *before* the response is written. Diagnostics are
/// read by the caller that just received the 403, so writing first would let
/// a client observe a denial that the counters do not yet reflect.
fn deny(
    stream: &mut TcpStream,
    counters: &Counters,
    destination: Option<&HostPort>,
    reason: &str,
) -> EgressError {
    counters.denied.fetch_add(1, Ordering::SeqCst);
    let mut denials = counters
        .last_denials
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let (host, port) = destination.map_or((String::new(), 0), |destination| {
        (destination.host().to_string(), destination.port())
    });
    denials.push(EgressDenial {
        host,
        port,
        reason: reason.to_string(),
    });
    if denials.len() > MAX_DENIALS {
        denials.remove(0);
    }
    drop(denials);
    let _ = respond(stream, 403, "Forbidden", reason);
    EgressError::Denied(reason.to_string())
}

fn serve(
    mut stream: TcpStream,
    policy: &EgressPolicy,
    resolver: &dyn Resolver,
    counters: &Counters,
) -> Result<(), EgressError> {
    counters.requests.fetch_add(1, Ordering::SeqCst);
    stream.set_read_timeout(Some(policy.io_timeout))?;
    stream.set_write_timeout(Some(policy.io_timeout))?;

    let mut reader = BufReader::new(stream.try_clone()?);
    let request = match read_request(&mut reader) {
        Ok(request) => request,
        Err(error) => {
            let _ = respond(&mut stream, 400, "Bad Request", &error.to_string());
            return Err(error);
        }
    };

    if request.method == "CONNECT" {
        serve_connect(stream, request, policy, resolver, counters)
    } else {
        serve_absolute(stream, request, policy, resolver, counters)
    }
}

fn serve_connect(
    mut stream: TcpStream,
    request: Request,
    policy: &EgressPolicy,
    resolver: &dyn Resolver,
    counters: &Counters,
) -> Result<(), EgressError> {
    let destination = match parse_authority(&request.target, 443) {
        Ok(destination) => destination,
        Err(error) => {
            let _ = respond(&mut stream, 400, "Bad Request", &error.to_string());
            return Err(error);
        }
    };
    if let Err(error) = authorize(policy, &destination) {
        return Err(deny(
            &mut stream,
            counters,
            Some(&destination),
            &error.to_string(),
        ));
    }
    let upstream = match connect_pinned(policy, resolver, &destination) {
        Ok(upstream) => upstream,
        Err(error) => {
            return Err(deny(
                &mut stream,
                counters,
                Some(&destination),
                &error.to_string(),
            ));
        }
    };
    counters.forwarded.fetch_add(1, Ordering::SeqCst);
    stream.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")?;
    if !request.leftover.is_empty() {
        let mut upstream_write = upstream.try_clone()?;
        upstream_write.write_all(&request.leftover)?;
    }
    tunnel(stream, upstream, policy.io_timeout)
}

fn serve_absolute(
    mut stream: TcpStream,
    request: Request,
    policy: &EgressPolicy,
    resolver: &dyn Resolver,
    counters: &Counters,
) -> Result<(), EgressError> {
    let (authority, path) = match split_absolute(&request.target) {
        Ok(parts) => parts,
        Err(error) => {
            let _ = respond(&mut stream, 400, "Bad Request", &error.to_string());
            return Err(error);
        }
    };
    let destination = match parse_authority(authority, 80) {
        Ok(destination) => destination,
        Err(error) => {
            let _ = respond(&mut stream, 400, "Bad Request", &error.to_string());
            return Err(error);
        }
    };
    if let Err(error) = authorize(policy, &destination) {
        return Err(deny(
            &mut stream,
            counters,
            Some(&destination),
            &error.to_string(),
        ));
    }
    let mut upstream = match connect_pinned(policy, resolver, &destination) {
        Ok(upstream) => upstream,
        Err(error) => {
            return Err(deny(
                &mut stream,
                counters,
                Some(&destination),
                &error.to_string(),
            ));
        }
    };
    counters.forwarded.fetch_add(1, Ordering::SeqCst);

    let request_line = format!("{} {} {}\r\n", request.method, path, request.version);
    upstream.write_all(request_line.as_bytes())?;
    for (name, value) in &request.headers {
        if name.eq_ignore_ascii_case("proxy-connection")
            || name.eq_ignore_ascii_case("proxy-authorization")
            || name.eq_ignore_ascii_case("connection")
        {
            continue;
        }
        write!(upstream, "{name}: {value}\r\n")?;
    }
    upstream.write_all(b"Connection: close\r\n\r\n")?;
    if !request.leftover.is_empty() {
        upstream.write_all(&request.leftover)?;
    }
    std::io::copy(&mut upstream, &mut stream)?;
    // A plain close here could reset the connection on Windows and the client
    // would lose the end of the answer it was reading.
    linger(&mut stream);
    Ok(())
}

fn authorize(policy: &EgressPolicy, destination: &HostPort) -> Result<(), EgressError> {
    if policy.allows(destination.host(), destination.port()) {
        Ok(())
    } else {
        Err(EgressError::Denied(format!(
            "`{destination}` is not in the egress allowlist"
        )))
    }
}

fn connect_pinned(
    policy: &EgressPolicy,
    resolver: &dyn Resolver,
    destination: &HostPort,
) -> Result<TcpStream, EgressError> {
    let addresses = resolver
        .resolve(destination.host(), destination.port())
        .map_err(|error| {
            EgressError::Denied(format!("could not resolve `{destination}`: {error}"))
        })?;
    if addresses.is_empty() {
        return Err(EgressError::NoAddresses(destination.to_string()));
    }
    if !policy.allow_private {
        for address in &addresses {
            if is_private_ip(*address) {
                return Err(EgressError::Denied(format!(
                    "`{destination}` resolved to the private address {address}; refusing to connect"
                )));
            }
        }
    }

    let mut last_error = None;
    for address in addresses {
        let socket = SocketAddr::new(address, destination.port());
        match TcpStream::connect_timeout(&socket, policy.connect_timeout) {
            Ok(stream) => {
                stream.set_read_timeout(Some(policy.io_timeout))?;
                stream.set_write_timeout(Some(policy.io_timeout))?;
                return Ok(stream);
            }
            Err(error) => last_error = Some(error),
        }
    }
    Err(EgressError::Io(last_error.unwrap_or_else(|| {
        std::io::Error::other("no address could be reached")
    })))
}

fn tunnel(client: TcpStream, upstream: TcpStream, timeout: Duration) -> Result<(), EgressError> {
    client.set_read_timeout(Some(timeout))?;
    client.set_write_timeout(Some(timeout))?;
    upstream.set_read_timeout(Some(timeout))?;
    upstream.set_write_timeout(Some(timeout))?;

    let mut client_read = client.try_clone()?;
    let mut upstream_write = upstream.try_clone()?;
    let forward = std::thread::Builder::new()
        .name("ramharness-egress-forward".to_string())
        .spawn(move || {
            let _ = std::io::copy(&mut client_read, &mut upstream_write);
            let _ = upstream_write.shutdown(Shutdown::Write);
        })
        .map_err(EgressError::Io)?;

    let mut upstream_read = upstream;
    let mut client_write = client;
    let _ = std::io::copy(&mut upstream_read, &mut client_write);
    let _ = client_write.shutdown(Shutdown::Write);
    let _ = forward.join();
    Ok(())
}

fn read_request(reader: &mut BufReader<TcpStream>) -> Result<Request, EgressError> {
    let mut head = Vec::new();
    loop {
        let mut line = String::new();
        let read = reader.read_line(&mut line)?;
        if read == 0 {
            return Err(EgressError::BadRequest(
                "connection closed before the request headers ended".to_string(),
            ));
        }
        head.extend_from_slice(line.as_bytes());
        if head.len() > MAX_HEADER_BYTES {
            return Err(EgressError::BadRequest(format!(
                "request headers exceed {MAX_HEADER_BYTES} bytes"
            )));
        }
        if line == "\r\n" || line == "\n" {
            break;
        }
    }

    let text = String::from_utf8(head)
        .map_err(|_| EgressError::BadRequest("headers are not UTF-8".to_string()))?;
    let mut lines = text.lines();
    let request_line = lines
        .next()
        .ok_or_else(|| EgressError::BadRequest("missing request line".to_string()))?;
    let mut parts = request_line.split_whitespace();
    let method = parts
        .next()
        .ok_or_else(|| EgressError::BadRequest("missing method".to_string()))?
        .to_ascii_uppercase();
    let target = parts
        .next()
        .ok_or_else(|| EgressError::BadRequest("missing target".to_string()))?
        .to_string();
    let version = parts
        .next()
        .ok_or_else(|| EgressError::BadRequest("missing HTTP version".to_string()))?
        .to_string();
    if !version.starts_with("HTTP/1.") {
        return Err(EgressError::BadRequest(format!(
            "unsupported HTTP version `{version}`"
        )));
    }

    let mut headers = Vec::new();
    for line in lines {
        if line.is_empty() {
            continue;
        }
        let Some((name, value)) = line.split_once(':') else {
            return Err(EgressError::BadRequest(format!(
                "malformed header `{line}`"
            )));
        };
        headers.push((name.trim().to_string(), value.trim().to_string()));
    }

    let leftover = reader.buffer().to_vec();
    let buffered = leftover.len();
    reader.consume(buffered);

    Ok(Request {
        method,
        target,
        version,
        headers,
        leftover,
    })
}

fn respond(
    stream: &mut TcpStream,
    status: u16,
    reason: &str,
    message: &str,
) -> std::io::Result<()> {
    let body = format!("{message}\n");
    write!(
        stream,
        "HTTP/1.1 {status} {reason}\r\nContent-Type: text/plain; charset=utf-8\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )?;
    stream.flush()?;
    linger(stream);
    Ok(())
}

/// Ends a connection the proxy answered without reading all of it.
///
/// Closing a socket that still holds unread client bytes makes the OS send a
/// reset, and on Windows the reset can discard the answer just written: the
/// client sees "connection reset" instead of the 403 and its reason. Shut the
/// write side first, then read what the client still sends, briefly and
/// bounded, so the close is graceful.
fn linger(stream: &mut TcpStream) {
    let _ = stream.shutdown(Shutdown::Write);
    let _ = stream.set_read_timeout(Some(Duration::from_millis(200)));
    let mut buffer = [0u8; 4096];
    let mut drained = 0usize;
    while drained < 64 * 1024 {
        match stream.read(&mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(read) => drained += read,
        }
    }
}

fn split_absolute(target: &str) -> Result<(&str, String), EgressError> {
    let rest = target.strip_prefix("http://").ok_or_else(|| {
        EgressError::BadRequest(format!(
            "absolute-form target `{target}` is not plain http://"
        ))
    })?;
    let split = rest.find(['/', '?']).unwrap_or(rest.len());
    let authority = &rest[..split];
    if authority.is_empty() {
        return Err(EgressError::BadRequest(
            "absolute-form target has no authority".to_string(),
        ));
    }
    let path = if split == rest.len() {
        "/".to_string()
    } else if rest[split..].starts_with('?') {
        format!("/{}", &rest[split..])
    } else {
        rest[split..].to_string()
    };
    Ok((authority, path))
}

/// Parses `host:port`, `[v6]:port` or a bare host with `default_port`.
pub fn parse_authority(authority: &str, default_port: u16) -> Result<HostPort, EgressError> {
    let authority = authority.trim();
    if let Some(rest) = authority.strip_prefix('[') {
        let (host, tail) = rest.split_once(']').ok_or_else(|| {
            EgressError::BadRequest(format!("unterminated IPv6 authority `{authority}`"))
        })?;
        let port = match tail.strip_prefix(':') {
            Some(port) => port
                .parse()
                .map_err(|_| EgressError::BadRequest(format!("bad port in `{authority}`")))?,
            None if tail.is_empty() => default_port,
            None => {
                return Err(EgressError::BadRequest(format!(
                    "malformed IPv6 authority `{authority}`"
                )));
            }
        };
        return HostPort::new(host, port);
    }
    match authority.rsplit_once(':') {
        Some((host, port)) if !host.contains(':') => HostPort::new(
            host,
            port.parse()
                .map_err(|_| EgressError::BadRequest(format!("bad port in `{authority}`")))?,
        ),
        Some(_) => Err(EgressError::BadRequest(format!(
            "IPv6 addresses in `{authority}` need brackets"
        ))),
        None => HostPort::new(authority, default_port),
    }
}

/// Whether an address is loopback, private, link-local, metadata or otherwise
/// not a public internet destination.
pub fn is_private_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(address) => is_private_v4(address),
        IpAddr::V6(address) => is_private_v6(address),
    }
}

fn is_private_v4(address: Ipv4Addr) -> bool {
    let octets = address.octets();
    address.is_private()
        || address.is_loopback()
        || address.is_link_local()
        || address.is_broadcast()
        || address.is_documentation()
        || address.is_unspecified()
        || address.is_multicast()
        || octets[0] == 0
        || (octets[0] == 100 && (64..=127).contains(&octets[1]))
        || (octets[0] == 192 && octets[1] == 0 && octets[2] == 0)
        || (octets[0] == 198 && (octets[1] == 18 || octets[1] == 19))
        || octets[0] >= 240
}

fn is_private_v6(address: Ipv6Addr) -> bool {
    if let Some(mapped) = address.to_ipv4_mapped() {
        return is_private_v4(mapped);
    }
    address.is_loopback()
        || address.is_unspecified()
        || address.is_unique_local()
        || address.is_unicast_link_local()
        || address.is_multicast()
        || (address.segments()[0] == 0x2001 && address.segments()[1] == 0x0db8)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use std::io::Read;
    use std::sync::atomic::AtomicUsize;
    use std::thread;

    #[derive(Debug)]
    struct FixedResolver {
        addresses: Vec<IpAddr>,
        calls: Arc<AtomicUsize>,
    }

    impl FixedResolver {
        fn new(addresses: Vec<IpAddr>) -> Self {
            Self {
                addresses,
                calls: Arc::new(AtomicUsize::new(0)),
            }
        }
    }

    impl Resolver for FixedResolver {
        fn resolve(&self, _host: &str, _port: u16) -> std::io::Result<Vec<IpAddr>> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Ok(self.addresses.clone())
        }
    }

    fn host_port(host: &str, port: u16) -> HostPort {
        HostPort::new(host, port).unwrap_or_else(|error| panic!("host: {error}"))
    }

    fn read_head(stream: &mut TcpStream) -> String {
        let mut head = Vec::new();
        let mut byte = [0u8; 1];
        while !head.ends_with(b"\r\n\r\n") {
            match stream.read(&mut byte) {
                Ok(0) => break,
                Ok(_) => head.push(byte[0]),
                Err(error) => panic!("read: {error}"),
            }
        }
        String::from_utf8_lossy(&head).into_owned()
    }

    #[test]
    fn private_addresses_are_recognised() {
        for address in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.1",
            "192.168.1.1",
            "169.254.169.254",
            "100.64.0.1",
            "0.0.0.0",
            "::1",
            "fd00::1",
            "fe80::1",
            "::ffff:127.0.0.1",
        ] {
            let ip: IpAddr = address
                .parse()
                .unwrap_or_else(|error| panic!("{address}: {error}"));
            assert!(is_private_ip(ip), "{address} must be private");
        }
        for address in ["1.1.1.1", "8.8.8.8", "2606:4700:4700::1111"] {
            let ip: IpAddr = address
                .parse()
                .unwrap_or_else(|error| panic!("{address}: {error}"));
            assert!(!is_private_ip(ip), "{address} must be public");
        }
    }

    #[test]
    fn the_allowlist_matches_exact_hosts_ports_and_wildcards() {
        let policy = EgressPolicy::new([
            host_port("api.example.com", 443),
            host_port("*.trusted.test", 8443),
        ]);
        assert!(policy.allows("api.example.com", 443));
        assert!(policy.allows("API.EXAMPLE.COM", 443));
        assert!(!policy.allows("api.example.com", 80));
        assert!(policy.allows("a.trusted.test", 8443));
        assert!(!policy.allows("trusted.test", 8443));
        assert!(!policy.allows("evil-trusted.test", 8443));
    }

    #[test]
    fn authorities_parse_with_and_without_ports() {
        assert_eq!(
            parse_authority("example.com", 80).unwrap_or_else(|error| panic!("{error}")),
            host_port("example.com", 80)
        );
        assert_eq!(
            parse_authority("example.com:8080", 80).unwrap_or_else(|error| panic!("{error}")),
            host_port("example.com", 8080)
        );
        assert_eq!(
            parse_authority("[::1]:443", 80).unwrap_or_else(|error| panic!("{error}")),
            host_port("::1", 443)
        );
        assert!(parse_authority("::1:443", 80).is_err());
        assert!(parse_authority("example.com:0", 80).is_err());
    }

    #[test]
    fn a_private_resolution_is_denied_even_when_the_host_is_allowlisted() {
        let resolver = Arc::new(FixedResolver::new(vec![IpAddr::V4(Ipv4Addr::LOCALHOST)]));
        let policy = EgressPolicy::new([host_port("pinned.test", 443)]);
        let proxy = EgressProxy::start_with_resolver(policy, resolver)
            .unwrap_or_else(|error| panic!("proxy: {error}"));
        let mut stream =
            TcpStream::connect(proxy.addr()).unwrap_or_else(|error| panic!("connect: {error}"));
        stream
            .write_all(b"CONNECT pinned.test:443 HTTP/1.1\r\nHost: pinned.test:443\r\n\r\n")
            .unwrap_or_else(|error| panic!("write: {error}"));
        let head = read_head(&mut stream);
        assert!(head.contains("403 Forbidden"), "{head}");
        let diagnostics = proxy.diagnostics();
        assert_eq!(diagnostics.denied, 1);
        assert_eq!(diagnostics.forwarded, 0);
        assert!(
            diagnostics.last_denials[0]
                .reason
                .contains("private address")
        );
    }

    #[test]
    fn a_host_outside_the_allowlist_is_denied() {
        let resolver = Arc::new(FixedResolver::new(vec![IpAddr::V4(Ipv4Addr::LOCALHOST)]));
        let policy = EgressPolicy::new([host_port("allowed.test", 443)]).allow_private(true);
        let proxy = EgressProxy::start_with_resolver(policy, resolver)
            .unwrap_or_else(|error| panic!("proxy: {error}"));
        let mut stream =
            TcpStream::connect(proxy.addr()).unwrap_or_else(|error| panic!("connect: {error}"));
        stream
            .write_all(b"CONNECT other.test:443 HTTP/1.1\r\nHost: other.test:443\r\n\r\n")
            .unwrap_or_else(|error| panic!("write: {error}"));
        let head = read_head(&mut stream);
        assert!(head.contains("403 Forbidden"), "{head}");
        assert_eq!(proxy.diagnostics().denied, 1);
    }

    #[test]
    fn connect_tunnels_to_the_pinned_address() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .unwrap_or_else(|error| panic!("listener: {error}"));
        let upstream = listener
            .local_addr()
            .unwrap_or_else(|error| panic!("addr: {error}"));
        let server = thread::spawn(move || {
            let (mut stream, _) = listener
                .accept()
                .unwrap_or_else(|error| panic!("accept: {error}"));
            let mut buffer = [0u8; 4];
            stream
                .read_exact(&mut buffer)
                .unwrap_or_else(|error| panic!("read: {error}"));
            stream
                .write_all(&buffer)
                .unwrap_or_else(|error| panic!("write: {error}"));
        });

        let resolver = Arc::new(FixedResolver::new(vec![IpAddr::V4(Ipv4Addr::LOCALHOST)]));
        let calls = Arc::clone(&resolver.calls);
        let policy =
            EgressPolicy::new([host_port("pinned.test", upstream.port())]).allow_private(true);
        let proxy = EgressProxy::start_with_resolver(policy, resolver)
            .unwrap_or_else(|error| panic!("proxy: {error}"));
        let mut stream =
            TcpStream::connect(proxy.addr()).unwrap_or_else(|error| panic!("connect: {error}"));
        stream
            .write_all(
                format!(
                    "CONNECT pinned.test:{} HTTP/1.1\r\nHost: pinned.test\r\n\r\n",
                    upstream.port()
                )
                .as_bytes(),
            )
            .unwrap_or_else(|error| panic!("write: {error}"));
        let head = read_head(&mut stream);
        assert!(head.contains("200 Connection Established"), "{head}");
        stream
            .write_all(b"ping")
            .unwrap_or_else(|error| panic!("write: {error}"));
        let mut echoed = [0u8; 4];
        stream
            .read_exact(&mut echoed)
            .unwrap_or_else(|error| panic!("read: {error}"));
        assert_eq!(&echoed, b"ping");
        server
            .join()
            .unwrap_or_else(|_| panic!("server thread panicked"));
        assert_eq!(calls.load(Ordering::SeqCst), 1, "DNS must be pinned");
        assert_eq!(proxy.diagnostics().forwarded, 1);
    }

    #[test]
    fn absolute_form_requests_are_forwarded_as_origin_form() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .unwrap_or_else(|error| panic!("listener: {error}"));
        let upstream = listener
            .local_addr()
            .unwrap_or_else(|error| panic!("addr: {error}"));
        let server = thread::spawn(move || {
            let (mut stream, _) = listener
                .accept()
                .unwrap_or_else(|error| panic!("accept: {error}"));
            let head = read_head(&mut stream);
            assert!(head.starts_with("GET /hello HTTP/1.1\r\n"), "{head}");
            stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
                .unwrap_or_else(|error| panic!("write: {error}"));
        });

        let resolver = Arc::new(FixedResolver::new(vec![IpAddr::V4(Ipv4Addr::LOCALHOST)]));
        let policy =
            EgressPolicy::new([host_port("pinned.test", upstream.port())]).allow_private(true);
        let proxy = EgressProxy::start_with_resolver(policy, resolver)
            .unwrap_or_else(|error| panic!("proxy: {error}"));
        let mut stream =
            TcpStream::connect(proxy.addr()).unwrap_or_else(|error| panic!("connect: {error}"));
        stream
            .write_all(
                format!(
                    "GET http://pinned.test:{}/hello HTTP/1.1\r\nHost: pinned.test\r\n\r\n",
                    upstream.port()
                )
                .as_bytes(),
            )
            .unwrap_or_else(|error| panic!("write: {error}"));
        let mut response = String::new();
        stream
            .read_to_string(&mut response)
            .unwrap_or_else(|error| panic!("read: {error}"));
        assert!(response.ends_with("ok"), "{response}");
        server
            .join()
            .unwrap_or_else(|_| panic!("server thread panicked"));
    }

    #[test]
    fn malformed_requests_get_a_400() {
        let resolver = Arc::new(FixedResolver::new(vec![IpAddr::V4(Ipv4Addr::LOCALHOST)]));
        let proxy = EgressProxy::start_with_resolver(EgressPolicy::default(), resolver)
            .unwrap_or_else(|error| panic!("proxy: {error}"));
        let mut stream =
            TcpStream::connect(proxy.addr()).unwrap_or_else(|error| panic!("connect: {error}"));
        stream
            .write_all(b"not-http\r\n\r\n")
            .unwrap_or_else(|error| panic!("write: {error}"));
        let head = read_head(&mut stream);
        assert!(head.contains("400 Bad Request"), "{head}");
    }

    #[test]
    fn absolute_targets_split_into_authority_and_path() {
        assert_eq!(
            split_absolute("http://example.com").unwrap_or_else(|error| panic!("{error}")),
            ("example.com", "/".to_string())
        );
        assert_eq!(
            split_absolute("http://example.com/a/b?q=1").unwrap_or_else(|error| panic!("{error}")),
            ("example.com", "/a/b?q=1".to_string())
        );
        assert_eq!(
            split_absolute("http://example.com?q=1").unwrap_or_else(|error| panic!("{error}")),
            ("example.com", "/?q=1".to_string())
        );
        assert!(split_absolute("https://example.com").is_err());
    }
}
