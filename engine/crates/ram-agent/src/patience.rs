//! How long to wait for a model that says nothing.
//!
//! A cloud provider answers a live request within a second or two, so 90 s
//! without a word means the request is lost and asking again does better. Once
//! the answer has begun, silence means less: several providers hold a tool call
//! back until it is whole, and a long file in one is minutes of nothing. Lines
//! that only keep the connection open (`: waiting`) show that somebody is there.

use std::sync::Arc;
use std::sync::Mutex;
use std::sync::PoisonError;
use std::time::Duration;

use futures::Stream;
use futures::StreamExt;
use tokio::time::Instant;

const LOCAL: Duration = Duration::from_secs(300);
const CLOUD: Duration = Duration::from_secs(90);
/// Providers that are never on this computer, also when a proxy on it stands
/// in between.
const HOSTED: [&str; 5] = ["nim", "openai", "gemini", "openrouter", "chatgpt"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Patience {
    /// Silence before the answer begins.
    pub start: Duration,
    /// Silence within an answer.
    pub within: Duration,
    /// Time without any part of an answer, however often the provider says
    /// that it is still there.
    pub queued: Duration,
}

impl Patience {
    /// Whether the endpoint is on this computer or its network.
    pub fn is_near(name: &str, base_url: &str) -> bool {
        !HOSTED.contains(&name) && is_local(base_url)
    }

    /// A local model on a laptop can think for minutes before its first
    /// token, so loopback and private-network endpoints get longer.
    pub fn with(name: &str, base_url: &str) -> Self {
        let local = Self::is_near(name, base_url);
        Self {
            start: if local { LOCAL } else { CLOUD },
            within: LOCAL,
            queued: Duration::from_secs(600),
        }
    }
}

fn is_local(base_url: &str) -> bool {
    let host = base_url
        .split("://")
        .nth(1)
        .unwrap_or(base_url)
        .split('/')
        .next()
        .unwrap_or_default();
    let host = host.rsplit_once('@').map_or(host, |(_, host)| host);
    let host = if host.starts_with('[') {
        host.split(']')
            .next()
            .map_or(host, |h| h.trim_start_matches('['))
    } else {
        host.split(':').next().unwrap_or(host)
    };
    host.eq_ignore_ascii_case("localhost")
        || host.parse::<std::net::IpAddr>().is_ok_and(|ip| match ip {
            std::net::IpAddr::V4(v4) => {
                v4.is_loopback() || v4.is_unspecified() || v4.is_private() || v4.is_link_local()
            }
            std::net::IpAddr::V6(v6) => v6.is_loopback() || v6.is_unspecified(),
        })
}

/// When the last byte of an answer came in, whatever it said.
#[derive(Debug, Clone)]
pub struct Heard(Arc<Mutex<Instant>>);

impl Heard {
    pub fn now() -> Self {
        Self(Arc::new(Mutex::new(Instant::now())))
    }

    pub fn mark(&self) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Instant::now();
    }

    fn at(&self) -> Instant {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The wait for a part of an answer has been too long.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Silent;

/// The next part of an answer. `last` is when the previous part came, `None`
/// before the first one.
pub async fn next_part<S: Stream + Unpin>(
    parts: &mut S,
    heard: &Heard,
    asked: Instant,
    last: Option<Instant>,
    patience: Patience,
) -> Result<Option<S::Item>, Silent> {
    let quiet = if last.is_some() {
        patience.within
    } else {
        patience.start
    };
    let end = last.unwrap_or(asked) + patience.queued.max(quiet);
    loop {
        let until = end.min(heard.at() + quiet);
        match tokio::time::timeout_at(until, parts.next()).await {
            Ok(part) => return Ok(part),
            Err(_) if Instant::now() < end.min(heard.at() + quiet) => {}
            Err(_) => return Err(Silent),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn local_endpoints_get_longer_to_start_than_cloud_ones() {
        let start = |name, url| Patience::with(name, url).start.as_secs();
        assert_eq!(start("nim", "http://127.0.0.1:4000/v1"), 90);
        for local in [
            "http://localhost:8080/v1",
            "http://127.0.0.1:11434/v1",
            "http://[::1]:8000/v1",
            "http://0.0.0.0:9000",
            "http://192.168.1.20:8080/v1",
        ] {
            assert_eq!(start("compatible", local), 300, "{local}");
        }
        for cloud in [
            "https://integrate.api.nvidia.com/v1",
            "https://openrouter.ai/api/v1",
            "https://user:pw@api.example.com:443/v1",
        ] {
            assert_eq!(start("compatible", cloud), 90, "{cloud}");
        }
    }
}
