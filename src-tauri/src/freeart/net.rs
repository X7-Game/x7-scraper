// SPDX-License-Identifier: GPL-3.0-or-later
//! The HTTP client of the free box art sources (libretro, LaunchBox,
//! TheGamesDB): small GETs with retries, and big downloads to a file with
//! If-Modified-Since, progress, a stop, and a broken connection taken up
//! where it broke off. A server that is down is left alone for a while
//! ([Health], ScreenScraper's too). None of these URLs carry a secret, so
//! they may be written to the log (stderr); the user gets the server's name.

use std::collections::HashMap;
use std::io::SeekFrom;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use reqwest::header;
use tokio::io::{AsyncSeekExt, AsyncWriteExt};

pub struct Net {
    http: reqwest::Client,
    /// the scrape's stop: a request in flight is dropped when it is set
    cancel: Option<Arc<AtomicBool>>,
    /// how each server answers in this scrape, by its host
    health: Mutex<HashMap<String, Arc<Health>>>,
}

/// Resolves once a scrape's stop is set (never without one).
pub async fn until_stopped(stop: Option<&AtomicBool>) {
    while !stop.is_some_and(|c| c.load(Ordering::SeqCst)) {
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

/// Why a request got nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NetError {
    /// the scrape was stopped
    Stopped,
    /// no connection, no answer in time, or a server that is busy (429,
    /// 5xx): the same request may work later
    Down(String),
    /// the server's answer was no, or something it should not be
    Refused(String),
    /// It does not give the file (401, 403), or sent a web page in its
    /// place. That may be so with all of its files: it was not really asked.
    Denied(String),
    /// One of the source's lists could not be had, and the others do not have
    /// the game: nobody was asked about it, and nobody answered.
    NoList(String),
}

impl std::fmt::Display for NetError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NetError::Stopped => write!(f, "stopped"),
            NetError::Down(m) | NetError::Refused(m) | NetError::Denied(m) | NetError::NoList(m) => write!(f, "{m}"),
        }
    }
}

/// What a big download did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fetched {
    /// the server said the copy we have is current (304)
    NotModified,
    /// written to the file; the server's Last-Modified, if it sent one
    Done { last_modified: Option<String> },
}

// ---- a server that is down -------------------------------------------------------------

/// How long a request goes on trying.
#[derive(Debug, Clone, Copy)]
pub struct Tries {
    /// the seconds before each further try
    pub waits: &'static [u64],
    /// no further try once the server has said nothing for so many seconds
    pub patience: u64,
    /// the seconds one try may take
    pub time: u64,
}

/// How a server answers. One that is down must not hold up every game: after
/// some failures in a row it is left alone for a while, and each request to it
/// ends at once. Then ONE request tries it again, and the others wait for what
/// comes of it ([Turn::ready]); with no answer either, the next rests are
/// longer. An answer makes it well again. One that answers with a no to every
/// request is left alone too ([Turn::denied]).
pub struct Health {
    /// so many failures in a row, and it is left alone
    limit: u32,
    /// for so many seconds, the first time and the next ones
    rests: [u64; 2],
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    /// failures in a row
    fails: u32,
    /// requests in a row that ended with a no
    noes: u32,
    /// it was left alone already since its last answer
    rested: bool,
    rest: Rest,
    /// since when it says nothing: the start of the first try it did not
    /// answer
    silent: Option<Instant>,
    /// its last answer, or the last failure that counted
    news: Option<Instant>,
    /// what the last failure was
    why: String,
}

#[derive(Default, Clone, Copy, PartialEq)]
enum Rest {
    #[default]
    No,
    /// left alone until then
    Until(Instant),
    /// one request is trying it again
    Trying,
}

/// One no may be about the one file; so many in a row are about all of them.
const NOES: u32 = 5;

/// Whether a server can be asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Asks {
    Now,
    /// it did not answer, and is left alone for so long yet
    Later(Duration),
    /// not any more in this scrape
    Never,
}

impl Health {
    pub fn new(limit: u32, rests: [u64; 2]) -> Health {
        Health { limit, rests, state: Mutex::default() }
    }

    /// It is left alone. True until it answers: also when its rest is over
    /// and the request that tries it again has not ended yet.
    pub fn resting(&self) -> bool {
        self.state.lock().unwrap().rest != Rest::No
    }

    pub fn asks(&self, now: Instant) -> Asks {
        match self.state.lock().unwrap().rest {
            Rest::No => Asks::Now,
            Rest::Until(end) if now >= end => Asks::Now,
            Rest::Until(end) => Asks::Later(end - now),
            // (another request finds out)
            Rest::Trying => Asks::Later(Duration::from_secs(5)),
        }
    }

    /// Its failures were not its own: as if there had been none.
    pub fn wake(&self) {
        *self.state.lock().unwrap() = State::default();
    }

    /// A new request: the tries it has, and the fewer ones when the server
    /// failed just before.
    pub fn turn(&self, tries: &'static Tries, doubt: &'static Tries, now: Instant) -> Turn<'_> {
        Turn { health: self, well: tries, doubt, tries, asked: now, first: now, began: now, count: 0, probe: false }
    }
}

/// One request to a server: its tries, and what they tell about the server.
pub struct Turn<'a> {
    health: &'a Health,
    well: &'static Tries,
    doubt: &'static Tries,
    /// the ones it goes by, settled with its first try
    tries: &'static Tries,
    asked: Instant,
    /// the start of its first try, and of the one under way
    first: Instant,
    began: Instant,
    count: usize,
    /// it is the one that tries a server that was left alone
    probe: bool,
}

