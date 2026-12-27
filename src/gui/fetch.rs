//! Link queue for Home: analyses links on background threads at a pace the user sets.
//! At most `parallel` links run together and each start waits `delay` after the one before it.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::model::MediaInfo;

pub type Outcome = Result<MediaInfo, String>;

enum State {
    Waiting,
    Fetching,
    Ready(Box<Outcome>),
    /// Result handed to the UI; `true` when it loaded.
    Taken(bool),
}

struct Link {
    url: String,
    server: String,
    state: State,
}

struct Inner {
    links: Vec<Link>,
    parallel: usize,
    delay: Duration,
    paused: bool,
    stopped: bool,
    /// The scheduler thread has exited: nothing more will start.
    closed: bool,
    last_start: Option<Instant>,
}

impl Inner {
    fn count(&self, f: impl Fn(&State) -> bool) -> usize {
        self.links.iter().filter(|l| f(&l.state)).count()
    }
    fn wait_left(&self) -> Duration {
        self.last_start.map_or(Duration::ZERO, |t| self.delay.saturating_sub(t.elapsed()))
    }
}

pub struct Snapshot {
    pub total: usize,
    pub done: usize,
    pub fetching: usize,
    pub waiting: usize,
    pub paused: bool,
    pub stopped: bool,
    /// Time until the next link may start.
    pub next_in: Duration,
}

pub struct Fetch(Arc<Mutex<Inner>>);

