// SPDX-License-Identifier: GPL-3.0-or-later
//! The HTTP client of the free box art sources (libretro, LaunchBox,
//! TheGamesDB): small GETs with retries, and big downloads to a file with
//! If-Modified-Since, progress and a stop. None of these URLs carry a
//! secret, so they may appear in messages.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use tokio::io::AsyncWriteExt;

pub struct Net {
    http: reqwest::Client,
    /// the scrape's stop: a request in flight is dropped when it is set
    cancel: Option<Arc<AtomicBool>>,
}

/// What a big download did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fetched {
    /// the server said the copy we have is current (304)
    NotModified,
    /// written to the file; the server's Last-Modified, if it sent one
    Done { last_modified: Option<String> },
}

fn net_err(e: reqwest::Error) -> String {
    let host = e.url().and_then(|u| u.host_str().map(str::to_string)).unwrap_or_default();
    if e.is_timeout() {
        format!("{host} did not answer in time")
    } else if e.is_connect() {
        format!("could not reach {host} (check the internet connection)")
    } else {
        format!("network: {}", e.without_url())
    }
}

impl Net {
    /// A client whose requests end as soon as cancel is set.
    pub fn with_cancel(cancel: Arc<AtomicBool>) -> Result<Net, String> {
        let mut n = Net::new()?;
        n.cancel = Some(cancel);
        Ok(n)
    }

    fn stopped(&self) -> bool {
        self.cancel.as_ref().is_some_and(|c| c.load(Ordering::SeqCst))
    }

    /// resolves once the stop is set (never without one)
    async fn until_stopped(&self) {
        loop {
            if self.stopped() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }

    pub fn new() -> Result<Net, String> {
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
        let http = reqwest::Client::builder()
            .user_agent(concat!("X7-Game-Scraper/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(20))
            .read_timeout(Duration::from_secs(60))
            .build()
            .map_err(net_err)?;
        Ok(Net { http, cancel: None })
    }

    /// A small file: Some(bytes), None when the server does not have it
    /// (404 / 410). Retried on network trouble and busy servers (429, 5xx).
    pub async fn get(&self, url: &str) -> Result<Option<Vec<u8>>, String> {
        tokio::select! {
            r = self.get_inner(url) => r,
            _ = self.until_stopped() => Err("stopped".into()),
        }
    }

    async fn get_inner(&self, url: &str) -> Result<Option<Vec<u8>>, String> {
        let mut last = String::new();
        for attempt in 0..3u32 {
            if attempt > 0 {
                tokio::time::sleep(Duration::from_millis(1000 * (1 << attempt))).await;
            }
            // a stalled connection ends by the client's connect and read
            // timeouts, a stop at once (get()); this bounds a slow trickle
            let r = match self.http.get(url).timeout(Duration::from_secs(120)).send().await {
                Ok(r) => r,
                Err(e) => {
                    last = net_err(e);
                    continue;
                }
            };
            let status = r.status().as_u16();
            if status == 404 || status == 410 {
                return Ok(None);
            }
            if status == 429 || status >= 500 {
                last = format!("HTTP {status} from {url}");
                continue;
            }
            if !(200..300).contains(&status) {
                return Err(format!("HTTP {status} from {url}"));
            }
            match r.bytes().await {
                Ok(b) => return Ok(Some(b.to_vec())),
                Err(e) => last = net_err(e),
            }
        }
        Err(last)
    }

    /// [get] as text (UTF-8, lossy).
    pub async fn get_text(&self, url: &str) -> Result<Option<String>, String> {
        Ok(self.get(url).await?.map(|b| String::from_utf8_lossy(&b).into_owned()))
    }

    /// A big file (a database dump) to `dest`, through `dest` + ".part" so
    /// a stopped or failed download never leaves a cut file at `dest`.
    /// `if_modified_since`: the Last-Modified of the copy we have.
    /// `progress(done, total)` is called as the bytes come; `cancel` stops
    /// it (an Err "stopped").
    pub async fn download_to(
        &self,
        url: &str,
        dest: &Path,
        if_modified_since: Option<&str>,
        progress: &(dyn Fn(u64, Option<u64>) + Send + Sync),
        cancel: &AtomicBool,
    ) -> Result<Fetched, String> {
        let mut req = self.http.get(url);
        if let Some(lm) = if_modified_since.filter(|s| !s.trim().is_empty()) {
            req = req.header(reqwest::header::IF_MODIFIED_SINCE, lm.trim());
        }
        let mut r = req.send().await.map_err(net_err)?;
        let status = r.status().as_u16();
        if status == 304 {
            return Ok(Fetched::NotModified);
        }
        if !(200..300).contains(&status) {
            return Err(format!("HTTP {status} from {url}"));
        }
        let last_modified = r
            .headers()
            .get(reqwest::header::LAST_MODIFIED)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        let total = r.content_length();
        if let Some(d) = dest.parent() {
            tokio::fs::create_dir_all(d).await.map_err(|e| format!("{}: {e}", d.display()))?;
        }
        let part = dest.with_file_name(format!(
            "{}.part",
            dest.file_name().and_then(|n| n.to_str()).unwrap_or("download")
        ));
        let res: Result<(), String> = async {
            let mut f = tokio::fs::File::create(&part).await.map_err(|e| format!("{}: {e}", part.display()))?;
            let mut done = 0u64;
            while let Some(chunk) = r.chunk().await.map_err(net_err)? {
                if cancel.load(Ordering::SeqCst) {
                    return Err("stopped".into());
                }
                f.write_all(&chunk).await.map_err(|e| format!("{}: {e}", part.display()))?;
                done += chunk.len() as u64;
                progress(done, total);
            }
            f.flush().await.map_err(|e| e.to_string())?;
            f.sync_all().await.map_err(|e| e.to_string())?;
            Ok(())
        }
        .await;
        if let Err(e) = res {
            let _ = tokio::fs::remove_file(&part).await;
            return Err(e);
        }
        let _ = tokio::fs::remove_file(dest).await;
        tokio::fs::rename(&part, dest).await.map_err(|e| format!("{}: {e}", dest.display()))?;
        Ok(Fetched::Done { last_modified })
    }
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

    #[test]
    fn encodes_segments() {
        assert_eq!(enc("Legend of Zelda, The - A Link to the Past (USA)"), "Legend%20of%20Zelda%2C%20The%20-%20A%20Link%20to%20the%20Past%20%28USA%29");
        assert_eq!(enc("Pokémon"), "Pok%C3%A9mon");
        assert_eq!(dec(&enc("Pokémon & Co #1")), "Pokémon & Co #1");
        assert_eq!(dec("100%"), "100%");
        assert_eq!(dec("a+b%2"), "a+b%2");
    }
}
