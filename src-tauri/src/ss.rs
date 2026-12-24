// SPDX-License-Identifier: GPL-3.0-or-later
//! The ScreenScraper.fr API v2 client: user info, a game by checksums or
//! by id, the name search, and media downloads; with the request pacing,
//! the retries and the error codes the API documents.
//!
//! Request URLs carry the developer and user passwords, so no URL is ever
//! put into an error message or a log.

use std::future::Future;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::Value;
use tokio::sync::Semaphore;

use crate::freeart::net::{self, until_stopped, Asks, Health, Tries};
use crate::hash::RomInfo;

const API: &str = "https://api.screenscraper.fr/api2/";

/// A request to the API: ScreenScraper can take a minute to answer.
const CALL: Tries = Tries { waits: &[3, 6, 12], patience: 30, time: 90 };
/// A picture.
const PICTURE: Tries = Tries { waits: &[3, 6], patience: 30, time: 90 };
/// Either of them after a failure: one retry, and only after a quick one. (A
/// slow server needs its time all the same.)
const DOUBT: Tries = Tries { waits: &[3], patience: 10, time: 60 };
/// The account, while somebody waits for it at the window.
const QUICK: Tries = Tries { waits: &[3], patience: 10, time: QUICK_TIME };
const QUICK_TIME: u64 = 20;

mod devkey {
    include!(concat!(env!("OUT_DIR"), "/devkey.rs"));
}

#[derive(Clone)]
pub struct DevKey {
    pub id: String,
    pub password: String,
    pub softname: String,
}

fn unmask(v: &[u8]) -> String {
    let b: Vec<u8> = v
        .iter()
        .enumerate()
        .map(|(i, b)| b ^ devkey::KEY[i % devkey::KEY.len()])
        .collect();
    String::from_utf8_lossy(&b).into_owned()
}

impl DevKey {
    /// The developer credentials this build was made with, if any.
    pub fn from_build() -> Option<DevKey> {
        let id = unmask(devkey::DEVID);
        let password = unmask(devkey::DEVPASSWORD);
        if id.is_empty() || password.is_empty() {
            return None;
        }
        Some(DevKey { id, password, softname: unmask(devkey::SOFTNAME) })
    }
}

#[derive(Debug, Clone)]
pub enum SsError {
    /// the game is not in ScreenScraper's database
    NotFound,
    /// nothing more can be scraped now: stop the whole job
    Fatal(String),
    /// ScreenScraper can't be reached, does not answer in time or has a
    /// fault (5xx): it was not really asked
    Down(String),
    /// this game failed; the next one may work
    Other(String),
}

impl std::fmt::Display for SsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SsError::NotFound => write!(f, "not found on ScreenScraper"),
            SsError::Fatal(m) | SsError::Down(m) | SsError::Other(m) => write!(f, "{m}"),
        }
    }
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct UserInfo {
    pub id: String,
    pub level: u32,
    pub max_threads: u32,
    pub requests_today: u64,
    pub max_requests_per_day: u64,
    pub max_requests_per_min: u64,
}

pub struct Client {
    http: reqwest::Client,
    dev: DevKey,
    user: Option<(String, String)>,
    next_slot: Mutex<Instant>,
    interval: Mutex<Duration>,
    /// the requests the account may have under way at the same time (its
    /// threads); there may be more workers than that
    lanes: Mutex<Arc<Semaphore>>,
    /// how the API answers, and the server of the pictures: either may be
    /// down while the other one is not
    api: Health,
    pictures: Health,
    /// the scrape's stop: a request in flight is dropped when it is set
    stop: Option<Arc<AtomicBool>>,
}

/// What a try got.
enum Said<T> {
    /// what was asked for, or why there is none
    Answer(Result<T, SsError>),
    /// an answer that may be a better one later (the thread limit)
    Later(String),
    /// one that can't be read: once more, a third one would be no better
    Damaged,
    /// no connection, no answer in time, or a fault of the server (5xx)
    Nothing(String),
}

/// the numbers of the API come as strings or numbers
fn num(v: &Value) -> u64 {
    match v {
        Value::Number(n) => n.as_u64().unwrap_or(0),
        Value::String(s) => s.trim().parse().unwrap_or(0),
        _ => 0,
    }
}

pub fn text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Object(o) => o.get("text").map(text).unwrap_or_default(),
        _ => String::new(),
    }
}