impl Fetch {
    /// `scrape(url, server)` runs on worker threads; `wake` is called whenever a result is ready.
    pub fn start(links: Vec<(String, String)>, parallel: usize, delay: Duration, scrape: impl Fn(&str, &str) -> Outcome + Send + Sync + 'static, wake: impl Fn() + Send + Sync + 'static) -> Self {
        let links = links.into_iter().map(|(url, server)| Link { url, server, state: State::Waiting }).collect();
        let q = Arc::new(Mutex::new(Inner { links, parallel, delay, paused: false, stopped: false, closed: false, last_start: None }));
        let (shared, scrape, wake) = (q.clone(), Arc::new(scrape), Arc::new(wake));
        std::thread::spawn(move || {
            loop {
                {
                    let mut g = shared.lock().unwrap();
                    let running = g.count(|s| matches!(s, State::Fetching));
                    let next = g.links.iter().position(|l| matches!(l.state, State::Waiting));
                    if g.stopped || (next.is_none() && running == 0) {
                        g.closed = true;
                        break;
                    }
                    if let Some(i) = next.filter(|_| !g.paused && running < g.parallel.max(1) && g.wait_left().is_zero()) {
                        g.last_start = Some(Instant::now());
                        g.links[i].state = State::Fetching;
                        let (url, server) = (g.links[i].url.clone(), g.links[i].server.clone());
                        let (shared, scrape, wake) = (shared.clone(), scrape.clone(), wake.clone());
                        std::thread::spawn(move || {
                            // A crash in one scraper must not leave its link loading forever.
                            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| scrape(&url, &server))).unwrap_or_else(|_| Err("This link could not be read.".into()));
                            shared.lock().unwrap().links[i].state = State::Ready(Box::new(r));
                            wake();
                        });
                    }
                }
                std::thread::sleep(Duration::from_millis(40));
            }
            wake();
        });
        Fetch(q)
    }

    /// Adds links to a running queue, skipping ones already in it. False when the queue has ended.
    pub fn append(&self, links: Vec<(String, String)>) -> bool {
        let mut g = self.0.lock().unwrap();
        if g.closed || g.stopped {
            return false;
        }
        for (url, server) in links {
            if !g.links.iter().any(|l| l.url == url) {
                g.links.push(Link { url, server, state: State::Waiting });
            }
        }
        true
    }

    /// New limits apply at once, also to links already waiting.
    pub fn set_limits(&self, parallel: usize, delay: Duration) {
        let mut g = self.0.lock().unwrap();
        g.parallel = parallel;
        g.delay = delay;
    }

    pub fn set_paused(&self, on: bool) {
        self.0.lock().unwrap().paused = on;
    }

    /// Starts no more links. Those already loading still finish.
    pub fn stop(&self) {
        self.0.lock().unwrap().stopped = true;
    }

    pub fn take_ready(&self) -> Vec<(String, Outcome)> {
        let mut g = self.0.lock().unwrap();
        let mut out = vec![];
        for l in g.links.iter_mut().filter(|l| matches!(l.state, State::Ready(_))) {
            if let State::Ready(r) = std::mem::replace(&mut l.state, State::Taken(false)) {
                l.state = State::Taken(r.is_ok());
                out.push((l.url.clone(), *r));
            }
        }
        out
    }

    pub fn finished(&self) -> bool {
        let g = self.0.lock().unwrap();
        g.closed && g.count(|s| matches!(s, State::Fetching | State::Ready(_))) == 0
    }

    /// Links split into (loaded, not loaded: failed or never started).
    pub fn split(&self) -> (Vec<String>, Vec<String>) {
        let g = self.0.lock().unwrap();
        let (ok, rest): (Vec<_>, Vec<_>) = g.links.iter().partition(|l| matches!(l.state, State::Taken(true)));
        (ok.into_iter().map(|l| l.url.clone()).collect(), rest.into_iter().map(|l| l.url.clone()).collect())
    }

    pub fn snapshot(&self) -> Snapshot {
        let g = self.0.lock().unwrap();
        Snapshot {
            total: g.links.len(),
            done: g.count(|s| matches!(s, State::Ready(_) | State::Taken(_))),
            fetching: g.count(|s| matches!(s, State::Fetching)),
            waiting: g.count(|s| matches!(s, State::Waiting)),
            paused: g.paused,
            stopped: g.stopped,
            next_in: g.wait_left(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn links(n: usize) -> Vec<(String, String)> {
        (0..n).map(|i| (format!("https://x/{i}"), "auto".to_string())).collect()
    }
    fn drain(f: &Fetch) -> Vec<(String, Outcome)> {
        let (t, mut out) = (Instant::now(), vec![]);
        while !f.finished() {
            assert!(t.elapsed().as_secs() < 20, "queue never finished");
            out.extend(f.take_ready());
            std::thread::sleep(Duration::from_millis(5));
        }
        out
    }

    #[test]
    fn never_runs_more_than_the_limit() {
        let (now, max) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let (n, m) = (now.clone(), max.clone());
        let f = Fetch::start(
            links(6),
            2,
            Duration::ZERO,
            move |u, _| {
                m.fetch_max(n.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
                std::thread::sleep(Duration::from_millis(150));
                n.fetch_sub(1, Ordering::SeqCst);
                if u.ends_with('3') { panic!("scraper bug") }
                Ok(MediaInfo::new("t", vec![], u))
            },
            || {},
        );
        let out = drain(&f);
        assert_eq!((out.len(), max.load(Ordering::SeqCst)), (6, 2));
        assert_eq!(f.split().1, ["https://x/3"]);
    }

    #[test]
    fn spaces_starts_and_stops() {
        let starts = Arc::new(Mutex::new(vec![]));
        let s = starts.clone();
        let f = Fetch::start(
            links(3),
            8,
            Duration::from_millis(200),
            move |u, _| {
                s.lock().unwrap().push(Instant::now());
                Ok(MediaInfo::new("t", vec![], u))
            },
            || {},
        );
        assert!(f.append(links(4))); // three known links, one new
        drain(&f);
        let v = starts.lock().unwrap().clone();
        assert_eq!(v.len(), 4);
        assert!(v.windows(2).all(|w| w[1] - w[0] >= Duration::from_millis(150)), "{v:?}");
        assert!(!f.append(links(9)));

        let f = Fetch::start(links(5), 1, Duration::from_secs(60), |u, _| Ok(MediaInfo::new("t", vec![], u)), || {});
        std::thread::sleep(Duration::from_millis(150));
        f.stop();
        assert_eq!(drain(&f).len(), 1);
        assert_eq!(f.split().1.len(), 4);
    }
}
