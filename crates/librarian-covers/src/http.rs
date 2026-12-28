//! Fetching over HTTP, politely: one identifying User-Agent, a time limit, a few retries.
//!
//! The collectors take a [`Fetch`] rather than a client, so a run can be kept off the network
//! ([`Offline`]) and tests can answer from canned responses.
use std::io::Read;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

/// How every request identifies itself. Nothing else about the machine or its user is sent.
pub const USER_AGENT: &str = "gutenberg-library-builder/1.0";

/// No response body larger than this is read.
const MAX_BODY: u64 = 64 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct Request<'a> {
    pub url: &'a str,
    pub timeout: Duration,
    /// How many times to try before giving up.
    pub tries: u32,
    pub accept: Option<&'a str>,
}

impl<'a> Request<'a> {
    pub fn new(url: &'a str) -> Self { Request { url, timeout: Duration::from_secs(60), tries: 3, accept: None } }
    pub fn timeout(mut self, secs: u64) -> Self { self.timeout = Duration::from_secs(secs); self }
    pub fn tries(mut self, tries: u32) -> Self { self.tries = tries; self }
    pub fn accept(mut self, accept: &'a str) -> Self { self.accept = Some(accept); self }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Fetched {
    Body(Vec<u8>),
    /// The server says there is no such thing; asking again will not help.
    NotFound,
    /// No answer this time (network trouble, a server error, or running offline).
    Failed,
}

impl Fetched {
    pub fn body(self) -> Option<Vec<u8>> {
        match self { Fetched::Body(b) => Some(b), _ => None }
    }
    /// The body as text; bytes that are not UTF-8 become U+FFFD.
    pub fn text(self) -> Option<String> { self.body().map(|b| String::from_utf8_lossy(&b).into_owned()) }
}

pub trait Fetch: Sync {
    fn fetch(&self, request: &Request) -> Fetched;
    /// Wait between requests. Sources of canned answers do not need to.
    fn pause(&self, duration: Duration) { std::thread::sleep(duration); }
}

/// The real network. Follows redirects and uses the proxy and certificates the environment names.
pub struct Web {
    agent: ureq::Agent,
    requests: AtomicUsize,
}

impl Web {
    pub fn new() -> Self {
        let agent = ureq::AgentBuilder::new().user_agent(USER_AGENT).redirects(8).try_proxy_from_env(true).timeout_connect(Duration::from_secs(30)).build();
        Web { agent, requests: AtomicUsize::new(0) }
    }
    /// How many requests have been sent, retries included.
    pub fn requests(&self) -> usize { self.requests.load(Ordering::Relaxed) }

    fn once(&self, request: &Request) -> Fetched {
        self.requests.fetch_add(1, Ordering::Relaxed);
        let mut call = self.agent.get(request.url).timeout(request.timeout);
        if let Some(accept) = request.accept { call = call.set("Accept", accept); }
        match call.call() {
            Ok(response) => {
                let mut body = Vec::new();
                match response.into_reader().take(MAX_BODY + 1).read_to_end(&mut body) {
                    Ok(n) if n as u64 <= MAX_BODY => Fetched::Body(body),
                    _ => Fetched::Failed,
                }
            }
            Err(ureq::Error::Status(404, _)) => Fetched::NotFound,
            Err(_) => Fetched::Failed,
        }
    }
}

impl Default for Web {
    fn default() -> Self { Self::new() }
}

impl Fetch for Web {
    fn fetch(&self, request: &Request) -> Fetched {
        for attempt in 0..request.tries {
            match self.once(request) {
                Fetched::Failed => std::thread::sleep(Duration::from_secs(3 * (attempt as u64 + 1))),
                answer => return answer,
            }
        }
        Fetched::Failed
    }
}

/// Never touches the network: every request fails at once. Counts what would have been asked.
#[derive(Default)]
pub struct Offline {
    refused: AtomicUsize,
}

impl Offline {
    pub fn refused(&self) -> usize { self.refused.load(Ordering::Relaxed) }
}

impl Fetch for Offline {
    fn fetch(&self, _request: &Request) -> Fetched {
        self.refused.fetch_add(1, Ordering::Relaxed);
        Fetched::Failed
    }
    fn pause(&self, _duration: Duration) {}
}

/// Run `work` on every item using up to `workers` threads; results come back in the order of the items.
pub fn parallel<T: Sync, R: Send>(items: &[T], workers: usize, work: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let next = AtomicUsize::new(0);
    let mut results: Vec<(usize, R)> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers.clamp(1, items.len().max(1)))
            .map(|_| {
                scope.spawn(|| {
                    let mut done = Vec::new();
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        let Some(item) = items.get(i) else { break };
                        done.push((i, work(item)));
                    }
                    done
                })
            })
            .collect();
        handles.into_iter().flat_map(|h| h.join().expect("worker thread panicked")).collect()
    });
    results.sort_by_key(|(i, _)| *i);
    results.into_iter().map(|(_, r)| r).collect()
}

#[cfg(test)]
pub mod testing {
    use super::*;
    use std::collections::HashMap;
    use std::sync::Mutex;

    /// Answers from a fixed table of URL -> body and remembers what was asked. Anything else is not found.
    #[derive(Default)]
    pub struct Canned {
        pub answers: HashMap<String, Vec<u8>>,
        pub asked: Mutex<Vec<String>>,
    }

    impl Canned {
        pub fn with(mut self, url: &str, body: impl Into<Vec<u8>>) -> Self { self.answers.insert(url.to_string(), body.into()); self }
        pub fn asked(&self) -> Vec<String> { self.asked.lock().unwrap().clone() }
    }

    impl Fetch for Canned {
        fn fetch(&self, request: &Request) -> Fetched {
            self.asked.lock().unwrap().push(request.url.to_string());
            self.answers.get(request.url).map(|b| Fetched::Body(b.clone())).unwrap_or(Fetched::NotFound)
        }
        fn pause(&self, _duration: Duration) {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parallel_keeps_order() {
        let items: Vec<u32> = (0..500).collect();
        assert_eq!(parallel(&items, 7, |n| n * 2), items.iter().map(|n| n * 2).collect::<Vec<_>>());
        assert!(parallel(&Vec::<u32>::new(), 4, |n| *n).is_empty());
    }

    #[test]
    fn offline_refuses_and_counts() {
        let offline = Offline::default();
        assert_eq!(offline.fetch(&Request::new("https://example.org/")), Fetched::Failed);
        assert_eq!(offline.refused(), 1);
    }
}