impl Turn<'_> {
    /// Whether a try is of any use, asked before waiting for one too. Err:
    /// the server is left alone, or this request has waited long enough
    /// behind others that got nothing; what their trouble was.
    pub fn go_on(&mut self, now: Instant) -> Result<(), String> {
        let mut s = self.health.state.lock().unwrap();
        match s.rest {
            Rest::No => {}
            Rest::Trying if self.probe => {}
            Rest::Until(end) if now >= end => {
                s.rest = Rest::Trying;
                self.probe = true;
                self.asked = now;
            }
            _ => return Err(s.why.clone()),
        }
        if self.count == 0 {
            self.tries = if self.probe || s.fails > 0 { self.doubt } else { self.well };
        }
        match s.silent {
            // (its own wait before this try may end some seconds late)
            Some(t) if now - t.max(self.asked) > Duration::from_secs(self.tries.patience + 5) => Err(s.why.clone()),
            _ => Ok(()),
        }
    }

    /// The same as [Turn::go_on], but while another request finds out whether
    /// the server is back, this one waits for that, for some seconds.
    pub async fn ready(&mut self) -> Result<(), String> {
        let limit = Instant::now() + Duration::from_secs(10);
        loop {
            let r = self.go_on(Instant::now());
            let trying = self.health.state.lock().unwrap().rest == Rest::Trying;
            if r.is_ok() || !trying || Instant::now() > limit {
                return r;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    /// A try begins. Ok: the time it has; Err: see [Turn::go_on].
    pub fn begin(&mut self, now: Instant) -> Result<Duration, String> {
        self.go_on(now)?;
        if self.count == 0 {
            self.first = now;
        }
        self.count += 1;
        self.began = now;
        Ok(Duration::from_secs(self.tries.time))
    }

    /// The server answered, whatever it said.
    pub fn answered(&mut self, now: Instant) {
        *self.health.state.lock().unwrap() = State { news: Some(now), ..State::default() };
        self.probe = false;
    }

    /// It answered, but may have something better to say later. Some: the
    /// wait before the next try; None: that was the last one ([Turn::denied]).
    pub fn again(&mut self, now: Instant) -> Option<Duration> {
        let mut s = self.health.state.lock().unwrap();
        *s = State { news: Some(now), noes: s.noes, ..State::default() };
        self.probe = false;
        self.tries.waits.get(self.count - 1).map(|w| Duration::from_secs(*w))
    }

    /// It answered, and the request got nothing but a no (it is forbidden, the
    /// server is too busy, or its answer makes no sense). True: so did the
    /// last ones ([NOES]), and the server is left alone like one that does not
    /// answer.
    pub fn denied(&mut self, why: &str, now: Instant) -> bool {
        let mut s = self.health.state.lock().unwrap();
        let (noes, rested) = (s.noes + 1, s.rested);
        *s = State { news: Some(now), noes, ..State::default() };
        self.probe = false;
        if noes < NOES {
            return false;
        }
        let [first, next] = self.health.rests;
        s.rest = Rest::Until(now + Duration::from_secs(if rested { next } else { first }));
        s.rested = true;
        s.why = why.to_string();
        true
    }

    /// The try got no answer. Some: the wait before the next one; None: that
    /// was the last one, and it counts against the server, with this weight.
    pub fn failed(&mut self, why: &str, weight: u32, now: Instant) -> Option<Duration> {
        let mut s = self.health.state.lock().unwrap();
        s.why = why.to_string();
        let (began, news) = (self.began, s.news);
        let silent = *s.silent.get_or_insert(news.map_or(began, |t| t.max(began)));
        if let Some(w) = self.tries.waits.get(self.count - 1) {
            let wait = Duration::from_secs(*w);
            if now - silent.max(self.asked) + wait <= Duration::from_secs(self.tries.patience) {
                return Some(wait);
            }
        }
        // "In a row" is one after the other: what several workers wait for at
        // the same time is one failure, and none at all when another request
        // got an answer meanwhile.
        let probe = self.probe && s.rest == Rest::Trying;
        if probe || (s.rest == Rest::No && news.is_none_or(|t| self.first >= t)) {
            s.news = Some(now);
            s.fails += weight;
            if probe || s.fails >= self.health.limit {
                let [first, next] = self.health.rests;
                s.rest = Rest::Until(now + Duration::from_secs(if s.rested { next } else { first }));
                s.rested = true;
            }
        }
        self.probe = false;
        None
    }
}

impl Drop for Turn<'_> {
    /// Stopped before it knew: the next one may try the server.
    fn drop(&mut self) {
        if let (true, Ok(mut s)) = (self.probe, self.health.state.lock()) {
            if s.rest == Rest::Trying {
                s.rest = Rest::Until(self.asked);
            }
        }
    }
}

// ---- requests --------------------------------------------------------------------------

/// A picture.
const SMALL: Tries = Tries { waits: &[2, 4], patience: 30, time: 120 };
/// One from a server that failed just before.
const DOUBT: Tries = Tries { waits: &[2], patience: 10, time: 120 };
/// A list. The games can do without it, but all of them wait for it: a server
/// that says nothing gets one try, only a quick failure gets a second one.
const LIST: Tries = Tries { waits: &[2], patience: 5, time: 120 };
/// A whole database (it takes the time it takes); one that is not worth a long
/// wait (a newer one than the copy we have, or the last source's); and the
/// rest of either.
pub const BIG: Tries = Tries { waits: &[2, 4, 8, 16], patience: 40, time: u64::MAX };
pub const BIG_BRIEF: Tries = Tries { waits: &[2, 4], patience: 10, ..BIG };
const BIG_REST: Tries = Tries { patience: 300, ..BIG };

/// The time a server has for the first byte of a small file; and for the one
/// of a database, and for each further piece of an answer.
const FIRST_BYTE: Duration = Duration::from_secs(20);
const NEXT_BYTES: Duration = Duration::from_secs(60);

/// A server is left alone after so much trouble in a row. To wait for one
/// that says nothing is what takes long: that alone is enough. A busy server
/// or a connection that breaks off may be about the one file: another request
/// has to end like that too.
const LIMIT: u32 = 2;
const NOTHING: u32 = 2;
const NO_USE: u32 = 1;

/// What a try ended with, for the user, and how much it counts against the
/// server.
struct Trouble {
    why: String,
    weight: u32,
}

/// Why a try got nothing.
enum Fail {
    /// the next one may do better
    Again(Trouble),
    /// the same, and the server had begun to answer
    Cut(Trouble),
    /// the next one would not
    Final(NetError),
    /// nor would it, and the server may say the same to every request
    Denied(String),
}

impl From<Trouble> for Fail {
    fn from(t: Trouble) -> Fail {
        Fail::Again(t)
    }
}

/// (of the file a download goes to)
impl From<std::io::Error> for Fail {
    fn from(e: std::io::Error) -> Fail {
        Fail::Final(NetError::Refused(unsaved(&e)))
    }
}

fn unsaved(e: &std::io::Error) -> String {
    format!("it could not be saved on this computer: {e}")
}

/// The server of an address, by the name the user knows.
fn server(url: &str) -> String {
    let host = host(url);
    let of = |site: &str| host == site || host.ends_with(&format!(".{site}"));
    let known = [
        ("launchbox-app.com", "LaunchBox"),
        ("libretro.com", "libretro"),
        ("githubusercontent.com", "GitHub"),
        ("github.com", "GitHub"),
        ("thegamesdb.net", "TheGamesDB"),
    ];
    known.iter().find(|(site, _)| of(site)).map_or(host.clone(), |(_, name)| name.to_string())
}

fn host(url: &str) -> String {
    reqwest::Url::parse(url).ok().and_then(|u| u.host_str().map(str::to_string)).unwrap_or_default()
}

/// A connection's trouble in the user's words; the address and the details
/// go to the log.
fn trouble(e: reqwest::Error, url: &str) -> Trouble {
    let name = server(url);
    let (why, weight) = if e.is_timeout() {
        (format!("{name} did not answer in time"), NOTHING)
    } else if e.is_connect() {
        (format!("could not reach {name} (check the internet connection)"), NOTHING)
    } else {
        (format!("the connection to {name} broke off"), NO_USE)
    };
    eprintln!("{url}: {:?}", e.without_url());
    Trouble { why, weight }
}

/// The same once the answer had begun: the server is there.
fn cut(e: reqwest::Error, url: &str) -> Trouble {
    Trouble { weight: NO_USE, ..trouble(e, url) }
}

fn client(connect: Duration) -> reqwest::ClientBuilder {
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
    reqwest::Client::builder()
        .user_agent(concat!("X7-Game-Scraper/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(connect)
}

/// Whether one of these addresses answers within some seconds, with whatever
/// it says (not found, busy): then the internet is there. They are all asked
/// at the same time, once, a server that is left alone too; and over new
/// connections, for an old one may be dead since the Wi-Fi changed. A `stop`
/// ends it: true, that says nothing about the internet.
pub async fn reachable(urls: &[&str], stop: Option<&AtomicBool>) -> bool {
    let time = Duration::from_secs(5);
    let http = client(time).timeout(time).redirect(reqwest::redirect::Policy::none()).build();
    let Ok(http) = http else { return true };
    let net = Net { http, cancel: None, health: Mutex::default() };
    let mut asked = tokio::task::JoinSet::new();
    for &url in urls {
        let answer = net.ask(url).send();
        asked.spawn(async move { answer.await.is_ok() });
    }
    let answered = async {
        while let Some(answer) = asked.join_next().await {
            if answer.unwrap_or(false) {
                return true;
            }
        }
        false
    };
    tokio::select! {
        r = answered => r,
        _ = until_stopped(stop) => true,
    }
}

/// How far a download is ("57 / 106 MB"); of a packed one nobody knows the
/// whole size ("57 MB").
pub fn megabytes(done: u64, total: Option<u64>) -> String {
    match total {
        Some(t) => format!("{} / {} MB", done >> 20, t >> 20),
        None => format!("{} MB", done >> 20),
    }
}

/// Why a database that came can't be read, for the user.
pub fn unusable(whose: &str, e: &std::io::Error) -> String {
    match e.raw_os_error() {
        Some(_) => unsaved(e),
        None => format!("what {whose} sent is not its database"),
    }
}

/// What there is of a big download.
#[derive(Default)]
struct Got {
    /// the bytes in its .part file
    len: u64,
    /// The server's mark of the file they are a piece of (its date, else its
    /// ETag), to go on where the connection broke off. None: the next try
    /// starts over (no mark, or a packed answer, whose bytes count otherwise).
    mark: Option<String>,
    last_modified: Option<String>,
}

impl Net {
    /// A client whose requests end as soon as cancel is set.
    pub fn with_cancel(cancel: Arc<AtomicBool>) -> Result<Net, String> {
        let mut n = Net::new()?;
        n.cancel = Some(cancel);
        Ok(n)
    }

    pub fn new() -> Result<Net, String> {
        let http = client(Duration::from_secs(20))
            .read_timeout(NEXT_BYTES)
            .build()
            .map_err(|e| format!("network: {e}"))?;
        Ok(Net { http, cancel: None, health: Mutex::default() })
    }

    fn ask(&self, url: &str) -> reqwest::RequestBuilder {
        self.http.get(url)
    }

    /// The health of an address's server: left alone for a minute, then for
    /// ten each time.
    fn health(&self, url: &str) -> Arc<Health> {
        let mut all = self.health.lock().unwrap();
        all.entry(host(url)).or_insert_with(|| Arc::new(Health::new(LIMIT, [60, 600]))).clone()
    }

    /// Whether the address's server can be asked now.
    pub fn asks(&self, url: &str) -> Asks {
        self.health(url).asks(Instant::now())
    }

    /// See [Health::wake], of all servers.
    pub fn wake(&self) {
        self.health.lock().unwrap().values().for_each(|h| h.wake());
    }

    /// See [reachable].
    pub async fn reachable(&self, urls: &[&str]) -> bool {
        reachable(urls, self.cancel.as_deref()).await
    }

    /// A picture: Some(bytes), None when the server does not have it (404 /
    /// 410). Tried again on network trouble and busy servers (429, 5xx); a
    /// server that is down is left alone for a while (Down at once).
    pub async fn get(&self, url: &str) -> Result<Option<Vec<u8>>, NetError> {
        self.fetch(url, &SMALL, &DOUBT, true).await
    }

    /// A list or a DAT as text (UTF-8, lossy). It has fewer tries than
    /// [Net::get].
    pub async fn get_text(&self, url: &str) -> Result<Option<String>, NetError> {
        Ok(self.fetch(url, &LIST, &LIST, false).await?.map(|b| String::from_utf8_lossy(&b).into_owned()))
    }

    async fn fetch(&self, url: &str, tries: &'static Tries, doubt: &'static Tries, picture: bool) -> Result<Option<Vec<u8>>, NetError> {
        tokio::select! {
            r = self.fetch_inner(url, tries, doubt, picture) => r,
            _ = until_stopped(self.cancel.as_deref()) => Err(NetError::Stopped),
        }
    }

    async fn fetch_inner(&self, url: &str, tries: &'static Tries, doubt: &'static Tries, picture: bool) -> Result<Option<Vec<u8>>, NetError> {
        let health = self.health(url);
        let mut turn = health.turn(tries, doubt, Instant::now());
        turn.ready().await.map_err(NetError::Down)?;
        loop {
            let time = turn.begin(Instant::now()).map_err(NetError::Down)?;
            let r = self.once(url, time, picture).await;
            let now = Instant::now();
            match r {
                Ok(got) => {
                    turn.answered(now);
                    return Ok(got);
                }
                Err(Fail::Final(e)) => {
                    turn.answered(now);
                    return Err(e);
                }
                Err(Fail::Denied(why)) => {
                    return Err(if turn.denied(&why, now) { NetError::Down(why) } else { NetError::Denied(why) });
                }
                Err(Fail::Again(t) | Fail::Cut(t)) => match turn.failed(&t.why, t.weight, now) {
                    Some(wait) => tokio::time::sleep(wait).await,
                    None => return Err(NetError::Down(t.why)),
                },
            }
        }
    }

    /// One try at a small file (`picture`: it is no web page).
    async fn once(&self, url: &str, time: Duration, picture: bool) -> Result<Option<Vec<u8>>, Fail> {
        // a stalled connection ends by the client's read timeout, a stop at
        // once (fetch()); `time` bounds a slow trickle
        let r = self.answer(self.ask(url).timeout(time), url, FIRST_BYTE).await?;
        let status = r.status().as_u16();
        if matches!(status, 404 | 410) {
            return Ok(None);
        }
        if matches!(status, 401 | 403) {
            eprintln!("{url}: HTTP {status}");
            return Err(Fail::Denied(refused(url, status)));
        }
        let bytes = accepted(r, url)?.bytes().await.map_err(|e| Fail::Cut(cut(e, url)))?;
        if picture && is_page(&bytes) {
            eprintln!("{url}: a web page");
            return Err(Fail::Denied(format!("{} sent a web page instead of the picture. Try again later.", server(url))));
        }
        Ok(Some(bytes.to_vec()))
    }

    /// The beginning of the server's answer, unless it is busy.
    async fn answer(&self, req: reqwest::RequestBuilder, url: &str, within: Duration) -> Result<reqwest::Response, Trouble> {
        let r = match tokio::time::timeout(within, req.send()).await {
            Ok(r) => r.map_err(|e| trouble(e, url))?,
            Err(_) => {
                eprintln!("{url}: nothing came in time");
                return Err(Trouble { why: format!("{} did not answer in time", server(url)), weight: NOTHING });
            }
        };
        let status = r.status().as_u16();
        if status == 429 || status >= 500 {
            eprintln!("{url}: HTTP {status}");
            return Err(Trouble { why: format!("{} is busy right now ({status}). Try again later.", server(url)), weight: NO_USE });
        }
        Ok(r)
    }

    /// A big file (a database dump) to `dest`, through `dest` + ".part" so
    /// a stopped or failed download never leaves a cut file at `dest`.
    /// `if_modified_since`: the Last-Modified of the copy we have.
    /// `tries`: [BIG] or [BIG_BRIEF]; a connection that breaks off is taken up
    /// where it did.
    /// `progress(done, total)` is called as the bytes come; `cancel` ends
    /// it at once.
    pub async fn download_to(
        &self,
        url: &str,
        dest: &Path,
        if_modified_since: Option<&str>,
        tries: &'static Tries,
        progress: &(dyn Fn(u64, Option<u64>) + Send + Sync),
        cancel: &AtomicBool,
    ) -> Result<Fetched, NetError> {
        let part = dest.with_file_name(format!(
            "{}.part",
            dest.file_name().and_then(|n| n.to_str()).unwrap_or("download")
        ));
        let since = if_modified_since.map(str::trim).filter(|s| !s.is_empty());
        let r = tokio::select! {
            r = self.download(url, dest, &part, since, tries, progress) => r,
            _ = until_stopped(Some(cancel)) => Err(NetError::Stopped),
        };
        if r.is_err() {
            // (its file is closed by now: Windows removes no open one)
            let _ = tokio::fs::remove_file(&part).await;
        }
        r
    }

    async fn download(
        &self,
        url: &str,
        dest: &Path,
        part: &Path,
        since: Option<&str>,
        tries: &'static Tries,
        progress: &(dyn Fn(u64, Option<u64>) + Send + Sync),
    ) -> Result<Fetched, NetError> {
        let health = self.health(url);
        let mut turn = health.turn(tries, tries, Instant::now());
        let (mut got, mut most) = (Got::default(), 0);
        loop {
            turn.begin(Instant::now()).map_err(NetError::Down)?;
            let r = self.piece(url, part, since, &mut got, progress).await;
            let now = Instant::now();
            if !matches!(r, Err(Fail::Again(_))) {
                turn.answered(now);
            }
            let t = match r {
                Ok(Fetched::NotModified) => return Ok(Fetched::NotModified),
                Ok(done) => {
                    let _ = tokio::fs::remove_file(dest).await;
                    tokio::fs::rename(part, dest).await.map_err(|e| NetError::Refused(unsaved(&e)))?;
                    return Ok(done);
                }
                Err(Fail::Final(e)) => return Err(e),
                Err(Fail::Denied(why)) => return Err(NetError::Refused(why)),
                Err(Fail::Again(t) | Fail::Cut(t)) => t,
            };
            // it goes on from there: its tries count anew
            if got.mark.is_some() && got.len >= most + (1 << 20) {
                most = got.len;
                turn = health.turn(&BIG_REST, &BIG_REST, now);
                turn.begin(now).map_err(NetError::Down)?;
            }
            match turn.failed(&t.why, t.weight, now) {
                Some(wait) => tokio::time::sleep(wait).await,
                None => return Err(NetError::Down(t.why)),
            }
        }
    }

    /// One try at a big download: all of it, or the rest of what there is.
    async fn piece(
        &self,
        url: &str,
        part: &Path,
        since: Option<&str>,
        got: &mut Got,
        progress: &(dyn Fn(u64, Option<u64>) + Send + Sync),
    ) -> Result<Fetched, Fail> {
        let mut req = self.ask(url);
        let rest_of = got.mark.clone().filter(|_| got.len > 0);
        if let Some(mark) = &rest_of {
            // the rest of the same file (else all of the new one), and not
            // packed, as the first piece was not
            req = req
                .header(header::RANGE, format!("bytes={}-", got.len))
                .header(header::IF_RANGE, mark)
                .header(header::ACCEPT_ENCODING, "identity");
        } else if let Some(date) = since {
            req = req.header(header::IF_MODIFIED_SINCE, date);
        }
        let r = self.answer(req, url, NEXT_BYTES).await?;
        let status = r.status().as_u16();
        if status == 304 {
            return Ok(Fetched::NotModified);
        }
        let head = |name: header::HeaderName| r.headers().get(name).and_then(|v| v.to_str().ok()).map(str::to_string);
        let from = head(header::CONTENT_RANGE).and_then(|v| v.strip_prefix("bytes ")?.split('-').next()?.parse().ok());
        if rest_of.is_some() && (status == 416 || (status == 206 && from.is_some_and(|f: u64| f != got.len))) {
            // not the rest of what there is: all of it, the next time
            *got = Got::default();
            return Err(Trouble { why: format!("the connection to {} broke off", server(url)), weight: NO_USE }.into());
        }
        if rest_of.is_none() || status != 206 {
            let date = head(header::LAST_MODIFIED);
            let mark = date.clone().or_else(|| head(header::ETAG).filter(|t| !t.starts_with("W/")));
            *got = Got { len: 0, mark: mark.filter(|_| r.content_length().is_some()), last_modified: date };
        }
        let mut r = accepted(r, url)?;
        let total = r.content_length().map(|n| got.len + n);
        if let Some(d) = part.parent() {
            tokio::fs::create_dir_all(d).await?;
        }
        let mut f = tokio::fs::OpenOptions::new().create(true).truncate(false).write(true).open(part).await?;
        f.set_len(got.len).await?;
        f.seek(SeekFrom::Start(got.len)).await?;
        let broke = loop {
            match r.chunk().await {
                Ok(Some(chunk)) => {
                    f.write_all(&chunk).await?;
                    got.len += chunk.len() as u64;
                    progress(got.len, total);
                }
                Ok(None) => break None,
                Err(e) => break Some(cut(e, url)),
            }
        };
        // (what came is there for the next try)
        f.flush().await?;
        if let Some(t) = broke {
            return Err(Fail::Cut(t));
        }
        f.sync_all().await?;
        Ok(Fetched::Done { last_modified: got.last_modified.clone() })
    }
}

/// It is a web page: a login, a filter or a notice of the server's.
fn is_page(b: &[u8]) -> bool {
    let start = b.trim_ascii_start();
    [&b"<!doctype"[..], b"<html"].iter().any(|p| start.get(..p.len()).is_some_and(|s| s.eq_ignore_ascii_case(p)))
}

fn refused(url: &str, status: u16) -> String {
    format!("{} refused the request ({status})", server(url))
}

/// The answer, unless it is a no.
fn accepted(r: reqwest::Response, url: &str) -> Result<reqwest::Response, Fail> {
    let status = r.status().as_u16();
    if !(200..300).contains(&status) {
        eprintln!("{url}: HTTP {status}");
        return Err(Fail::Final(NetError::Refused(refused(url, status))));
    }
    Ok(r)
}

/// percent-encoding for one URL path segment (libretro thumbnail names
/// hold spaces, '&', '#', '\'' ...): everything but the unreserved
/// characters is encoded, as UTF-8 bytes
pub fn enc(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// the reverse of [enc] (and of a web server's listing links): %XX decoded
/// as UTF-8 bytes; '+' is kept as it is
pub fn dec(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() && b[i + 1].is_ascii_hexdigit() && b[i + 2].is_ascii_hexdigit() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::sync::atomic::AtomicUsize;

    /// Points in time, in seconds after a start.
    fn clock() -> impl Fn(f64) -> Instant {
        let start = Instant::now();
        move |s| start + Duration::from_secs_f64(s)
    }

    const SECS: fn(u64) -> Duration = Duration::from_secs;

    #[test]
    fn a_server_that_says_nothing() {
        let (at, h) = (clock(), Health::new(LIMIT, [60, 600]));
        // no answer within 20 seconds: one more try, then it is left alone
        let mut a = h.turn(&SMALL, &DOUBT, at(0.0));
        assert_eq!(a.begin(at(0.0)), Ok(SECS(120)));
        assert_eq!(a.failed("LaunchBox did not answer in time", NOTHING, at(20.0)), Some(SECS(2)));
        a.begin(at(22.0)).unwrap();
        assert!(!h.resting());
        assert_eq!(a.failed("LaunchBox did not answer in time", NOTHING, at(42.0)), None);
        assert!(h.resting());
        // for a minute every request ends at once, with the same words
        for s in [42.1, 60.0, 101.9] {
            let mut b = h.turn(&SMALL, &DOUBT, at(s));
            assert_eq!(b.begin(at(s)).unwrap_err(), "LaunchBox did not answer in time");
        }
        // then one request tries again, the others still end at once
        let mut c = h.turn(&SMALL, &DOUBT, at(103.0));
        c.begin(at(103.0)).unwrap();
        assert!(h.turn(&SMALL, &DOUBT, at(103.1)).begin(at(103.1)).is_err());
        assert!(h.resting());
        assert_eq!(c.failed("no", NOTHING, at(123.0)), None);
        // no answer: ten minutes
        assert!(h.turn(&SMALL, &DOUBT, at(722.0)).begin(at(722.0)).is_err());
        let mut d = h.turn(&SMALL, &DOUBT, at(724.0));
        d.begin(at(724.0)).unwrap();
        d.failed("no", NOTHING, at(744.0));
        // and so on, every ten minutes
        assert_eq!(h.asks(at(844.0)), Asks::Later(SECS(500)));
        assert!(h.turn(&SMALL, &DOUBT, at(1343.0)).begin(at(1343.0)).is_err());
        assert_eq!(h.asks(at(1345.0)), Asks::Now);
        let mut e = h.turn(&SMALL, &DOUBT, at(1345.0));
        e.begin(at(1345.0)).unwrap();
        assert!(matches!(h.asks(at(1346.0)), Asks::Later(_)));
        e.failed("no", NOTHING, at(1365.0));
        assert_eq!(h.asks(at(1365.0)), Asks::Later(SECS(600)));
        // it was the internet, and that is back
        h.wake();
        assert_eq!(h.asks(at(1366.0)), Asks::Now);
        assert_eq!(h.turn(&SMALL, &DOUBT, at(1366.0)).begin(at(1366.0)), Ok(SECS(120)));
    }

    #[test]
    fn a_server_that_is_back() {
        let (at, h) = (clock(), Health::new(LIMIT, [60, 600]));
        let fail = |s: f64| {
            let mut a = h.turn(&LIST, &LIST, at(s));
            a.begin(at(s)).unwrap();
            assert_eq!(a.failed("no", NOTHING, at(s + 20.0)), None);
            assert!(h.resting());
        };
        fail(0.0);
        let mut b = h.turn(&LIST, &LIST, at(81.0));
        b.begin(at(81.0)).unwrap();
        b.answered(at(82.0));
        assert!(!h.resting());
        // all forgotten: the next time it is a minute again
        fail(100.0);
        assert!(h.turn(&LIST, &LIST, at(179.0)).begin(at(179.0)).is_err());
        // the request that tries again is stopped: the next one may
        let mut c = h.turn(&LIST, &LIST, at(181.0));
        c.begin(at(181.0)).unwrap();
        assert!(h.turn(&LIST, &LIST, at(182.0)).begin(at(182.0)).is_err());
        drop(c);
        assert!(h.resting());
        h.turn(&LIST, &LIST, at(183.0)).begin(at(183.0)).unwrap();
    }

    #[test]
    fn a_busy_server() {
        let (at, h) = (clock(), Health::new(LIMIT, [60, 600]));
        // one picture that always gets a 500: three tries, and LaunchBox goes on
        let mut a = h.turn(&SMALL, &DOUBT, at(0.0));
        for (s, wait) in [(0.0, Some(2)), (2.0, Some(4)), (6.0, None)] {
            a.begin(at(s)).unwrap();
            assert_eq!(a.failed("busy", NO_USE, at(s + 0.1)), wait.map(SECS));
        }
        assert!(!h.resting());
        let mut b = h.turn(&SMALL, &DOUBT, at(7.0));
        b.begin(at(7.0)).unwrap();
        b.answered(at(7.2));
        // every picture gets one: the second request has one short retry
        for (s, waits) in [(10.0, vec![2, 4]), (17.0, vec![2])] {
            assert!(!h.resting());
            let mut c = h.turn(&SMALL, &DOUBT, at(s));
            let mut now = s;
            for w in waits {
                c.begin(at(now)).unwrap();
                assert_eq!(c.failed("busy", NO_USE, at(now)), Some(SECS(w)));
                now += w as f64;
            }
            c.begin(at(now)).unwrap();
            assert_eq!(c.failed("busy", NO_USE, at(now)), None);
        }
        assert!(h.resting());
    }

    #[test]
    fn a_server_that_says_no() {
        let (at, h) = (clock(), Health::new(LIMIT, [60, 600]));
        let ask = |s: f64| {
            let mut t = h.turn(&SMALL, &DOUBT, at(s));
            t.begin(at(s)).map(|_| t)
        };
        let no = |s: f64| ask(s).unwrap().denied("LaunchBox refused the request (403)", at(s));
        // some of its files only: every other answer makes it well again
        assert!((0..4).all(|i| !no(i as f64)));
        ask(4.0).unwrap().answered(at(4.0));
        assert!((5..9).all(|i| !no(i as f64)) && !h.resting());
        // all of them: it is left alone, a minute and then ten each time
        assert!(no(9.0));
        assert_eq!(h.asks(at(9.0)), Asks::Later(SECS(60)));
        assert_eq!(ask(10.0).err().unwrap(), "LaunchBox refused the request (403)");
        assert!(no(70.0));
        assert_eq!(h.asks(at(70.0)), Asks::Later(SECS(600)));
        // until it gives one
        ask(671.0).unwrap().answered(at(671.0));
        assert!(!h.resting() && !no(672.0));
        // busy to the last try each time: the same, and the tries in between
        // are no answers that count
        let h = Health::new(3, [180, 600]);
        for i in 0..5 {
            assert!(!h.resting());
            let (mut t, mut s) = (h.turn(&SMALL, &DOUBT, at(i as f64 * 10.0)), i as f64 * 10.0);
            t.begin(at(s)).unwrap();
            while let Some(wait) = t.again(at(s)) {
                s += wait.as_secs_f64();
                t.begin(at(s)).unwrap();
            }
            assert_eq!(t.denied("busy", at(s)), i == 4);
        }
        assert!(h.resting());
    }

    #[test]
    fn a_database_that_does_not_come() {
        let at = clock();
        // half a minute of tries for one that matters, a few seconds for others
        for (tries, waits) in [(&BIG, &[2, 4, 8, 16][..]), (&BIG_BRIEF, &[2, 4])] {
            let h = Health::new(LIMIT, [60, 600]);
            let (mut a, mut now) = (h.turn(tries, tries, at(0.0)), 0.0);
            for w in waits {
                a.begin(at(now)).unwrap();
                now += 0.8;
                assert_eq!(a.failed("busy", NO_USE, at(now)), Some(SECS(*w)));
                now += *w as f64;
            }
            a.begin(at(now)).unwrap();
            assert_eq!(a.failed("busy", NO_USE, at(now + 0.8)), None);
        }
    }

    #[test]
    fn several_workers() {
        let (at, h) = (clock(), Health::new(3, [180, 600]));
        // four requests at once, all without an answer: one failure
        let mut four: Vec<Turn> = (0..4).map(|i| h.turn(&LIST, &LIST, at(i as f64 / 10.0))).collect();
        for (i, t) in four.iter_mut().enumerate() {
            t.begin(at(i as f64 / 10.0)).unwrap();
        }
        for (i, t) in four.iter_mut().enumerate() {
            assert_eq!(t.failed("no", 1, at(20.0 + i as f64 / 10.0)), None);
        }
        assert_eq!(h.state.lock().unwrap().fails, 1);
        // a failure while another request got its answer is none
        let (mut a, mut b) = (h.turn(&LIST, &LIST, at(21.0)), h.turn(&LIST, &LIST, at(21.0)));
        a.begin(at(21.0)).unwrap();
        b.begin(at(21.0)).unwrap();
        b.answered(at(30.0));
        assert_eq!(a.failed("no", 1, at(41.0)), None);
        assert_eq!(h.state.lock().unwrap().fails, 0);
    }

    #[tokio::test]
    async fn all_at_once_after_a_rest() {
        const ONE: Tries = Tries { waits: &[], patience: 5, time: 5 };
        // (its rest is over at once)
        let h = Health::new(1, [0, 600]);
        let fail = |mut t: Turn| t.failed("no", 1, Instant::now());
        for back in [true, false] {
            let mut a = h.turn(&ONE, &ONE, Instant::now());
            a.begin(Instant::now()).unwrap();
            assert_eq!(fail(a), None);
            assert!(h.resting());
            // one tries, the other two wait for what it finds out
            let mut one = h.turn(&ONE, &ONE, Instant::now());
            assert_eq!(one.ready().await, Ok(()));
            let other = || async {
                let mut t = h.turn(&ONE, &ONE, Instant::now());
                let r = t.ready().await;
                (r.is_ok(), t.probe)
            };
            let answer = async {
                tokio::time::sleep(Duration::from_millis(250)).await;
                one.begin(Instant::now()).unwrap();
                if back {
                    one.answered(Instant::now());
                } else {
                    assert_eq!(fail(one), None);
                }
            };
            let (b, c, ()) = tokio::join!(other(), other(), answer);
            assert_eq!((b, c), ((back, false), (back, false)));
        }
    }

    #[test]
    fn waiting_behind_others() {
        let (at, h) = (clock(), Health::new(3, [180, 600]));
        // two requests and one lane: the first one waited 90 seconds for
        // nothing, so the second one has waited for nothing too
        let (mut a, mut b) = (h.turn(&SMALL, &DOUBT, at(0.0)), h.turn(&SMALL, &DOUBT, at(1.0)));
        a.begin(at(0.0)).unwrap();
        assert_eq!(a.failed("no answer", 1, at(90.0)), None);
        assert_eq!(b.begin(at(90.0)).unwrap_err(), "no answer");
        // but a slow server is no silent one
        let mut c = h.turn(&SMALL, &DOUBT, at(91.0));
        c.begin(at(91.0)).unwrap();
        let mut d = h.turn(&SMALL, &DOUBT, at(91.0));
        c.answered(at(150.0));
        d.begin(at(150.0)).unwrap();
        // and its first failure gets all of its tries
        assert_eq!(d.failed("busy", 1, at(151.0)), Some(SECS(2)));
    }

    /// A server on this computer. `answer` gets a request's head and its
    /// number, and gives what to send and whether the connection stays open
    /// after it, without another word.
    fn serve(answer: impl Fn(&str, usize) -> (Vec<u8>, bool) + Send + Sync + 'static) -> String {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        let served = Arc::new((answer, AtomicUsize::new(0)));
        std::thread::spawn(move || {
            for mut c in l.incoming().flatten() {
                let served = served.clone();
                std::thread::spawn(move || {
                    let (mut head, mut b) = (Vec::new(), [0u8; 1]);
                    while !head.ends_with(b"\r\n\r\n") {
                        if c.read(&mut b).unwrap_or(0) == 0 {
                            return;
                        }
                        head.push(b[0]);
                    }
                    let (bytes, hang) = (served.0)(&String::from_utf8_lossy(&head), served.1.fetch_add(1, Ordering::SeqCst));
                    let _ = c.write_all(&bytes);
                    if hang {
                        std::thread::sleep(Duration::from_secs(60));
                    }
                });
            }
        });
        base
    }

    fn reply(status: &str, head: &str, len: usize, body: &[u8]) -> Vec<u8> {
        let mut out = format!("HTTP/1.1 {status}\r\n{head}Content-Length: {len}\r\nConnection: close\r\n\r\n").into_bytes();
        out.extend_from_slice(body);
        out
    }

    fn folder(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("x7net-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// 3 MB that differ everywhere
    fn dump(seed: u32) -> Vec<u8> {
        (0..3u32 << 18).flat_map(|i| (i.wrapping_mul(2_654_435_761) ^ seed).to_le_bytes()).collect()
    }

    #[tokio::test]
    async fn a_download_that_breaks_off() {
        const DATE: &str = "Sun, 20 Dec 2026 00:00:00 GMT";
        let dir = folder("resume");
        let (asked, heard) = (Arc::new(Mutex::new(Vec::new())), Mutex::new(Vec::new()));
        let log = asked.clone();
        let base = serve(move |head, n| {
            let line = |k: &str| head.lines().find_map(|l| l.to_lowercase().strip_prefix(k).map(|v| v.trim().to_string()));
            log.lock().unwrap().push((line("range:"), line("if-range:")));
            let (all, date) = (dump(1), format!("Last-Modified: {DATE}\r\n"));
            let half = 3 << 19;
            (match n {
                0 => reply("200 OK", &date, all.len(), &all[..half]),
                _ => reply("206 Partial Content", &format!("{date}Content-Range: bytes {half}-{}/{}\r\n", all.len() - 1, all.len()), half, &all[half..]),
            }, false)
        });
        let net = Net::new().unwrap();
        let dest = dir.join("Metadata.zip");
        let r = net.download_to(&format!("{base}/Metadata.zip"), &dest, None, &BIG, &|n, of| heard.lock().unwrap().push((n, of)), &AtomicBool::new(false)).await;
        assert_eq!(r, Ok(Fetched::Done { last_modified: Some(DATE.into()) }));
        assert!(std::fs::read(&dest).unwrap() == dump(1));
        assert!(!dir.join("Metadata.zip.part").exists());
        // the second request was for the rest of the same file
        let asked = asked.lock().unwrap();
        assert_eq!(asked.len(), 2);
        assert_eq!(asked[1], (Some("bytes=1572864-".into()), Some(DATE.to_lowercase())));
        // and the count goes on, of the whole
        let heard = heard.lock().unwrap();
        assert!(heard.windows(2).all(|w| w[0].0 < w[1].0) && heard.iter().all(|h| h.1 == Some(3 << 20)));
        assert_eq!(heard.last().unwrap().0, 3 << 20);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_download_that_changed_meanwhile() {
        let dir = folder("changed");
        // a new dump came out between the two requests: all of it, not half
        // of each
        let base = serve(|_, n| {
            let all = dump(n as u32);
            let half = all.len() / 2;
            (reply("200 OK", &format!("Last-Modified: {n}\r\n"), all.len(), if n == 0 { &all[..half] } else { &all }), false)
        });
        let net = Net::new().unwrap();
        let dest = dir.join("dump.json");
        std::fs::write(&dest, "the old one").unwrap();
        let r = net.download_to(&format!("{base}/dump.json"), &dest, None, &BIG, &|_, _| {}, &AtomicBool::new(false)).await;
        assert_eq!(r, Ok(Fetched::Done { last_modified: Some("1".into()) }));
        assert!(std::fs::read(&dest).unwrap() == dump(1));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_download_that_is_refused_or_stopped() {
        let dir = folder("stopped");
        let count = Arc::new(AtomicUsize::new(0));
        let seen = count.clone();
        let base = serve(move |head, _| {
            seen.fetch_add(1, Ordering::SeqCst);
            match head {
                h if h.contains("/no") => (reply("403 Forbidden", "", 0, b""), false),
                h if h.to_lowercase().contains("if-modified-since: yesterday") => (reply("304 Not Modified", "", 0, b""), false),
                _ => (reply("200 OK", "Last-Modified: today\r\n", 3 << 20, &dump(1)[..1 << 20]), true),
            }
        });
        let net = Net::new().unwrap();
        let dest = dir.join("Metadata.zip");
        std::fs::write(&dest, "the old one").unwrap();
        let go = AtomicBool::new(false);
        // no use to try again
        let r = net.download_to(&format!("{base}/no"), &dest, None, &BIG, &|_, _| {}, &go).await;
        assert_eq!(r, Err(NetError::Refused("127.0.0.1 refused the request (403)".into())));
        assert_eq!(count.load(Ordering::SeqCst), 1);
        // the copy we have is the newest
        let r = net.download_to(&format!("{base}/x"), &dest, Some(" yesterday\n"), &BIG_BRIEF, &|_, _| {}, &go).await;
        assert_eq!(r, Ok(Fetched::NotModified));
        // stopped while nothing comes any more: at once, and nothing is left
        let t = Instant::now();
        let r = net.download_to(&format!("{base}/x"), &dest, None, &BIG, &|n, _| go.store(n == 1 << 20, Ordering::SeqCst), &go).await;
        assert_eq!(r, Err(NetError::Stopped));
        assert!(t.elapsed() < Duration::from_secs(2), "{:?}", t.elapsed());
        assert!(!dir.join("Metadata.zip.part").exists());
        assert_eq!(std::fs::read(&dest).unwrap(), b"the old one");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn small_files() {
        let base = serve(|head, n| {
            (match head.split(' ').nth(1).unwrap() {
                "/later" if n == 0 => reply("503 Service Unavailable", "", 0, b""),
                "/later" => reply("200 OK", "", 4, b"here"),
                "/no" => reply("451 No", "", 2, b"no"),
                "/forbidden" => reply("403 Forbidden", "", 0, b""),
                "/page" => reply("200 OK", "", 25, b"\n<!DOCTYPE HTML><html></h"),
                _ => reply("404 Not Found", "", 0, b""),
            }, false)
        });
        let net = Net::new().unwrap();
        assert_eq!(net.get(&format!("{base}/later")).await, Ok(Some(b"here".to_vec())));
        assert_eq!(net.get(&format!("{base}/none")).await, Ok(None));
        assert_eq!(net.get(&format!("{base}/no")).await, Err(NetError::Refused("127.0.0.1 refused the request (451)".into())));
        // a page is what a list may be, but no picture
        let page = format!("{base}/page");
        assert!(net.get_text(&page).await.unwrap().unwrap().contains("<html>"));
        assert!(matches!(net.get(&page).await, Err(NetError::Denied(m)) if m.contains("a web page instead")));
        assert_eq!(net.asks(&base), Asks::Now);
        // it gives nothing any more: that is no answer
        let no = format!("{base}/forbidden");
        for _ in 0..3 {
            assert_eq!(net.get(&no).await, Err(NetError::Denied("127.0.0.1 refused the request (403)".into())));
        }
        assert_eq!(net.get(&no).await, Err(NetError::Down("127.0.0.1 refused the request (403)".into())));
        assert!(matches!(net.asks(&base), Asks::Later(_)));
    }

    #[tokio::test]
    async fn is_the_internet_there() {
        // nobody listens
        let closed = {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            format!("http://{}/", l.local_addr().unwrap())
        };
        assert!(!reachable(&[], None).await);
        assert!(!reachable(&[&closed, &closed], None).await);
        // "busy" and "not found" are answers, also when another server says nothing
        let busy = serve(|_, _| (reply("503 Service Unavailable", "", 0, b""), false));
        let silent = serve(|_, _| (Vec::new(), true));
        let t = Instant::now();
        assert!(reachable(&[&silent, &closed, &busy], None).await);
        assert!(t.elapsed() < Duration::from_secs(4));
        // stopped meanwhile
        let net = Net::with_cancel(Arc::new(AtomicBool::new(true))).unwrap();
        assert!(net.reachable(&[&silent]).await);
        assert_eq!(net.get(&silent).await, Err(NetError::Stopped));
    }

    #[test]
    fn names_of_servers() {
        assert_eq!(server("https://images.launchbox-app.com/331d39cf.png"), "LaunchBox");
        assert_eq!(server("https://gamesdb.launchbox-app.com/Metadata.zip"), "LaunchBox");
        assert_eq!(server("https://raw.githubusercontent.com/libretro/x.dat"), "GitHub");
        assert_eq!(server("https://api.github.com/repos/x"), "GitHub");
        assert_eq!(server("https://thumbnails.libretro.com/x/"), "libretro");
        assert_eq!(server("https://cdn.thegamesdb.net/json/x.json"), "TheGamesDB");
        assert_eq!(server("https://notlibretro.com/"), "notlibretro.com");
        assert_eq!(megabytes(57 << 20, Some(106 << 20)), "57 / 106 MB");
        assert_eq!(megabytes(57 << 20, None), "57 MB");
    }

    #[test]
    fn encodes_segments() {
        assert_eq!(enc("Legend of Zelda, The - A Link to the Past (USA)"), "Legend%20of%20Zelda%2C%20The%20-%20A%20Link%20to%20the%20Past%20%28USA%29");
        assert_eq!(enc("Pokémon"), "Pok%C3%A9mon");
        assert_eq!(dec(&enc("Pokémon & Co #1")), "Pokémon & Co #1");
        assert_eq!(dec("100%"), "100%");
        assert_eq!(dec("a+b%2"), "a+b%2");
    }
}