/// one pass of HTML entity decoding: &quot; &amp; &#039; &#x27; ...
fn decode_once(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let end = rest[1..].find(';').map(|e| e + 1).filter(|&e| e <= 10);
        let decoded = end.and_then(|e| {
            let name = &rest[1..e];
            let c = match name {
                "quot" => Some('"'),
                "amp" => Some('&'),
                "apos" => Some('\''),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "nbsp" => Some(' '),
                _ => {
                    let n = if let Some(h) = name.strip_prefix("#x").or(name.strip_prefix("#X")) {
                        u32::from_str_radix(h, 16).ok()
                    } else {
                        name.strip_prefix('#').and_then(|d| d.parse().ok())
                    };
                    n.and_then(char::from_u32)
                }
            };
            c.map(|c| (c, e + 1))
        });
        match decoded {
            Some((c, len)) => {
                out.push(c);
                rest = &rest[len..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// The text of a name or description as people read it: ScreenScraper
/// sends some with HTML entities (now and then twice over, "&amp;quot;"),
/// and with Windows line ends.
pub fn clean(s: &str) -> String {
    let mut t = decode_once(s);
    if t.contains('&') && t != s {
        t = decode_once(&t);
    }
    t.replace("\r\n", "\n").replace('\r', "\n").trim().to_string()
}

/// ScreenScraper's JSON sometimes has trailing commas: drop every comma
/// that only whitespace separates from a closing bracket (outside strings)
fn strip_trailing_commas(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut in_str = false;
    let mut esc = false;
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if in_str {
            out.push(c);
            if esc {
                esc = false;
            } else if c == b'\\' {
                esc = true;
            } else if c == b'"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        if c == b'"' {
            in_str = true;
        } else if c == b',' {
            let mut j = i + 1;
            while j < b.len() && b[j].is_ascii_whitespace() {
                j += 1;
            }
            if j < b.len() && (b[j] == b'}' || b[j] == b']') {
                i += 1;
                continue;
            }
        }
        out.push(c);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| s.to_string())
}

/// Raw control characters are not allowed in JSON, but now and then a
/// description has some: line ends and tabs are written as they should be,
/// the others become spaces.
fn escape_controls(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 16);
    let (mut in_str, mut esc) = (false, false);
    for c in s.chars() {
        match c {
            '\n' if in_str => out.push_str("\\n"),
            '\t' if in_str => out.push_str("\\t"),
            '\r' if in_str => out.push_str("\\r"),
            '\n' | '\r' | '\t' => out.push(c),
            c if (c as u32) < 0x20 => out.push(' '),
            _ => out.push(c),
        }
        if in_str {
            if esc {
                esc = false;
            } else if c == '\\' {
                esc = true;
            } else if c == '"' {
                in_str = false;
            }
        } else {
            in_str = c == '"';
        }
    }
    out
}

/// The API's own answers have this key: damaged or not, their words are not
/// an error text ("quota" is in the name of a field, "not found" may be in a
/// description).
const ANSWER: &str = "\"response\"";
/// ... and never something to show: their head repeats the request's address,
/// with the passwords.
const DAMAGED: &str = "ScreenScraper sent a damaged answer. Try again later.";

/// An answer of the API. One that is a little damaged is repaired: there is
/// something in front of it (a warning of the server's) or after it, or it has
/// raw control characters.
fn read_json(body: &str) -> Option<Value> {
    if let Ok(v) = serde_json::from_str(&strip_trailing_commas(body)) {
        return Some(v);
    }
    if !body.contains(ANSWER) {
        return None;
    }
    // (the text in front may have a bracket too)
    body.match_indices('{').take(5).find_map(|(from, _)| {
        let text = strip_trailing_commas(&escape_controls(&body[from..]));
        let v: Value = serde_json::Deserializer::from_str(&text).into_iter().next()?.ok()?;
        v["response"].is_object().then_some(v)
    })
}

/// The beginning of an answer, where an error text says what it is.
fn beginning(body: &str) -> String {
    body.chars().take(300).collect()
}

/// what a non-JSON answer means (the API answers some errors in text)
fn classify_text(status: u16, body: &str) -> SsError {
    let body = beginning(body);
    let mut low = body.to_lowercase();
    // the words of a whole web page mean nothing, only its status does
    if ["<!doctype", "<html"].iter().any(|p| low.trim_start().starts_with(p)) {
        low.clear();
    }
    if status == 404 || low.contains("non trouv") || low.contains("not found") {
        return SsError::NotFound;
    }
    if status == 401 || low.contains("non membres") || low.contains("non-registered") {
        return SsError::Fatal(
            "ScreenScraper is only open to its members right now (the servers are busy). Sign in with your free ScreenScraper account in Settings, or try again later.".into(),
        );
    }
    if status == 403 || low.contains("erreur de login") || low.contains("identifiants") {
        if low.contains("veloppeur") || low.contains("developer") {
            return SsError::Fatal(
                "ScreenScraper refused this build's developer key. Get the newest X7 Game Scraper.".into(),
            );
        }
        return SsError::Fatal(
            "ScreenScraper refused the sign-in. Check your user name and password in Settings.".into(),
        );
    }
    if status == 423 || low.contains("totalement ferm") || low.contains("fully closed") {
        return SsError::Fatal("ScreenScraper's API is closed at the moment. Try again later.".into());
    }
    if status == 426 || low.contains("blacklist") {
        return SsError::Fatal(
            "ScreenScraper no longer accepts this version of X7 Game Scraper. Get the newest one.".into(),
        );
    }
    if status == 430 || low.contains("quota") {
        return SsError::Fatal(
            "Your ScreenScraper quota for today is used up. Try again tomorrow (or sign in: members get a bigger quota).".into(),
        );
    }
    if status == 431 {
        return SsError::Fatal(
            "ScreenScraper stopped answering for today: too many games it did not recognise. Try again tomorrow.".into(),
        );
    }
    // it does not take the file's name or a checksum (it says the same the
    // next time)
    if status == 400 {
        return SsError::NotFound;
    }
    let first = body.trim_start().lines().next().unwrap_or("").chars().take(120).collect::<String>();
    SsError::Other(match first.chars().next() {
        None => format!("ScreenScraper answered {status} with nothing"),
        Some('<') => format!("ScreenScraper sent a web page instead of an answer ({status}). Try again later."),
        Some('{') => DAMAGED.into(),
        _ if low.contains("password=") => DAMAGED.into(),
        _ => format!("ScreenScraper: {}", first.trim()),
    })
}

/// The same for a picture. The API took the account a moment ago: a 403 that
/// says nothing about it is about the picture.
fn no_picture(status: u16, body: &str) -> SsError {
    let words = |status| classify_text(status, body);
    if status == 403 && !matches!(words(200), SsError::Fatal(_)) {
        return SsError::Other("ScreenScraper refused the picture (403)".into());
    }
    words(status)
}

fn net_err(e: reqwest::Error) -> String {
    let e = e.without_url();
    if e.is_timeout() {
        "ScreenScraper did not answer in time".into()
    } else if e.is_connect() {
        "could not reach ScreenScraper (check the internet connection)".into()
    } else {
        "the connection to ScreenScraper broke off".into()
    }
}

impl Client {
    pub fn new(dev: DevKey, user: Option<(String, String)>) -> Result<Client, String> {
        // ring builds everywhere without a C toolchain. rustls marks it
        // deprecated for its lack of post-quantum key exchange, which
        // matters not for game metadata.
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
        let http = reqwest::Client::builder()
            .user_agent(dev.softname.clone())
            // (an address has the passwords: no other server may hear of it)
            .referer(false)
            .connect_timeout(Duration::from_secs(20))
            .timeout(Duration::from_secs(90))
            .build()
            .map_err(|e| format!("network: {e}"))?;
        let user = user.filter(|(u, p)| !u.trim().is_empty() && !p.is_empty());
        Ok(Client {
            http,
            dev,
            user,
            next_slot: Mutex::new(Instant::now()),
            interval: Mutex::new(Duration::from_millis(1200)),
            lanes: Mutex::new(Arc::new(Semaphore::new(1))),
            // left alone after three failures in a row: for three minutes
            // (the pictures for one), then for ten each time
            api: Health::new(3, [180, 600]),
            pictures: Health::new(3, [60, 600]),
            stop: None,
        })
    }

    /// The requests end as soon as `stop` is set: ScreenScraper can take a
    /// minute to answer, with the retries more.
    pub fn stop_with(&mut self, stop: Arc<AtomicBool>) {
        self.stop = Some(stop);
    }

    /// Whether ScreenScraper's server answers, with whatever it says. It is
    /// really asked, also while it is paused.
    pub async fn reachable(&self) -> bool {
        net::reachable(&[API], self.stop.as_deref()).await
    }

    /// ScreenScraper, or its server with the pictures, did not answer several
    /// times in a row: it is left alone for some minutes, and every request
    /// ends at once with [SsError::Down]. After that one request tries it
    /// again; this stays true until it answers.
    pub fn paused(&self) -> bool {
        self.api.resting() || self.pictures.resting()
    }

    /// Whether it can be asked about a game and its pictures now.
    pub fn asks(&self) -> Asks {
        let now = Instant::now();
        self.api.asks(now).max(self.pictures.asks(now))
    }

    /// See [Health::wake].
    pub fn wake(&self) {
        self.api.wake();
        self.pictures.wake();
    }

    /// A user is signed in: ssuserInfos needs one (without, ScreenScraper
    /// answers with a login error).
    pub fn signed_in(&self) -> bool {
        self.user.is_some()
    }

    /// pace the API calls: at most one per interval, across all workers, and
    /// `threads` requests at the same time
    pub fn set_rate(&self, per_minute: u64, threads: u32) {
        *self.lanes.lock().unwrap() = Arc::new(Semaphore::new(threads.max(1) as usize));
        let base = if per_minute > 0 {
            Duration::from_millis(60_000 / per_minute.max(1))
        } else {
            Duration::from_millis(1200 / threads.max(1) as u64)
        };
        *self.interval.lock().unwrap() = base.max(Duration::from_millis(100));
    }

    async fn pace(&self) {
        let wait = {
            let mut slot = self.next_slot.lock().unwrap();
            let now = Instant::now();
            let at = (*slot).max(now);
            *slot = at + *self.interval.lock().unwrap();
            at - now
        };
        if !wait.is_zero() {
            tokio::time::sleep(wait).await;
        }
    }

    fn base_params(&self) -> Vec<(&'static str, String)> {
        let mut p = vec![
            ("devid", self.dev.id.clone()),
            ("devpassword", self.dev.password.clone()),
            ("softname", self.dev.softname.clone()),
            ("output", "json".to_string()),
        ];
        if let Some((u, pw)) = &self.user {
            p.push(("ssid", u.clone()));
            p.push(("sspassword", pw.clone()));
        }
        p
    }

    /// One request with its tries: `once` is one of them. Each takes one of
    /// the lanes, the waits in between do not.
    async fn ask<T, F>(&self, health: &Health, tries: &'static Tries, paced: bool, once: impl Fn(Duration) -> F) -> Result<T, SsError>
    where
        F: Future<Output = Said<T>>,
    {
        let mut turn = health.turn(tries, &DOUBT, Instant::now());
        let mut damaged = 0;
        loop {
            turn.ready().await.map_err(SsError::Down)?;
            if paced {
                self.pace().await;
            }
            let lanes = self.lanes.lock().unwrap().clone();
            let lane = lanes.acquire_owned().await;
            let time = turn.begin(Instant::now()).map_err(SsError::Down)?;
            let said = once(time).await;
            drop(lane);
            let now = Instant::now();
            let (wait, why, answered) = match said {
                Said::Answer(Err(SsError::Other(why))) => (None, why, true),
                Said::Answer(r) => {
                    turn.answered(now);
                    return r;
                }
                Said::Later(why) => (turn.again(now), why, true),
                Said::Damaged => {
                    damaged += 1;
                    (turn.again(now).filter(|_| damaged < 2), DAMAGED.into(), true)
                }
                Said::Nothing(why) => (turn.failed(&why, 1, now), why, false),
            };
            match wait {
                Some(wait) => tokio::time::sleep(wait).await,
                // answers that are no use, one after the other: as good as
                // none
                None if answered && !turn.denied(&why, now) => return Err(SsError::Other(why)),
                None => return Err(SsError::Down(why)),
            }
        }
    }

    /// one API call: the parsed JSON, retried on busy servers and network
    /// trouble
    async fn call(&self, endpoint: &str, extra: Vec<(&'static str, String)>) -> Result<Value, SsError> {
        self.call_with(&CALL, endpoint, extra).await
    }

    async fn call_with(&self, tries: &'static Tries, endpoint: &str, extra: Vec<(&'static str, String)>) -> Result<Value, SsError> {
        let mut params = self.base_params();
        params.extend(extra);
        tokio::select! {
            r = self.ask(&self.api, tries, true, |time| self.call_once(endpoint, &params, time)) => r,
            _ = until_stopped(self.stop.as_deref()) => Err(SsError::Other("stopped".into())),
        }
    }

    async fn call_once(&self, endpoint: &str, params: &[(&'static str, String)], time: Duration) -> Said<Value> {
        let resp = match self.http.get(format!("{API}{endpoint}")).query(params).timeout(time).send().await {
            Ok(r) => r,
            Err(e) => return Said::Nothing(net_err(e)),
        };
        let status = resp.status().as_u16();
        if status >= 500 {
            return Said::Nothing(format!("ScreenScraper is busy ({status})"));
        }
        let body = match resp.text().await {
            Ok(b) => b,
            Err(e) => return Said::Nothing(net_err(e)),
        };
        // the thread limit and overloaded servers: wait and retry
        if status == 429 {
            return Said::Later("ScreenScraper's thread limit was reached".into());
        }
        if status == 200 && body.trim().is_empty() {
            return Said::Later(format!("ScreenScraper is busy ({status})"));
        }
        if status == 200 {
            if let Some(v) = read_json(&body) {
                return Said::Answer(Ok(v));
            }
            if body.contains(ANSWER) || body.trim_start().starts_with('{') {
                return Said::Damaged;
            }
        }
        let err = classify_text(status, &body);
        if let SsError::Other(m) = &err {
            let raw = beginning(&body);
            if raw.contains("thread") || raw.contains("Faites du tri") {
                return Said::Later(m.clone());
            }
        }
        Said::Answer(Err(err))
    }

    /// The signed-in user's account: how much it may ask for, and has.
    pub async fn user_info(&self) -> Result<UserInfo, SsError> {
        self.account(&CALL).await
    }

    /// The same without the patience, for a scrape that can begin without it.
    pub async fn user_info_brief(&self) -> Result<UserInfo, SsError> {
        self.account(&QUICK).await
    }

    /// The same for somebody who waits for it at the window (signing in, the
    /// line about the account): two tries, and 20 seconds at most.
    pub async fn user_info_quick(&self) -> Result<UserInfo, SsError> {
        match tokio::time::timeout(Duration::from_secs(QUICK_TIME), self.account(&QUICK)).await {
            Ok(r) => r,
            Err(_) => Err(SsError::Down("ScreenScraper did not answer in time".into())),
        }
    }

    async fn account(&self, tries: &'static Tries) -> Result<UserInfo, SsError> {
        let v = match self.call_with(tries, "ssuserInfos.php", vec![]).await {
            // (there is an account, or an error that says so)
            Err(SsError::NotFound) => return Err(SsError::Other("ScreenScraper sent no account details".into())),
            r => r?,
        };
        let u = &v["response"]["ssuser"];
        if u.is_null() {
            return Err(SsError::Other("ScreenScraper sent no account details".into()));
        }
        Ok(UserInfo {
            id: text(&u["id"]),
            level: num(&u["niveau"]) as u32,
            max_threads: (num(&u["maxthreads"]) as u32).max(1),
            requests_today: num(&u["requeststoday"]),
            max_requests_per_day: num(&u["maxrequestsperday"]),
            max_requests_per_min: num(&u["maxrequestspermin"]).max(num(&u["maxrequestsperdmin"])),
        })
    }

    fn jeu_of(v: &Value) -> Option<Value> {
        let j = &v["response"]["jeu"];
        if !j.is_object() || text(&j["id"]).is_empty() {
            return None;
        }
        if text(&j["notgame"]) == "true" {
            return None;
        }
        Some(j.clone())
    }

    /// The game whose file is described by `rom`, on the system `sys`.
    pub async fn game_by_rom(&self, sys: u32, rom: &RomInfo) -> Result<Option<Value>, SsError> {
        let mut p = vec![
            ("systemeid", sys.to_string()),
            ("romtype", "rom".to_string()),
            ("romnom", rom.name.clone()),
            ("romtaille", rom.size.to_string()),
        ];
        if let Some(c) = &rom.crc {
            p.push(("crc", c.clone()));
        }
        if let Some(m) = &rom.md5 {
            p.push(("md5", m.clone()));
        }
        if let Some(s) = &rom.sha1 {
            p.push(("sha1", s.clone()));
        }
        match self.call("jeuInfos.php", p).await {
            Ok(v) => Ok(Self::jeu_of(&v)),
            Err(SsError::NotFound) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// The game with ScreenScraper id `id`.
    pub async fn game_by_id(&self, sys: u32, id: &str) -> Result<Option<Value>, SsError> {
        let p = vec![("systemeid", sys.to_string()), ("gameid", id.to_string())];
        match self.call("jeuInfos.php", p).await {
            Ok(v) => Ok(Self::jeu_of(&v)),
            Err(SsError::NotFound) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// The name search: the games ScreenScraper finds, best first.
    pub async fn search(&self, sys: u32, name: &str) -> Result<Vec<Value>, SsError> {
        let p = vec![("systemeid", sys.to_string()), ("recherche", name.to_string())];
        let v = match self.call("jeuRecherche.php", p).await {
            Ok(v) => v,
            Err(SsError::NotFound) => return Ok(vec![]),
            Err(e) => return Err(e),
        };
        let list = match &v["response"]["jeux"] {
            Value::Array(a) => a.clone(),
            Value::Object(o) => o.values().cloned().collect(),
            _ => match Self::jeu_of(&v) {
                Some(j) => vec![j],
                None => vec![],
            },
        };
        Ok(list
            .into_iter()
            .filter(|j| j.is_object() && !text(&j["id"]).is_empty() && text(&j["notgame"]) != "true")
            .collect())
    }

    /// A media file (the picture), or None when ScreenScraper has none.
    pub async fn download(&self, url: &str) -> Result<Option<Vec<u8>>, SsError> {
        let sep = if url.contains('?') { '&' } else { '?' };
        let url = format!("{url}{sep}maxwidth=480&maxheight=480&outputformat=png");
        tokio::select! {
            r = self.ask(&self.pictures, &PICTURE, false, |time| self.download_once(&url, time)) => r,
            _ = until_stopped(self.stop.as_deref()) => Err(SsError::Other("stopped".into())),
        }
    }

    async fn download_once(&self, url: &str, time: Duration) -> Said<Option<Vec<u8>>> {
        let r = match self.http.get(url).timeout(time).send().await {
            Ok(r) => r,
            Err(e) => return Said::Nothing(net_err(e)),
        };
        let status = r.status().as_u16();
        if status == 429 || status >= 500 {
            let busy = format!("ScreenScraper is busy ({status})");
            return if status == 429 { Said::Later(busy) } else { Said::Nothing(busy) };
        }
        let ctype = r
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();
        let bytes = match r.bytes().await {
            Ok(b) => b.to_vec(),
            Err(e) => return Said::Nothing(net_err(e)),
        };
        if status == 404 {
            return Said::Answer(Ok(None));
        }
        let t = String::from_utf8_lossy(&bytes);
        if status != 200 {
            return Said::Answer(Err(no_picture(status, &t)));
        }
        if ctype.starts_with("text") || bytes.len() < 64 {
            if t.contains("NOMEDIA") || t.trim().is_empty() {
                return Said::Answer(Ok(None));
            }
            return Said::Answer(Err(classify_text(status, &t)));
        }
        Said::Answer(Ok(Some(bytes)))
    }
}

// ------------------------------------------------------ reading a game

/// the element of `arr` whose `key` comes first in `order`, else the first
fn by_order<'a>(arr: &'a [Value], key: &str, order: &[String]) -> Option<&'a Value> {
    for want in order {
        if let Some(v) = arr.iter().find(|v| text(&v[key]) == *want) {
            return Some(v);
        }
    }
    arr.first()
}

fn arr(v: &Value) -> Vec<Value> {
    match v {
        Value::Array(a) => a.clone(),
        Value::Object(o) => o.values().cloned().collect(),
        _ => vec![],
    }
}

pub fn game_id(j: &Value) -> String {
    text(&j["id"])
}

/// Everything ScreenScraper calls the game, once each: the names of the
/// regions in `order` first.
pub fn game_names(j: &Value, order: &[String]) -> Vec<String> {
    let noms = arr(&j["noms"]);
    let first = order.iter().flat_map(|r| noms.iter().filter(move |v| text(&v["region"]) == *r));
    let mut out: Vec<String> = Vec::new();
    for v in first.chain(noms.iter()) {
        let n = clean(&text(&v["text"]));
        if !n.is_empty() && !out.contains(&n) {
            out.push(n);
        }
    }
    out
}

pub fn game_name(j: &Value, order: &[String]) -> Option<String> {
    let noms = arr(&j["noms"]);
    by_order(&noms, "region", order)
        .map(|v| text(&v["text"]))
        .or_else(|| Some(text(&j["nom"])))
        .map(|s| clean(&s))
        .filter(|s| !s.is_empty())
}

fn lang_order(lang: &str) -> Vec<String> {
    let mut o = vec![lang.to_string()];
    if lang != "en" {
        o.push("en".into());
    }
    o
}

pub fn game_desc(j: &Value, lang: &str) -> Option<String> {
    let syn = arr(&j["synopsis"]);
    by_order(&syn, "langue", &lang_order(lang))
        .map(|v| clean(&text(&v["text"])))
        .filter(|s| !s.is_empty())
}

/// "1991-07-26" / "1991-07" / "1991" -> "19910726T000000"
pub fn es_date(s: &str) -> Option<String> {
    let parts: Vec<&str> = s.trim().split(['-', '/']).collect();
    let y = parts.first()?.trim();
    if y.len() != 4 || !y.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let two = |p: Option<&&str>| {
        p.and_then(|v| v.trim().parse::<u32>().ok())
            .filter(|n| (1..=31).contains(n))
            .map(|n| format!("{n:02}"))
            .unwrap_or_else(|| "01".into())
    };
    Some(format!("{y}{}{}T000000", two(parts.get(1)), two(parts.get(2))))
}

pub fn game_date(j: &Value, order: &[String]) -> Option<String> {
    let dates = arr(&j["dates"]);
    by_order(&dates, "region", order).and_then(|v| es_date(&text(&v["text"])))
}

pub fn game_year(j: &Value) -> Option<String> {
    let dates = arr(&j["dates"]);
    dates
        .iter()
        .filter_map(|v| {
            let t = text(&v["text"]);
            t.get(..4).filter(|y| y.bytes().all(|b| b.is_ascii_digit())).map(str::to_string)
        })
        .min()
}

pub fn game_genre(j: &Value, lang: &str) -> Option<String> {
    let genres = arr(&j["genres"]);
    let g = genres
        .iter()
        .find(|g| text(&g["principale"]) == "1")
        .or(genres.first())?;
    let noms = arr(&g["noms"]);
    by_order(&noms, "langue", &lang_order(lang))
        .map(|v| clean(&text(&v["text"])))
        .filter(|s| !s.is_empty())
}

/// note out of 20 -> "0.8"
pub fn game_rating(j: &Value) -> Option<String> {
    let n: f64 = text(&j["note"]).trim().parse().ok()?;
    if !(0.0..=20.0).contains(&n) {
        return None;
    }
    let r = (n / 20.0 * 100.0).round() / 100.0;
    let s = format!("{r:.2}");
    Some(s.trim_end_matches('0').trim_end_matches('.').to_string()).map(|s| if s.is_empty() { "0".into() } else { s })
}

pub fn game_simple(j: &Value, key: &str) -> Option<String> {
    let s = clean(&text(&j[key]));
    (!s.is_empty()).then_some(s)
}

pub fn game_system_id(j: &Value) -> u32 {
    num(&j["systeme"]["id"]) as u32
}

/// The URLs of the pictures of `kind` ("support-texture", "box-2D", ...),
/// the best first: in the region order, then the other regions. Of a game
/// on several supports, the first one's (disc 1).
pub fn media_urls(j: &Value, kind: &str, order: &[String]) -> Vec<String> {
    let medias = arr(&j["medias"]);
    let mut cands: Vec<&Value> = medias
        .iter()
        .filter(|m| text(&m["type"]).eq_ignore_ascii_case(kind) && !text(&m["url"]).is_empty())
        .collect();
    // disc 1 (or no support number) first
    let first_support: Vec<&Value> = cands
        .iter()
        .copied()
        .filter(|m| {
            let s = text(&m["support"]);
            s.is_empty() || s == "1" || s == "0"
        })
        .collect();
    if !first_support.is_empty() {
        cands = first_support;
    }
    let mut out: Vec<String> = Vec::new();
    let mut add = |m: &Value| {
        let url = text(&m["url"]);
        if !out.contains(&url) {
            out.push(url);
        }
    };
    for want in order {
        if let Some(m) = cands.iter().find(|m| text(&m["region"]) == *want) {
            add(m);
        }
    }
    cands.iter().for_each(|m| add(m));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample() -> Value {
        json!({
            "id": "1234",
            "noms": [{"region": "ss", "text": "Sonic The Hedgehog"}, {"region": "jp", "text": "ソニック"}],
            "synopsis": [{"langue": "fr", "text": "Le hérisson"}, {"langue": "en", "text": "The hedgehog"}],
            "dates": [{"region": "jp", "text": "1991-07-26"}, {"region": "us", "text": "1991-06-23"}],
            "developpeur": {"id": "1", "text": "Sonic Team"},
            "editeur": {"id": "2", "text": "Sega"},
            "joueurs": {"text": "1"},
            "note": {"text": "17"},
            "genres": [{"id": "1", "principale": "0", "noms": [{"langue": "en", "text": "Action"}]},
                       {"id": "2", "principale": "1", "noms": [{"langue": "en", "text": "Platform"}, {"langue": "fr", "text": "Plateforme"}]}],
            "systeme": {"id": "1", "text": "Megadrive"},
            "medias": [
                {"type": "box-2D", "region": "us", "url": "https://x/box-us", "format": "png"},
                {"type": "support-texture", "region": "jp", "url": "https://x/tex-jp", "format": "png"},
                {"type": "support-texture", "region": "eu", "url": "https://x/tex-eu", "format": "png"},
                {"type": "support-texture", "region": "us", "url": "https://x/tex-us-2", "support": "2", "format": "png"}
            ]
        })
    }

    #[test]
    fn reads_a_game() {
        let j = sample();
        let order = crate::regions::order(&["us".into()], "eu");
        assert_eq!(game_name(&j, &order).unwrap(), "Sonic The Hedgehog");
        assert_eq!(game_names(&j, &order), ["Sonic The Hedgehog", "ソニック"]);
        assert_eq!(game_names(&j, &["jp".to_string()])[0], "ソニック");
        assert_eq!(game_desc(&j, "fr").unwrap(), "Le hérisson");
        assert_eq!(game_desc(&j, "de").unwrap(), "The hedgehog");
        assert_eq!(game_date(&j, &order).unwrap(), "19910623T000000");
        assert_eq!(game_year(&j).unwrap(), "1991");
        assert_eq!(game_genre(&j, "fr").unwrap(), "Plateforme");
        assert_eq!(game_rating(&j).unwrap(), "0.85");
        assert_eq!(game_simple(&j, "editeur").unwrap(), "Sega");
        assert_eq!(game_system_id(&j), 1);
        // disc 1 before the region: the us texture is disc 2
        assert_eq!(media_urls(&j, "support-texture", &order), ["https://x/tex-eu", "https://x/tex-jp"]);
        assert_eq!(media_urls(&j, "box-2D", &order)[0], "https://x/box-us");
        assert!(media_urls(&j, "flyer", &order).is_empty());
    }

    #[test]
    fn repairs_json() {
        let s = "{\"a\": [1, 2,],\n\t\t\"b\": \"x,]\",\n}";
        let v: Value = serde_json::from_str(&strip_trailing_commas(s)).unwrap();
        assert_eq!(v["b"], "x,]");
    }

    #[test]
    fn repairs_damaged_answers() {
        // a raw tab and line end in a description, and words that would be an
        // error in a text
        let good = "{\"header\": {\"success\": \"true\"}, \"response\": {\"ssuser\": {\"quotarefu\": \"0\"}, \"jeu\": {\"id\": \"3\", \"synopsis\": [{\"text\": \"Not found:\\ta\\nkey, \\\"blacklist\\\"\"}],}}}";
        let raw = good.replace("\\t", "\t\u{1}").replace("\\n", "\n");
        assert!(serde_json::from_str::<Value>(&strip_trailing_commas(&raw)).is_err());
        let v = read_json(&raw).unwrap();
        assert_eq!(v["response"]["jeu"]["synopsis"][0]["text"], "Not found:\t a\nkey, \"blacklist\"");
        // a warning in front, something behind
        for damaged in [
            format!("<br />\n<b>Warning</b>: Undefined index in <b>jeuInfos.php</b> on line <b>12</b><br />\n{raw}"),
            format!("Notice: {{closure}}() {good}\n<!-- 0.2 s -->"),
        ] {
            assert_eq!(read_json(&damaged).unwrap()["response"]["jeu"]["id"], "3");
        }
        // cut short: nothing to read, and still no error text
        let cut = &raw[..raw.len() - 9];
        assert!(read_json(cut).is_none() && cut.contains(ANSWER));
        // the real error texts
        assert!(read_json("Erreur : Rom/Iso/Dossier non trouvée !").is_none());
        assert!(read_json("Votre quota de scrape est dépassé pour aujourd'hui !").is_none());
    }

    #[test]
    fn error_texts() {
        let of = |status, body: &str| classify_text(status, body);
        assert!(matches!(of(200, "Erreur : Rom/Iso/Dossier non trouvée !  "), SsError::NotFound));
        assert!(matches!(of(200, "Votre quota de scrape est dépassé pour aujourd'hui !"), SsError::Fatal(m) if m.contains("quota")));
        assert!(matches!(of(200, "Erreur de login : Vérifier vos identifiants développeur !"), SsError::Fatal(m) if m.contains("developer key")));
        // words far down a long text mean nothing
        let long = format!("Une erreur est survenue. {} quota", "La base de données est occupée. ".repeat(10));
        assert!(matches!(of(200, &long), SsError::Other(m) if m.starts_with("ScreenScraper: Une erreur")));
        // a page is no text for the user, whatever it says
        let page = "<!DOCTYPE HTML><html><head><title>Not found</title></head>\n<body>quota</body></html>";
        assert_eq!(of(200, page).to_string(), "ScreenScraper sent a web page instead of an answer (200). Try again later.");
        assert!(matches!(of(430, page), SsError::Fatal(m) if m.contains("quota")));
        assert!(matches!(of(404, page), SsError::NotFound));
        // nor is the head of an answer: it has the passwords
        let head = r#"{"header": {"commandRequested": "https:\/\/api.screenscraper.fr\/api2\/jeuInfos.php?devid=me&devpassword=secret"#;
        assert_eq!(of(418, head).to_string(), DAMAGED);
        let quoted = "Problem with https://api.screenscraper.fr/api2/jeuInfos.php?devid=me&devpassword=secret";
        assert_eq!(of(200, quoted).to_string(), DAMAGED);
        // it does not take what the request says about the file
        assert!(matches!(of(400, "Problème dans le nom du fichier rom"), SsError::NotFound));
        // a warning of the server's in front of the real text
        assert!(matches!(of(200, "<br />\n<b>Notice</b>: x<br />\nErreur : Rom/Iso/Dossier non trouvée !"), SsError::NotFound));
    }

    #[test]
    fn a_picture_that_is_refused() {
        // by a server that knows nothing of accounts, or by ScreenScraper
        let page = "<html><body>403 Forbidden</body></html>";
        assert_eq!(no_picture(403, page).to_string(), "ScreenScraper refused the picture (403)");
        assert!(matches!(no_picture(403, ""), SsError::Other(_)));
        assert!(matches!(no_picture(403, "Erreur de login : Vérifier vos identifiants !"), SsError::Fatal(m) if m.contains("sign-in")));
        assert!(matches!(no_picture(430, ""), SsError::Fatal(m) if m.contains("quota")));
        assert!(matches!(no_picture(400, ""), SsError::NotFound));
    }

    fn client() -> Client {
        Client::new(DevKey { id: "x".into(), password: "x".into(), softname: "x".into() }, None).unwrap()
    }

    #[tokio::test]
    async fn the_tries_of_a_request() {
        const NOW: Tries = Tries { waits: &[0, 0, 0], patience: 30, time: 5 };
        let c = client();
        let asked = std::cell::Cell::new(0);
        let end = async |said: fn() -> Said<u8>| {
            asked.set(0);
            let once = |_| {
                asked.set(asked.get() + 1);
                // one lane: nobody else asks meanwhile
                assert_eq!(c.lanes.lock().unwrap().available_permits(), 0);
                async move { said() }
            };
            (c.ask(&c.api, &NOW, false, once).await.map_err(|e| format!("{e:?}")), asked.get())
        };
        let of = |e: SsError| Err(format!("{e:?}"));
        assert_eq!(end(|| Said::Answer(Ok(7))).await, (Ok(7), 1));
        assert_eq!(end(|| Said::Answer(Err(SsError::NotFound))).await, (of(SsError::NotFound), 1));
        assert_eq!(end(|| Said::Later("busy".into())).await, (of(SsError::Other("busy".into())), 4));
        assert_eq!(end(|| Said::Damaged).await, (of(SsError::Other(DAMAGED.into())), 2));
        assert_eq!(c.lanes.lock().unwrap().available_permits(), 1);
        assert_eq!(end(|| Said::Nothing("no".into())).await, (of(SsError::Down("no".into())), 4));
        // answers that are no use: a game each time, but not for hours
        assert_eq!(end(|| Said::Answer(Ok(7))).await, (Ok(7), 1));
        let page = || Said::Answer(Err(SsError::Other("a web page".into())));
        for _ in 0..4 {
            assert_eq!(end(page).await, (of(SsError::Other("a web page".into())), 1));
        }
        assert!(!c.paused());
        assert_eq!(end(page).await, (of(SsError::Down("a web page".into())), 1));
        assert!(c.paused());
        assert_eq!(end(page).await, (of(SsError::Down("a web page".into())), 0));
    }

    /// Its server with the pictures may be down alone: the scrape waits or goes
    /// on without ScreenScraper, and does not run through all of its games.
    #[test]
    fn a_pause_of_the_pictures() {
        let (c, start) = (client(), Instant::now());
        for n in 0..3 {
            assert!(!c.paused() && c.asks() == Asks::Now);
            let at = |s: u64| start + Duration::from_secs(n * 20 + s);
            let mut t = c.pictures.turn(&DOUBT, &DOUBT, at(0));
            t.begin(at(0)).unwrap();
            assert_eq!(t.failed("ScreenScraper did not answer in time", 1, at(12)), None);
        }
        assert!(c.paused());
        // (a minute after the last of them)
        assert!(matches!(c.asks(), Asks::Later(d) if d > Duration::from_secs(105) && d <= Duration::from_secs(112)));
        // its games can still be asked about
        assert_eq!(c.api.asks(Instant::now()), Asks::Now);
        c.wake();
        assert!(!c.paused() && c.asks() == Asks::Now);
    }

    #[test]
    fn a_pause_after_three_failures() {
        let start = Instant::now();
        let at = |s: u64| start + Duration::from_secs(s);
        let c = client();
        // the first request gets all of its tries, the next ones a short retry
        let mut s = 0;
        for waits in [&[3, 6, 12][..], &[3], &[3]] {
            assert!(!c.paused());
            let mut t = c.api.turn(&CALL, &DOUBT, at(s));
            for w in waits {
                t.begin(at(s)).unwrap();
                assert_eq!(t.failed("ScreenScraper is busy (503)", 1, at(s)), Some(Duration::from_secs(*w)));
                s += w;
            }
            t.begin(at(s)).unwrap();
            assert_eq!(t.failed("ScreenScraper is busy (503)", 1, at(s)), None);
        }
        assert_eq!(s, 27);
        assert!(c.paused());
        // three minutes, then ten each time; one request after each
        for rest in [180, 600, 600] {
            assert_eq!(c.api.asks(at(s)), Asks::Later(Duration::from_secs(rest)));
            assert_eq!(c.api.turn(&CALL, &DOUBT, at(s + rest - 1)).go_on(at(s + rest - 1)).unwrap_err(), "ScreenScraper is busy (503)");
            s += rest;
            let mut t = c.api.turn(&CALL, &DOUBT, at(s));
            t.begin(at(s)).unwrap();
            assert!(c.api.turn(&CALL, &DOUBT, at(s)).go_on(at(s)).is_err());
            assert_eq!(t.failed("ScreenScraper is busy (503)", 1, at(s + 30)), None);
            s += 30;
        }
        // an answer, and it is as before
        s += 600;
        let mut t = c.api.turn(&CALL, &DOUBT, at(s));
        t.begin(at(s)).unwrap();
        assert!(c.paused());
        t.answered(at(s + 1));
        assert!(!c.paused());
        assert_eq!(c.asks(), Asks::Now);
    }

    #[test]
    fn decodes_entities() {
        assert_eq!(clean("in &quot;Practice&quot; mode"), "in \"Practice\" mode");
        assert_eq!(clean("Tom &amp; Jerry"), "Tom & Jerry");
        assert_eq!(clean("Link&#039;s Awakening"), "Link's Awakening");
        assert_eq!(clean("Link&#x27;s"), "Link's");
        assert_eq!(clean("&amp;quot;twice&amp;quot;"), "\"twice\"");
        assert_eq!(clean("AT&T & co; R&D"), "AT&T & co; R&D");
        assert_eq!(clean("one\r\ntwo\r\n"), "one\ntwo");
        assert_eq!(clean("&bogus; &"), "&bogus; &");
    }

    #[test]
    fn dates() {
        assert_eq!(es_date("1994").unwrap(), "19940101T000000");
        assert_eq!(es_date("1994-11").unwrap(), "19941101T000000");
        assert!(es_date("unknown").is_none());
    }
}
