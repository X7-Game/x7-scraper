// SPDX-License-Identifier: GPL-3.0-or-later
//! The ScreenScraper.fr API v2 client: user info, a game by checksums or
//! by id, the name search, and media downloads; with the request pacing,
//! the retries and the error codes the API documents.
//!
//! Request URLs carry the developer and user passwords, so no URL is ever
//! put into an error message or a log.

use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::Value;

use crate::freeart::net::until_stopped;
use crate::hash::RomInfo;

const API: &str = "https://api.screenscraper.fr/api2/";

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
    /// this game failed; the next one may work
    Other(String),
}

impl std::fmt::Display for SsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SsError::NotFound => write!(f, "not found on ScreenScraper"),
            SsError::Fatal(m) | SsError::Other(m) => write!(f, "{m}"),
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
    /// the scrape's stop: a request in flight is dropped when it is set
    stop: Option<Arc<AtomicBool>>,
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

/// what a non-JSON answer means (the API answers some errors in text)
fn classify_text(status: u16, body: &str) -> SsError {
    let low = body.to_lowercase();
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
    if status == 400 {
        return SsError::Other("ScreenScraper did not accept the request for this game".into());
    }
    let first = body.lines().next().unwrap_or("").chars().take(120).collect::<String>();
    SsError::Other(if first.trim().is_empty() {
        format!("ScreenScraper answered {status} with nothing")
    } else {
        format!("ScreenScraper: {}", first.trim())
    })
}

fn net_err(e: reqwest::Error) -> String {
    let e = e.without_url();
    if e.is_timeout() {
        "ScreenScraper did not answer in time".into()
    } else if e.is_connect() {
        "could not reach ScreenScraper (check the internet connection)".into()
    } else {
        format!("network: {e}")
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
            .connect_timeout(Duration::from_secs(20))
            .timeout(Duration::from_secs(90))
            .build()
            .map_err(net_err)?;
        let user = user.filter(|(u, p)| !u.trim().is_empty() && !p.is_empty());
        Ok(Client {
            http,
            dev,
            user,
            next_slot: Mutex::new(Instant::now()),
            interval: Mutex::new(Duration::from_millis(1200)),
            stop: None,
        })
    }

    /// The requests end as soon as `stop` is set: ScreenScraper can take a
    /// minute to answer, with the retries more.
    pub fn stop_with(&mut self, stop: Arc<AtomicBool>) {
        self.stop = Some(stop);
    }

    /// A user is signed in: ssuserInfos needs one (without, ScreenScraper
    /// answers with a login error).
    pub fn signed_in(&self) -> bool {
        self.user.is_some()
    }

    /// pace the API calls: at most one per interval, across all workers
    pub fn set_rate(&self, per_minute: u64, threads: u32) {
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

    /// one API call: the parsed JSON, retried on busy servers and network
    /// trouble
    async fn call(&self, endpoint: &str, extra: Vec<(&'static str, String)>) -> Result<Value, SsError> {
        tokio::select! {
            r = self.call_inner(endpoint, extra) => r,
            _ = until_stopped(self.stop.as_deref()) => Err(SsError::Other("stopped".into())),
        }
    }

    async fn call_inner(&self, endpoint: &str, extra: Vec<(&'static str, String)>) -> Result<Value, SsError> {
        let mut params = self.base_params();
        params.extend(extra);
        let mut last = String::new();
        for attempt in 0..4u32 {
            if attempt > 0 {
                tokio::time::sleep(Duration::from_millis(1500 * (1 << attempt))).await;
            }
            self.pace().await;
            let resp = self.http.get(format!("{API}{endpoint}")).query(&params).send().await;
            let resp = match resp {
                Ok(r) => r,
                Err(e) => {
                    last = net_err(e);
                    continue;
                }
            };
            let status = resp.status().as_u16();
            let body = match resp.text().await {
                Ok(b) => b,
                Err(e) => {
                    last = net_err(e);
                    continue;
                }
            };
            // the thread limit and overloaded servers: wait and retry
            if status == 429 || status >= 500 || (status == 200 && body.trim().is_empty()) {
                last = if status == 429 {
                    "ScreenScraper's thread limit was reached".into()
                } else {
                    format!("ScreenScraper is busy ({status})")
                };
                continue;
            }
            if status == 200 {
                if let Ok(v) = serde_json::from_str::<Value>(&strip_trailing_commas(&body)) {
                    return Ok(v);
                }
            }
            let err = classify_text(status, &body);
            if let SsError::Other(m) = &err {
                if m.contains("thread") || m.contains("Faites du tri") {
                    last = m.clone();
                    continue;
                }
            }
            return Err(err);
        }
        Err(SsError::Other(last))
    }

    pub async fn user_info(&self) -> Result<UserInfo, SsError> {
        let v = self.call("ssuserInfos.php", vec![]).await?;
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
        tokio::select! {
            r = self.download_inner(url) => r,
            _ = until_stopped(self.stop.as_deref()) => Err(SsError::Other("stopped".into())),
        }
    }

    async fn download_inner(&self, url: &str) -> Result<Option<Vec<u8>>, SsError> {
        let sep = if url.contains('?') { '&' } else { '?' };
        let url = format!("{url}{sep}maxwidth=480&maxheight=480&outputformat=png");
        let mut last = String::new();
        for attempt in 0..3u32 {
            if attempt > 0 {
                tokio::time::sleep(Duration::from_millis(1500 * (1 << attempt))).await;
            }
            let r = match self.http.get(&url).send().await {
                Ok(r) => r,
                Err(e) => {
                    last = net_err(e);
                    continue;
                }
            };
            let status = r.status().as_u16();
            if status == 429 || status >= 500 {
                last = format!("ScreenScraper is busy ({status})");
                continue;
            }
            let ctype = r
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
                .to_string();
            let bytes = match r.bytes().await {
                Ok(b) => b.to_vec(),
                Err(e) => {
                    last = net_err(e);
                    continue;
                }
            };
            if status == 404 {
                return Ok(None);
            }
            if status != 200 {
                return Err(classify_text(status, &String::from_utf8_lossy(&bytes)));
            }
            if ctype.starts_with("text") || bytes.len() < 64 {
                let t = String::from_utf8_lossy(&bytes);
                if t.contains("NOMEDIA") || t.trim().is_empty() {
                    return Ok(None);
                }
                return Err(classify_text(status, &t));
            }
            return Ok(Some(bytes));
        }
        Err(SsError::Other(last))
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
