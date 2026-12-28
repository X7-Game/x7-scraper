// SPDX-License-Identifier: GPL-3.0-or-later
//! A scrape: for each game, find it on ScreenScraper (by checksums, then by
//! name) and collect its name and details, then look for a picture that
//! suits the system's 3D cartridge and turn it into
//! roms/<system>/media/x7/<key>.x7l (fit). The sources are gone through in
//! the order of [freeart::SOURCES]. With the default setting that is: the
//! label on LaunchBox's photo of the cartridge, else its box front; the box
//! front of libretro's thumbnails; ScreenScraper's scan of the label, else
//! its box front; TheGamesDB's box front (plan). The free sources are the
//! ones MainUI uses (freeart), and go on without ScreenScraper. The arcade
//! boards get the title screen. The details are merged into the systems'
//! gamelist.xml as the scrape goes on (save), and what the next scrape is to
//! know goes into the card's notes. The window follows along through events:
//!
//!   scrape-started   { total }
//!   scrape-status    { message }   (getting ready: database downloads)
//!   scrape-notice    { message, lasting }   (Notice)
//!   scrape-progress  Progress
//!   scrape-finished  Finished

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::{AppHandle, Emitter};

use crate::awake::Awake;
use crate::card;
use crate::fit::{self, Shows, Sticker};
use crate::freeart::net::{until_stopped, Asks, NetError};
use crate::freeart::{self, boxart_match, FreeArt, Kind, Wanted};
use crate::gamelist::{self, GameMeta, Note, WriteOptions};
use crate::hash::{self, RomInfo};
use crate::notes::{Notes, Picked, Place};
use crate::regions;
use crate::scan::{self, Game};
use crate::settings::Settings;
use crate::ss::{self, Client, SsError};
use crate::systems::{self, Face, System};

/// A game of the card.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct GameId {
    pub folder: String,
    pub key: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScrapeRequest {
    /// the systems; empty: every system of the card
    #[serde(default)]
    pub folders: Vec<String>,
    /// only these games (of the one system in `folders`)
    pub keys: Option<Vec<String>>,
    /// skip the games that have a sticker already
    #[serde(default)]
    pub missing_only: bool,
    /// only the games whose names and details are missing because
    /// ScreenScraper could not be asked (notes.rs): no sticker is touched
    #[serde(default)]
    pub details_only: bool,
    /// a match the user picked: this ScreenScraper id for the one game, and
    /// the system it has there ([crate::SearchHit])
    pub game_id: Option<String>,
    pub game_system: Option<u32>,
    /// go on at this game: the ones before it were done by a scrape that was
    /// stopped ([Finished::next])
    pub from: Option<GameId>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub done: usize,
    pub total: usize,
    pub folder: String,
    pub key: String,
    pub name: String,
    /// "sticker", "nopicture", "own" (the game file is its own picture),
    /// "details" (only the names and details were asked for, and found),
    /// "kept" (a source did not answer: the sticker it had stays, `message`
    /// says why), "notfound", "error"
    pub status: String,
    /// where the sticker came from (its name), for "sticker"
    pub source: Option<String>,
    /// matched by a name that is only like the file's: maybe another game
    pub similar: bool,
    /// the first picture on this cartridge: it had none before
    pub is_new: bool,
    pub message: Option<String>,
    /// the new label file, base64, for the window to show at once
    pub label: Option<String>,
}

/// Something to tell while the scrape goes on.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Notice {
    /// to be said once, for some seconds
    pub message: Option<String>,
    /// a few words to show from now on, next to the progress ("without
    /// ScreenScraper"); none: nothing any more
    pub lasting: Option<String>,
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Finished {
    pub found: usize,
    pub no_picture: usize,
    pub not_found: usize,
    pub errors: usize,
    /// the errors' texts, the most frequent first (three at most)
    pub reasons: Vec<(String, usize)>,
    /// kept the sticker they had: a source did not answer
    pub kept: usize,
    /// only names and details were asked for, and found
    pub details: usize,
    /// left without names and details: ScreenScraper could not be asked
    pub no_details: usize,
    /// games that got new cheat files (cheats/<system>/<game>.cht)
    pub cheats: usize,
    /// the games that are their own picture (PICO-8 carts): no sticker made
    pub own: usize,
    pub skipped: usize,
    pub total: usize,
    /// it did not get to its end: it was stopped, or `message` says why
    pub cancelled: bool,
    pub message: Option<String>,
    pub warnings: Vec<String>,
    /// stopped early: the games not reached, and their systems' names
    pub left: usize,
    pub left_systems: Vec<String>,
    /// where START can go on ([Notes::places])
    pub next: Option<GameId>,
    /// the card has notes of this scrape: START can get what is missing (on a
    /// card that is locked there is nothing for it to go by)
    pub noted: bool,
    /// the stickers made, by source (its name), in the sources' order
    pub by_source: Vec<(String, usize)>,
}

#[derive(Clone)]
struct Task {
    /// its place in the scrape
    n: usize,
    folder: String,
    game: Game,
}

impl Task {
    fn id(&self) -> GameId {
        GameId { folder: self.folder.clone(), key: self.game.key.clone() }
    }
}

impl Finished {
    /// stopped early: these games were not reached
    fn leave(&mut self, left: &[&Task]) {
        self.left = left.len();
        for t in left {
            let name = system_name(&t.folder);
            if !self.left_systems.contains(&name) {
                self.left_systems.push(name);
            }
        }
    }
}

fn system_name(folder: &str) -> String {
    systems::by_folder(folder).map_or(folder, |s| s.name).to_string()
}

/// What became of a game.
#[derive(Clone)]
enum What {
    /// it has one, and the id of the source its picture is from
    Sticker(&'static str),
    /// ScreenScraper knows the game, but nobody has a picture of it
    NoPicture,
    /// the game file is its own picture (a PICO-8 cart): no sticker is
    /// made, a label file would only hide it
    Own,
    /// only the names and details were asked for, and found
    Details,
    /// a source did not answer that may have a better picture: the sticker
    /// the game has stays (why)
    Kept(String),
    NotFound,
    Error(String),
    /// the scrape was stopped in the middle of it
    Stopped,
}

struct Outcome {
    what: What,
    /// the new label file
    label: Option<Vec<u8>>,
    /// the names and details, when ScreenScraper knows the game
    meta: Option<GameMeta>,
    /// matched by a name that is only like the file's
    similar: bool,
    /// whether ScreenScraper answered; none: it was not to be asked
    asked: Option<bool>,
    /// the source that did not answer, so that the next best picture was
    /// taken
    missed: Option<&'static str>,
    /// Nobody answered any more at the end: this may be no trouble of the
    /// sources, but the internet that is gone.
    silent: bool,
}

impl Outcome {
    /// nothing came of it
    fn error(why: &str) -> Outcome {
        Outcome { what: What::Error(why.into()), label: None, meta: None, similar: false, asked: None, missed: None, silent: false }
    }

    /// what is counted of it
    fn brief(&self) -> Outcome {
        Outcome { what: self.what.clone(), label: None, meta: None, ..*self }
    }

    /// the sources that did not answer, and may have something better
    fn owing(&self) -> impl Iterator<Item = &'static str> {
        self.missed.into_iter().chain((self.asked == Some(false)).then_some("ss"))
    }

    /// What there is of a game after it was tried once more: this one, or
    /// the `first` with the details that came now. None: nothing new.
    fn or(self, first: &Outcome) -> Option<Outcome> {
        let had = matches!(first.what, What::Sticker(_));
        let asked = self.asked.max(first.asked);
        match self.what {
            What::Stopped => None,
            // (what is on the card now)
            What::Sticker(_) => Some(Outcome { asked, ..self }),
            _ if !had && self.missed.is_none() => Some(Outcome { asked, ..self }),
            _ if asked > first.asked => Some(Outcome { meta: self.meta, similar: self.similar, asked, ..first.brief() }),
            _ => None,
        }
    }
}

/// How the sources answered for one game.
#[derive(Default)]
struct Answers {
    /// the first thing that went wrong
    trouble: Option<String>,
    /// the first source that did not answer when it was asked for a picture
    missed: Option<&'static str>,
    /// see [Outcome::silent]
    silent: bool,
}

impl Answers {
    /// An answer came, whatever it says.
    fn came(&mut self) {
        self.silent = false;
    }

    /// The source did not answer.
    fn none(&mut self, why: String) {
        self.trouble.get_or_insert(why);
        self.silent = true;
    }

    /// It answered with something that is no use.
    fn bad(&mut self, why: String) {
        self.trouble.get_or_insert(why);
        self.silent = false;
    }

    /// A picture of the source that was not to be had.
    fn no_picture(&mut self, source: &'static str, e: NetError) {
        match e {
            NetError::Stopped => {}
            NetError::Refused(why) => self.bad(why),
            // (whether somebody answers is as open as before)
            NetError::NoList(why) => {
                self.trouble.get_or_insert(why);
            }
            // (it may say so of every picture)
            NetError::Denied(why) => {
                self.bad(why);
                self.missed.get_or_insert(source);
            }
            NetError::Down(why) => {
                self.none(why);
                self.missed.get_or_insert(source);
            }
        }
    }
}

/// The details found, and the notes, are written so often: what a crash or
/// a card that is pulled out can lose at most.
const WRITE_EVERY: Duration = Duration::from_secs(20);

/// More games than a scrape gets done meanwhile ([Open::pending]).
const AHEAD: usize = 400;

/// While the internet is gone, a server is asked so often whether it is
/// back, and the scrape waits for it so long (and so long for sources that
/// don't answer).
const NET_AGAIN: Duration = Duration::from_secs(10);
const NET_LIMIT: Duration = Duration::from_secs(15 * 60);

const LEFT_OUT: &str = "ScreenScraper was left out of this scrape";
pub const ALL_OFF: &str = "Every picture source is off. Turn one on in Settings > Picture sources.";

/// None of the sources `on` answers.
struct Nobody {
    /// what to say while the scrape waits for them, next to the progress too
    wait: String,
    lasting: String,
    /// and when it ends
    end: String,
}

/// A number the way the window writes it: 1,234
fn num(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn games(n: usize) -> String {
    if n == 1 { "1 game".into() } else { format!("{} games", num(n)) }
}

/// Systems by their names, the way the window tells them: up to four, or
/// three and how many more. (Its messages have four lines for a text.)
fn some_of(systems: &[String]) -> String {
    match systems {
        [a, b, c, _, _, ..] => format!("{a}, {b}, {c} and {} more systems", systems.len() - 3),
        _ => systems.join(", "),
    }
}

/// "LaunchBox", "LaunchBox and libretro", "LaunchBox, libretro and ..."
fn source_names(ids: &[&str]) -> String {
    let names: Vec<&str> = ids.iter().map(|id| freeart::source_name(id)).collect();
    match names.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        _ => names.concat(),
    }
}

/// While the scrape waits for these, next to its progress, where all their
/// names have no room.
fn waiting_for(on: &[&str]) -> String {
    match on {
        [one] => format!("waiting for {}", freeart::source_name(one)),
        _ => "waiting for the sources".into(),
    }
}

/// `internet`: it is there, the trouble is the sources'.
fn nobody(on: &[&str], internet: bool) -> Nobody {
    let who = source_names(on);
    let one = on.len() == 1;
    let lasting = waiting_for(on);
    match (one, internet) {
        (false, false) => Nobody {
            wait: "No internet connection: waiting for it to come back".into(),
            lasting: "waiting for the internet".into(),
            end: "No internet connection. Check it, then try again.".into(),
        },
        (true, false) => Nobody {
            wait: format!("{who} does not answer: waiting for it to come back"),
            lasting,
            end: format!("{who} does not answer. Check the internet connection, or try again later."),
        },
        (_, true) => {
            let (does, it) = if one { ("does", "it") } else { ("do", "them") };
            Nobody {
                wait: format!("{who} {does} not answer: waiting for {it} to come back"),
                lasting,
                end: format!("{who} {does} not answer at the moment. Try again later."),
            }
        }
    }
}

/// What to do when nobody answered at the end of a game.
enum Next {
    /// the same game again: somebody is back
    Again,
    /// the next one: it was about this game, or somebody else can be asked
    On,
    /// the scrape can't go on, and why
    End(String),
}

/// What there is to say about the gamelists at the end, by the systems'
/// names.
#[derive(Default)]
struct Lists {
    /// the systems whose list was copied already: one copy for a scrape
    copied: HashSet<String>,
    notes: BTreeMap<Note, Vec<String>>,
    /// not written, by the reason
    failed: BTreeMap<String, Vec<String>>,
}

impl Lists {
    fn warnings(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .failed
            .iter()
            .map(|(why, of)| format!("Names and details could not be saved for {}: {why}", some_of(of)))
            .collect();
        for (note, of) in &self.notes {
            let of = some_of(of);
            out.push(match note {
                Note::Mended => format!("The game list of {of} was damaged. It was mended, and a copy is in system/x7-scraper/backup"),
                Note::Replaced => format!("The game list of {of} could not be read. There is a new one, and a copy of the old one in system/x7-scraper/backup"),
                Note::NoCopy => format!("No copy of the game list could be kept for {of}"),
            });
        }
        out
    }
}

/// The games that are not done, and what is not on the card yet.
#[derive(Default)]
struct Open {
    waiting: VecDeque<Task>,
    /// at work on them now
    working: Vec<(usize, GameId)>,
    /// Nobody has answered yet since the scrape began: these wait until
    /// somebody does. (They are `working` too: they are not done.)
    aside: Vec<(Task, Outcome)>,
    /// done, but a source did not answer that may have something better: to
    /// be tried once more at the end
    later: VecDeque<(Task, Outcome)>,
    /// done, but their names and details are not in the gamelist.xml yet, by
    /// system
    unsaved: BTreeMap<String, Vec<(usize, GameMeta)>>,
    /// done, and their names and details could not be saved
    lost: Vec<(usize, GameId)>,
    /// for the notes: a game is without names and details now (false), or
    /// not any more
    asked: Vec<(GameId, bool)>,
    /// for the notes: the match the user picked, once it was found
    picked: Option<(GameId, Picked)>,
}

impl Open {
    /// `heard`: somebody has answered
    fn next(&mut self, heard: bool) -> Option<Task> {
        if heard {
            self.back_from_aside();
        }
        let t = self.waiting.pop_front()?;
        self.working.push((t.n, t.id()));
        Some(t)
    }

    /// Nobody is at work on it any more.
    fn put_down(&mut self, t: &Task) {
        self.working.retain(|(n, _)| *n != t.n);
    }

    /// Not done after all: it is the next one again.
    fn put_back(&mut self, t: Task) {
        self.put_down(&t);
        self.waiting.push_front(t);
    }

    fn back_from_aside(&mut self) {
        for (t, _) in std::mem::take(&mut self.aside).into_iter().rev() {
            self.put_back(t);
        }
    }

    /// Where another scrape would have to go on, and how many games are not
    /// done.
    fn place(&self) -> Option<(GameId, usize)> {
        let waiting = self.waiting.iter().min_by_key(|t| t.n).map(|t| (t.n, t.id()));
        let unsaved = self.unsaved.iter().flat_map(|(folder, metas)| {
            metas.iter().map(|(n, m)| (*n, GameId { folder: folder.clone(), key: m.key.clone() }))
        });
        let first = waiting
            .into_iter()
            .chain(self.working.iter().cloned())
            .chain(unsaved)
            .chain(self.lost.iter().cloned())
            .min_by_key(|(n, _)| *n)?;
        Some((first.1, self.waiting.len() + self.working.len()))
    }

    /// The games that may have got their sticker, but not their names and
    /// details, when the scrape is cut off before the next [save]: these are
    /// in the card's notes meanwhile ([settle]). By system folder.
    fn pending(&self) -> BTreeMap<String, BTreeSet<String>> {
        let mut out: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        let mut add = |folder: &str, key: &str| {
            out.entry(folder.into()).or_default().insert(key.into());
        };
        self.unsaved.iter().for_each(|(folder, metas)| metas.iter().for_each(|(_, m)| add(folder, &m.key)));
        self.working.iter().for_each(|(_, id)| add(&id.folder, &id.key));
        // (one that had a sticker before tells nothing with it)
        self.waiting.iter().filter(|t| !t.game.has_label).take(AHEAD).for_each(|t| add(&t.folder, &t.game.key));
        out
    }
}

/// When a server was last known to answer.
#[derive(Default)]
struct Internet {
    there: Option<Instant>,
    /// it was gone, and back at that time
    back: Option<Instant>,
    /// it is there, but the sources have said nothing since then
    silent: Option<Instant>,
}

struct Ctx {
    app: AppHandle,
    card: PathBuf,
    req: ScrapeRequest,
    /// ScreenScraper, when it is to be asked and this build has a developer
    /// key
    client: Option<Client>,
    /// set when ScreenScraper refused the account (quota, sign-in,
    /// closed) while free sources are on: they go on without it
    ss_off: AtomicBool,
    /// it does not answer now ([Client::paused]), and the user was told
    ss_paused: AtomicBool,
    /// when a source answered last, in this scrape
    heard: Mutex<Option<Instant>>,
    /// what the scrape waits for or does now, when it is not the games in
    /// turn ([Notice::lasting])
    lasting: Mutex<Option<String>>,
    free: FreeArt,
    /// the sources that are asked
    on: Vec<&'static str>,
    settings: Settings,
    cancel: Arc<AtomicBool>,
    /// what the card's notes said at the start
    notes: Notes,
    open: Mutex<Open>,
    /// when [save] was last at it
    saved: Mutex<Option<Instant>>,
    /// see [Finished::noted]
    noted: AtomicBool,
    /// held while the card's lists and notes are written: they are read,
    /// changed and written back, by one at a time
    lists: tokio::sync::Mutex<Lists>,
    internet: tokio::sync::Mutex<Internet>,
    done: AtomicUsize,
    total: usize,
    result: Mutex<Finished>,
    fatal: Mutex<Option<String>>,
    by_source: Mutex<HashMap<&'static str, usize>>,
    /// the games that got the next best picture, by the source that did not
    /// answer
    missed: Mutex<HashMap<&'static str, usize>>,
    /// The games ScreenScraper did not answer for, about their details or with
    /// a picture. (Not the errors: they say so themselves.)
    without_ss: AtomicUsize,
    /// how often each error came up
    reasons: Mutex<HashMap<String, usize>>,
}

impl Ctx {
    fn stopped(&self) -> bool {
        self.cancel.load(Ordering::SeqCst)
    }

    /// The scrape can't go on.
    fn stop(&self, why: String) {
        self.fatal.lock().unwrap().get_or_insert(why);
        self.cancel.store(true, Ordering::SeqCst);
    }

    fn heard(&self) -> Option<Instant> {
        *self.heard.lock().unwrap()
    }

    /// ScreenScraper, while it may be asked
    fn ss(&self) -> Option<&Client> {
        if self.ss_off.load(Ordering::SeqCst) {
            None
        } else {
            self.client.as_ref()
        }
    }

    /// Nobody but ScreenScraper can help
    fn only_ss(&self) -> bool {
        self.free.is_empty() || self.req.details_only
    }

    /// ScreenScraper refused the account. With free sources on it is left
    /// out for the rest of the scrape (said once); otherwise the scrape
    /// stops (Err).
    fn ss_refused(&self, why: String) -> Result<(), String> {
        if self.only_ss() {
            return Err(why);
        }
        if !self.ss_off.swap(true, Ordering::SeqCst) {
            let why = format!("ScreenScraper was left out: {why}");
            self.tell(Some(why.clone()));
            self.result.lock().unwrap().warnings.insert(0, why);
        }
        Ok(())
    }

    /// Something the user should know now; and what stays true meanwhile.
    fn tell(&self, message: Option<String>) {
        let on = |b: &AtomicBool| b.load(Ordering::SeqCst);
        let without = self.client.is_some() && (on(&self.ss_off) || on(&self.ss_paused));
        let lasting = self.lasting.lock().unwrap().clone().or(without.then(|| "without ScreenScraper".into()));
        let _ = self.app.emit("scrape-notice", Notice { message, lasting });
    }

    /// The scrape waits or does something else now, and says so; None: not
    /// any more.
    fn say_lasting(&self, message: Option<String>, lasting: Option<String>) {
        *self.lasting.lock().unwrap() = lasting;
        self.tell(message);
    }

    /// Whether the source can be asked now.
    fn asks(&self, source: &str) -> Asks {
        match source {
            "ss" => self.ss().map_or(Asks::Never, |c| c.asks()),
            _ => self.free.asks(source),
        }
    }

    /// The same of all that are on: whether one of them can.
    fn anyone(&self) -> Asks {
        self.on.iter().map(|s| self.asks(s)).min().unwrap_or(Asks::Never)
    }

    /// Say it when ScreenScraper stops answering, and when it is back.
    fn watch_ss(&self) {
        let Some(client) = self.ss() else { return };
        let paused = client.paused();
        if self.ss_paused.swap(paused, Ordering::SeqCst) != paused {
            self.tell(Some(if paused {
                "ScreenScraper does not answer: going on without it for now".into()
            } else {
                "ScreenScraper answers again".into()
            }));
        }
    }

    /// Why the card can't be used any more, if it can't.
    async fn card_trouble(&self, folder: &str) -> Option<String> {
        let (card, folder) = (self.card.clone(), folder.to_string());
        tokio::task::spawn_blocking(move || card::trouble(&card, Some(&folder))).await.ok().flatten()
    }

    /// Nobody answered at the end of a game: what now? When the internet is
    /// gone, or every source is left alone for a while, this waits.
    async fn silence(&self) -> Next {
        let failed = Instant::now();
        let mut net = self.internet.lock().await;
        if self.stopped() {
            return Next::On;
        }
        // somebody else waited for it already
        if net.back.is_some_and(|t| t > failed) {
            return Next::Again;
        }
        let lately = net.there.is_some_and(|t| t + Duration::from_secs(5) > failed);
        let internet = lately || online(&self.free, self.ss()).await;
        let nobody = nobody(&self.on, internet);
        if internet {
            net.there = Some(Instant::now());
            match self.anyone() {
                Asks::Now => return Next::On,
                Asks::Later(_) => {}
                Asks::Never => return Next::End(nobody.end),
            }
        }
        // at the beginning somebody sits there who can see to it; later the
        // scrape waits, it may be night
        let Some(heard) = self.heard() else { return Next::End(nobody.end) };
        self.say_lasting(Some(nobody.wait), Some(nobody.lasting));
        // (the sources are asked again and again meanwhile)
        let since = if internet { net.silent.filter(|t| *t > heard).unwrap_or(failed) } else { failed };
        net.silent = internet.then_some(since);
        let limit = since + NET_LIMIT;
        let next = loop {
            tokio::select! {
                _ = tokio::time::sleep(if internet { NET_AGAIN / 5 } else { NET_AGAIN }) => {}
                _ = until_stopped(Some(&self.cancel)) => break Next::On,
            }
            let anyone = self.anyone();
            let back = if internet { anyone == Asks::Now } else { online(&self.free, self.ss()).await };
            if back {
                break Next::Again;
            }
            if Instant::now() > limit || (internet && anyone == Asks::Never) {
                break Next::End(nobody.end);
            }
        };
        let back = matches!(next, Next::Again);
        if back {
            if !internet {
                // it was no trouble of theirs
                self.free.wake();
                self.ss().inspect(|c| c.wake());
            }
            (net.there, net.back) = (Some(Instant::now()), Some(Instant::now()));
        }
        self.say_lasting((back && !internet).then(|| "The connection is back: the scrape goes on".into()), None);
        next
    }

    /// Left without names and details, and later there may be some
    fn without(&self, t: &Task, out: &Outcome) -> bool {
        out.asked == Some(false) && !t.game.named && self.settings.sources.iter().any(|s| s == "ss")
    }

    /// Count what became of a game; not `up`: it is not that after all.
    fn count(&self, t: &Task, out: &Outcome, up: bool) {
        let add = |n: &mut usize| *n = if up { *n + 1 } else { *n - 1 };
        let mut fin = self.result.lock().unwrap();
        match &out.what {
            What::Sticker(from) => {
                add(&mut fin.found);
                add(self.by_source.lock().unwrap().entry(from).or_default());
                if let Some(missed) = out.missed {
                    add(self.missed.lock().unwrap().entry(missed).or_default());
                }
            }
            What::NoPicture => add(&mut fin.no_picture),
            What::Own => add(&mut fin.own),
            What::Details => add(&mut fin.details),
            What::Kept(_) => add(&mut fin.kept),
            What::NotFound => add(&mut fin.not_found),
            What::Stopped => add(&mut fin.errors),
            What::Error(why) => {
                add(&mut fin.errors);
                add(self.reasons.lock().unwrap().entry(why.clone()).or_default());
            }
        }
        if self.without(t, out) {
            add(&mut fin.no_details);
        }
        if !matches!(out.what, What::Error(_) | What::Stopped) && out.owing().any(|s| s == "ss") {
            match up {
                true => self.without_ss.fetch_add(1, Ordering::SeqCst),
                false => self.without_ss.fetch_sub(1, Ordering::SeqCst),
            };
        }
    }
}

/// Whether one of the sources' servers answers, whatever it says.
async fn online(free: &FreeArt, ss: Option<&Client>) -> bool {
    let free = free.reachable();
    let ss = async {
        match ss {
            Some(c) => c.reachable().await,
            None => false,
        }
    };
    tokio::pin!(free, ss);
    tokio::select! {
        yes = &mut free => yes || ss.await,
        yes = &mut ss => yes || free.await,
    }
}

/// A kind of picture to look for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Want {
    /// the cartridge's label (the disc, the card)
    Label,
    /// the front of the box
    Box,
    /// the title screen: the arcade games' sticker (arcade boards have no
    /// label or box), and that of the systems whose sticker is a screen
    Title,
    /// a picture of the game being played, for want of a title screen
    Play,
}

/// What to look for and at which source, one after the other: the first
/// picture that suits the cartridge is the sticker.
fn plan(setting: &str, sys: &System) -> Vec<(Want, &'static str)> {
    let has = |source: &str, want: Want| match want {
        Want::Label => source == freeart::MEDIA_SOURCE || source == "ss",
        Want::Box => true,
        // a cartridge system's title screen (neogeo's) is ScreenScraper's
        // only: LaunchBox's index has none for it
        Want::Title | Want::Play if matches!(sys.face, Face::Label | Face::Own) => source == "ss",
        Want::Title | Want::Play => source != "thegamesdb",
    };
    let mut out = Vec::new();
    // each of these kinds at the first source, then at the next
    let mut look = |kinds: &[Want]| {
        for (source, _) in freeart::SOURCES {
            out.extend(kinds.iter().filter(|k| has(source, **k)).map(|k| (*k, *source)));
        }
    };
    match wants(setting, sys).as_slice() {
        // the source comes before the kind: LaunchBox's box front before
        // another source's label
        [Want::Label, Want::Box, rest @ ..] => {
            look(&[Want::Label, Want::Box]);
            rest.iter().for_each(|k| look(&[*k]));
        }
        kinds => kinds.iter().for_each(|k| look(&[*k])),
    }
    out
}

/// How many pictures of a label a source is asked for, in the hope of one
/// that suits the cartridge.
const TRIES: usize = 3;

/// the kinds of picture to look for, in order, for the sticker setting
fn wants(setting: &str, sys: &System) -> Vec<Want> {
    match sys.face {
        // the arcade boards (mame, fbneo, openbor): always the title
        // screen, or for want of one the game being played. For an arcade
        // game, ScreenScraper's "label" and "box" are photos of the cabinet
        // or flyers.
        Face::Board => return vec![Want::Title, Want::Play],
        // the sticker is a screen (a Game & Watch's LCD, a TIC-80
        // cartridge's label in the shape of its screen): what the game
        // shows, and the box only for want of that
        Face::Screen => {
            let mut v = vec![Want::Title, Want::Play];
            if setting != "label" {
                v.push(Want::Box);
            }
            return v;
        }
        Face::Label | Face::Computer | Face::Own => {}
    }
    let mut v = match setting {
        "label" => vec![Want::Label],
        "box-label" => vec![Want::Box, Want::Label],
        _ => vec![Want::Label, Want::Box],
    };
    // for want of both, the title screen: the neogeo folder's cartridges
    // (the AES label and box first), and the computers' cartridges, disks
    // and cassettes, whose games often came in no box the sources have (and
    // have no picture of the title either: then the game being played)
    if sys.arcade || sys.face == Face::Computer {
        v.push(Want::Title);
    }
    if sys.face == Face::Computer {
        v.push(Want::Play);
    }
    v
}

/// How a picture of that kind goes on the system's medium.
fn shows_as(want: Want, sys: &System) -> Shows {
    match want {
        Want::Label => Shows::Label,
        Want::Box => Shows::Box,
        // on a label that is no screen (a disk's, a cassette's) a screen is
        // cut to it like a box front, to where the title is, not shown
        // whole between black bars
        Want::Title | Want::Play if sys.face == Face::Computer => Shows::Box,
        Want::Title | Want::Play => Shows::Screen,
    }
}

/// ScreenScraper's pictures of the game, the ones to try first at the front
fn ss_pictures(j: &Value, want: Want, sys: &System, order: &[String]) -> Vec<String> {
    let kind = match want {
        Want::Label => "support-texture",
        Want::Box => "box-2D",
        Want::Title => "sstitle",
        Want::Play => "ss",
    };
    let mut order = order.to_vec();
    if want == Want::Label && sys.folder == "nes" {
        // a Famicom label is far from a Game Pak's: after all the others
        order.retain(|r| r != "jp");
    }
    ss::media_urls(j, kind, &order)
}

/// The stickers made while the pictures of a game are gone through: the
/// first that suits the cartridge, else the one that lost the least of its
/// picture. With its source, and whether the picture may be another game's.
#[derive(Default)]
struct Pick(Option<(Sticker, &'static str, bool)>);

impl Pick {
    /// One more, from the source. True: nothing more to look for, for this
    /// kind of picture. (There is always more than one kind of label: other
    /// regions, other sources.)
    fn offer(&mut self, want: Want, s: Sticker, source: &'static str, guess: bool) -> bool {
        let enough = want != Want::Label || s.suits();
        if self.0.as_ref().is_none_or(|(b, ..)| s.loss < b.loss) {
            self.0 = Some((s, source, guess));
        }
        enough
    }
}

/// the text to search ScreenScraper for: the name the file gives
fn search_name(g: &Game) -> String {
    let n = g.file_name_title.replace(['_', '.'], " ");
    let n = n.trim();
    // "Legend of Zelda, The - ..." -> "Legend of Zelda - ..."
    n.replace(", The", "").replace(", the", "")
}

/// the game's name to match the free sources' pictures by title: its file
/// (or sub-folder) name without the extension
pub(crate) fn file_stem(g: &Game) -> String {
    let name = scan::last_part(&g.key);
    let end = if g.sub_folder {
        scan::folder_ext(name)
    } else if scan::p8_png(name) {
        Some(name.len() - 7)
    } else {
        name.rfind('.').filter(|&i| i > 0)
    };
    name[..end.unwrap_or(name.len())].to_string()
}

fn meta_of(j: &Value, t: &Task, picked: bool, order: &[String], lang: &str) -> GameMeta {
    GameMeta {
        key: t.game.key.clone(),
        rel: t.game.rel.clone(),
        legacy: t.game.legacy.clone(),
        picked,
        ss_id: Some(ss::game_id(j)).filter(|s| !s.is_empty()),
        name: ss::game_name(j, order),
        desc: ss::game_desc(j, lang),
        rating: ss::game_rating(j),
        releasedate: ss::game_date(j, order),
        developer: ss::game_simple(j, "developpeur"),
        publisher: ss::game_simple(j, "editeur"),
        genre: ss::game_genre(j, lang),
        players: ss::game_simple(j, "joueurs"),
    }
}

/// A title's words, to compare: numbers as digits ("Final Fantasy III" is
/// "Final Fantasy 3"). A v that is not the last word is a letter.
fn title_words(name: &str) -> Vec<String> {
    let title = boxart_match::title(name);
    let last = title.split(' ').count() - 1;
    let digits = |(i, w): (usize, &str)| {
        let letter = i == 0 || w == "v" && i < last;
        boxart_match::numeral(w).filter(|_| !letter).unwrap_or(w).to_string()
    };
    title.split(' ').enumerate().map(digits).collect()
}

/// The part of a title before its subtitle, when it has one.
fn main_title(name: &str) -> Option<&str> {
    [": ", " - ", " ~ "].iter().filter_map(|s| name.find(s)).min().filter(|&i| i > 0).map(|i| &name[..i])
}

/// Which of the games that ScreenScraper's name search gave is the file's
/// (`games`: all the names of each). The search finds something for every
/// text, and its first hit may be any game: it is the first one with the
/// same title, or the only one with that title written another way. Else the
/// only one that has the file's title and a subtitle, or goes on without a
/// number ("Sonic 2" is not "Sonic"); or that differs by an "and"; or the
/// only one that has the file's title without the subtitle, unless the file
/// is a hack or the like (`changed`). true: it is one of these, whose title is
/// only like the file's.
fn same_game(title: &str, changed: bool, games: &[Vec<String>]) -> Option<(usize, bool)> {
    let title = title.replace('_', " ");
    if title_words(&title).iter().all(String::is_empty) {
        return None;
    }
    let which = |fits: &dyn Fn(&str) -> bool| -> Vec<usize> {
        let fit = games.iter().enumerate().filter(|(_, names)| names.iter().any(|n| fits(n)));
        fit.map(|(i, _)| i).collect()
    };
    // ("Final Fantasy VII CD1", "Pokemon Yellow")
    let mut readings: Vec<String> = boxart_match::pokemon_version(&title).into_iter().collect();
    readings.push(title.clone());
    readings.extend(boxart_match::parts(&title));
    for file in readings.iter().map(|t| title_words(t)) {
        if let Some(&i) = which(&|n| title_words(n) == file).first() {
            return Some((i, false));
        }
    }
    for file in readings.iter().map(|t| boxart_match::loose_title(t)).filter(|t| !t.is_empty()) {
        if let [i] = which(&|n| boxart_match::loose_title(n) == file)[..] {
            return Some((i, false));
        }
    }
    let title = boxart_match::bare(&title);
    let file = title_words(title);
    let number = |w: &String| w.bytes().all(|b| b.is_ascii_digit());
    let goes_on = |n: &str| title_words(n).strip_prefix(&file[..]).is_some_and(|rest| !rest.iter().any(number));
    let mut found = which(&|n| goes_on(main_title(n).unwrap_or(n)));
    let and = boxart_match::loosest_title(title);
    if found.is_empty() && !and.is_empty() {
        found = which(&|n| boxart_match::loosest_title(n) == and);
    }
    if found.is_empty() && !changed {
        let file = main_title(title).map(title_words)?;
        found = which(&|n| title_words(n) == file);
    }
    match found[..] {
        [i] => Some((i, true)),
        _ => None,
    }
}

/// The tags in its file's name say that this is not the game itself.
fn changed(stem: &str) -> bool {
    const TAGS: &[&str] = &["hack", "homebrew", "aftermarket", "pirate", "unl", "beta", "proto", "demo", "sample", "test"];
    let of = |t: &String| TAGS.iter().any(|w| t.to_ascii_lowercase().starts_with(w));
    boxart_match::tags(stem).iter().any(of)
}

/// What reading the game file gave: the description ScreenScraper is
/// sent, or why it could not be read.
async fn read_rom(ctx: &Ctx, sys: &System, t: &Task) -> Result<RomInfo, String> {
    let file = ctx.card.join("roms").join(&t.folder).join(&t.game.rel);
    let limit = ctx.settings.hash_limit_mb.saturating_mul(1 << 20);
    let arcade = sys.arcade;
    match tokio::task::spawn_blocking(move || hash::rom_info(&file, arcade, limit)).await {
        Ok(Ok(r)) => Ok(r),
        Ok(Err(e)) => Err(format!("reading the game file: {e}")),
        Err(_) => Err("reading the game file failed".into()),
    }
}

/// Find the game on ScreenScraper: the match the user picked, else the
/// checksums, then the name (true: by a title that is only like the file's).
async fn find(
    client: &Client,
    sys: &System,
    t: &Task,
    picked: Option<&Picked>,
    rom: Option<&RomInfo>,
) -> Result<Option<(Value, bool)>, SsError> {
    if let Some(p) = picked {
        return Ok(client.game_by_id(p.system, &p.id).await?.map(|j| (j, false)));
    }
    if let Some(rom) = rom {
        for &sid in sys.ss_ids {
            if let Some(j) = client.game_by_rom(sid, rom).await? {
                return Ok(Some((j, false)));
            }
        }
    }
    // arcade sets are known by their set name only: no name search
    let q = search_name(&t.game);
    if sys.arcade || q.chars().count() < 2 {
        return Ok(None);
    }
    let changed = changed(&file_stem(&t.game));
    for &sid in sys.ss_ids {
        let mut list = client.search(sid, &q).await?;
        list.retain(|j| sys.ss_ids.contains(&ss::game_system_id(j)));
        let names: Vec<Vec<String>> = list.iter().map(|j| ss::game_names(j, &[])).collect();
        let Some((i, similar)) = same_game(&t.game.file_name_title, changed, &names) else { continue };
        let mut j = list.swap_remove(i);
        if !j["medias"].is_array() && !j["medias"].is_object() {
            match client.game_by_id(ss::game_system_id(&j), &ss::game_id(&j)).await {
                Ok(Some(full)) => j = full,
                Err(e @ SsError::Fatal(_)) => return Err(e),
                _ => {}
            }
        }
        return Ok(Some((j, similar)));
    }
    Ok(None)
}

/// the picture as a sticker; None when it can't be read or is not one of
/// the system's cartridge
async fn make(bytes: Vec<u8>, sys: &'static System, shows: Shows) -> Option<Sticker> {
    tokio::task::spawn_blocking(move || fit::sticker(&bytes, sys, shows)).await.ok()?.ok()
}

/// The sticker as the game's label file on the card. (Never the system's
/// folder with it: that is gone when the card is.)
async fn write_sticker(ctx: &Ctx, t: &Task, data: Vec<u8>) -> Result<Vec<u8>, String> {
    let dir = ctx.card.join("roms").join(&t.folder);
    let (key, legacy) = (t.game.key.clone(), t.game.legacy.clone());
    let write = move || put_sticker(&dir, &key, legacy.as_deref(), &data).map(|_| data);
    match tokio::task::spawn_blocking(write).await {
        Ok(Ok(data)) => Ok(data),
        Ok(Err(e)) => Err(format!("writing the sticker to the card: {e}")),
        Err(_) => Err("writing the sticker to the card failed".into()),
    }
}

/// The label file of the game `key`, in the place of the one from when its
/// folder was taken for one game (scan::Game::legacy): another game may be
/// the folder's first one day.
fn put_sticker(dir: &Path, key: &str, legacy: Option<&str>, data: &[u8]) -> std::io::Result<()> {
    if !dir.is_dir() {
        return Err(std::io::ErrorKind::NotFound.into());
    }
    let path = scan::label_path(dir, key);
    path.parent().map_or(Ok(()), std::fs::create_dir_all)?;
    gamelist::write_atomic(&path, data)?;
    if let Some(old) = legacy {
        let _ = std::fs::remove_file(scan::label_path(dir, old));
    }
    Ok(())
}

/// ScreenScraper's pictures of the game `j`. Ok(true): one suits the
/// cartridge, nothing more to look for; Err: ScreenScraper refused the
/// account, and the scrape can't go on.
async fn from_ss(
    ctx: &Ctx,
    j: &Value,
    want: Want,
    sys: &'static System,
    order: &[String],
    pick: &mut Pick,
    answers: &mut Answers,
) -> Result<bool, String> {
    for url in ss_pictures(j, want, sys, order).iter().take(TRIES) {
        // (refused while this game was looked at)
        let Some(client) = ctx.ss() else {
            answers.missed.get_or_insert("ss");
            break;
        };
        let bytes = match client.download(url).await {
            Ok(b) => {
                answers.came();
                b
            }
            Err(SsError::Fatal(why)) => {
                ctx.ss_refused(why)?;
                answers.missed.get_or_insert("ss");
                break;
            }
            Err(SsError::Down(why)) => {
                answers.none(why);
                answers.missed.get_or_insert("ss");
                continue;
            }
            Err(SsError::NotFound) => {
                answers.came();
                continue;
            }
            Err(SsError::Other(why)) => {
                answers.bad(why);
                answers.missed.get_or_insert("ss");
                continue;
            }
        };
        let Some(bytes) = bytes else { continue };
        if let Some(s) = make(bytes, sys, shows_as(want, sys)).await {
            if pick.offer(want, s, "ss", false) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// A free source's pictures of the game. True: one suits the cartridge.
async fn from_free(
    ctx: &Ctx,
    source: &'static str,
    g: &Wanted<'_>,
    want: Want,
    sys: &'static System,
    pick: &mut Pick,
    answers: &mut Answers,
) -> bool {
    let kind = match want {
        Want::Label => {
            let said = AtomicBool::new(false);
            let say = |m: String| {
                said.store(true, Ordering::SeqCst);
                let _ = ctx.app.emit("scrape-status", serde_json::json!({ "message": m }));
            };
            if let Some(w) = ctx.free.get_photos(g.folder, &say, &ctx.cancel).await {
                ctx.result.lock().unwrap().warnings.push(w);
            }
            if said.load(Ordering::SeqCst) {
                say(String::new());
            }
            // (a cassette's label can't be cut out of a photo)
            if !fit::uses_photos(g.folder) {
                return false;
            }
            let (urls, guess) = ctx.free.media(g).await;
            for url in urls.iter().take(TRIES) {
                let b = match ctx.free.get(url).await {
                    Ok(b) => b,
                    Err(e) => {
                        answers.no_picture(source, e);
                        continue;
                    }
                };
                answers.came();
                let Some(b) = b else { continue };
                if let Some(s) = make(b, sys, Shows::Media).await {
                    if pick.offer(want, s, source, guess) {
                        return true;
                    }
                }
            }
            return false;
        }
        Want::Box => Kind::Box,
        Want::Title => Kind::Title,
        Want::Play => Kind::Play,
    };
    match ctx.free.find(source, g, kind).await {
        Ok(Some((b, guess))) => {
            answers.came();
            match make(b, sys, shows_as(want, sys)).await {
                Some(s) => pick.offer(want, s, source, guess),
                None => false,
            }
        }
        // (its lists have no such game: nobody was asked)
        Ok(None) => false,
        Err(e) => {
            answers.no_picture(source, e);
            false
        }
    }
}

/// What ScreenScraper said about a game.
enum Answer {
    /// it was not to be asked: it is off, or does not have the system
    NotAsked,
    Yes(Option<(Value, bool)>),
    Failed,
}

/// One game. Err: the scrape can't go on, and why.
async fn process(ctx: &Ctx, t: &Task) -> Result<Outcome, String> {
    let mut answers = Answers::default();
    let Some(sys) = systems::by_folder(&t.folder) else {
        return Ok(Outcome::error("unknown system"));
    };
    let mut file_regions = regions::from_file_name(scan::last_part(&t.game.key));
    for r in regions::from_file_name(scan::last_part(&t.game.rel)) {
        if !file_regions.contains(&r) {
            file_regions.push(r);
        }
    }
    let order = regions::order(&file_regions, &ctx.settings.region);
    // the match the user picked: now, or some other time
    let now = ctx.req.game_id.as_ref().map(|id| Picked {
        system: ctx.req.game_system.or(sys.ss_ids.first().copied()).unwrap_or(0),
        id: id.clone(),
        names: Vec::new(),
    });
    let picked = now.as_ref().or_else(|| ctx.notes.picked(&t.folder, &t.game.key));

    // 1. ScreenScraper: the game and its details (it does not have every
    // system)
    let mut crc: Option<String> = None;
    let answer = if sys.ss_ids.is_empty() || ctx.client.is_none() {
        Answer::NotAsked
    } else if let Some(client) = ctx.ss() {
        let mut rom = None;
        if picked.is_none() {
            match read_rom(ctx, sys, t).await {
                Ok(r) => rom = Some(r),
                Err(e) => {
                    return match ctx.card_trouble(&t.folder).await {
                        Some(why) => Err(why),
                        None => Ok(Outcome::error(&e)),
                    }
                }
            }
        }
        // the checksum of the game itself (not of an arcade set's zip)
        // spares the free sources reading the file again
        if !sys.arcade {
            crc = rom.as_ref().and_then(|r| r.crc.clone());
        }
        match find(client, sys, t, picked, rom.as_ref()).await {
            Ok(hit) => {
                answers.came();
                Answer::Yes(hit)
            }
            Err(SsError::Fatal(why)) => {
                ctx.ss_refused(why)?;
                answers.bad(LEFT_OUT.into());
                Answer::Failed
            }
            Err(SsError::Down(why)) => {
                answers.none(why);
                Answer::Failed
            }
            Err(SsError::NotFound) => Answer::Yes(None),
            Err(SsError::Other(why)) => {
                answers.bad(why);
                Answer::Failed
            }
        }
    } else {
        answers.bad(LEFT_OUT.into());
        Answer::Failed
    };
    let asked = match &answer {
        Answer::NotAsked => None,
        Answer::Yes(_) => Some(true),
        Answer::Failed => Some(false),
    };
    let (found, similar) = match answer {
        Answer::Yes(Some((j, similar))) => (Some(j), similar),
        _ => (None, false),
    };
    let meta = found.as_ref().map(|j| meta_of(j, t, now.is_some(), &order, &ctx.settings.language));
    // what ScreenScraper calls it (or called it, when the user picked it)
    let known = match (&found, picked) {
        (Some(j), _) => ss::game_names(j, &order),
        (None, Some(p)) => p.names.clone(),
        _ => Vec::new(),
    };
    if let (Some(p), Some(_)) = (&now, &found) {
        let p = Picked { names: known.clone(), ..p.clone() };
        ctx.open.lock().unwrap().picked = Some((t.id(), p));
    }
    let end = |what: What, answers: Answers| Outcome {
        what,
        label: None,
        meta: meta.clone(),
        similar,
        asked,
        missed: answers.missed,
        silent: answers.silent,
    };
    // a cart that is its own picture gets none, and neither does a game whose
    // details only are wanted
    if ctx.req.details_only || t.game.own_picture {
        let what = match answers.trouble.clone() {
            _ if !ctx.req.details_only => What::Own,
            Some(e) if asked == Some(false) => What::Error(e),
            _ if meta.is_some() => What::Details,
            _ => What::NotFound,
        };
        return Ok(end(what, answers));
    }

    // 2. the picture
    let path = ctx.card.join("roms").join(&t.folder).join(&t.game.rel);
    let stem = file_stem(&t.game);
    // the regions its file name gives come first, as for ScreenScraper
    let prefs = boxart_match::region_prefs(&order);
    let g = Wanted { folder: &t.folder, path: &path, stem: &stem, crc: crc.as_deref(), known: &known, picked: picked.is_some(), prefs: &prefs };
    let mut pick = Pick::default();
    let ss_on = ctx.settings.sources.iter().any(|s| s == "ss");
    let photos = ctx.free.has(freeart::MEDIA_SOURCE, &t.folder);
    for (want, source) in plan(&ctx.settings.sticker, sys) {
        // a screen on a cartridge's or a disk's label: for want of anything
        // else
        if matches!(want, Want::Title | Want::Play) && pick.0.is_some() {
            break;
        }
        // LaunchBox (it comes first) has nothing under the names there are,
        // but may under the one that ScreenScraper has for the game
        if source != freeart::MEDIA_SOURCE && photos && ss_on && asked == Some(false) && pick.0.is_none() {
            answers.missed.get_or_insert("ss");
        }
        let enough = match (source, &found) {
            // (asked for its details only)
            ("ss", _) if !ss_on => false,
            ("ss", Some(j)) => from_ss(ctx, j, want, sys, &order, &mut pick, &mut answers).await?,
            ("ss", None) => {
                if asked == Some(false) {
                    answers.missed.get_or_insert("ss");
                }
                false
            }
            _ if !ctx.free.has(source, &t.folder) => false,
            _ => {
                let enough = from_free(ctx, source, &g, want, sys, &mut pick, &mut answers).await;
                // its database could not be had: it was not asked
                let sought = source == freeart::MEDIA_SOURCE || ctx.req.downloads();
                if !enough && sought && ctx.free.asks(source) == Asks::Never {
                    answers.missed.get_or_insert(source);
                }
                enough
            }
        };
        if enough {
            break;
        }
        if ctx.stopped() {
            // not a second-best sticker for want of a better one
            return Ok(end(What::Stopped, answers));
        }
    }
    let mut label = None;
    let mut guess = false;
    let what = match (pick.0, answers.missed) {
        // the picture it has may be the very one that can't be had now (but
        // it is another game's when the user picked the match just now)
        (_, Some(source)) if t.game.has_label && now.is_none() => {
            let out = source == "ss" && ctx.ss().is_none();
            let why = if out { "was left out" } else { "did not answer" };
            What::Kept(format!("{} {why}: the sticker it has stays", freeart::source_name(source)))
        }
        (Some((s, source, maybe)), _) => match write_sticker(ctx, t, s.data).await {
            Ok(data) => {
                label = Some(data);
                guess = maybe && picked.is_none();
                What::Sticker(source)
            }
            Err(e) => match ctx.card_trouble(&t.folder).await {
                Some(why) => return Err(why),
                None => What::Error(e),
            },
        },
        (None, _) => match answers.trouble.clone() {
            Some(e) => What::Error(e),
            None if meta.is_some() => What::NoPicture,
            None => What::NotFound,
        },
    };
    Ok(Outcome { label, similar: similar || guess, ..end(what, answers) })
}

/// Write what was found since the last time: the names and details into the
/// systems' gamelist.xml, and the notes. What can't be written now is tried
/// again the next time; `last`: there is none.
async fn save(ctx: &Ctx, last: bool) {
    let mut lists = match ctx.lists.try_lock() {
        Ok(l) => l,
        Err(_) if last => ctx.lists.lock().await,
        // somebody is at it still: the card is slow
        Err(_) => return,
    };
    let unsaved = std::mem::take(&mut ctx.open.lock().unwrap().unsaved);
    let opts = WriteOptions { replace_names: ctx.settings.replace_names, metadata: ctx.settings.metadata };
    for (folder, games) in unsaved {
        let (card, to) = (ctx.card.clone(), folder.clone());
        let mut copied = lists.copied.contains(&folder);
        let written = tokio::task::spawn_blocking(move || {
            let (n, metas): (Vec<usize>, Vec<GameMeta>) = games.into_iter().unzip();
            let r = gamelist::merge(&card, &to, &metas, opts, &mut copied);
            (r, copied, n.into_iter().zip(metas).collect::<Vec<_>>())
        })
        .await;
        let name = system_name(&folder);
        let say = |of: &mut Vec<String>| {
            if !of.contains(&name) {
                of.push(name.clone());
            }
        };
        let Ok((r, copied, games)) = written else {
            say(lists.failed.entry("its gamelist.xml could not be read".into()).or_default());
            continue;
        };
        if copied {
            lists.copied.insert(folder.clone());
        }
        match r {
            Ok(note) => note.into_iter().for_each(|n| say(lists.notes.entry(n).or_default())),
            Err(why) if last => {
                say(lists.failed.entry(why).or_default());
                ctx.result.lock().unwrap().no_details += games.len();
                let mut open = ctx.open.lock().unwrap();
                for (n, m) in games {
                    let id = GameId { folder: folder.clone(), key: m.key };
                    open.asked.push((id.clone(), false));
                    open.lost.push((n, id));
                }
            }
            Err(_) => {
                ctx.open.lock().unwrap().unsaved.entry(folder.clone()).or_default().extend(games);
                if let Some(why) = ctx.card_trouble(&folder).await {
                    ctx.stop(why);
                }
            }
        }
    }

    write_notes(ctx, last).await;
    *ctx.saved.lock().unwrap() = Some(Instant::now());
}

/// The part of [save] that is about the card's notes.
async fn write_notes(ctx: &Ctx, last: bool) {
    let (place, pending, asked, picked) = {
        let mut open = ctx.open.lock().unwrap();
        // (names and details come from ScreenScraper only)
        let pending = if last || ctx.client.is_none() { Default::default() } else { open.pending() };
        (open.place(), pending, std::mem::take(&mut open.asked), open.picked.take())
    };
    // (a scrape that ended before its first game leaves the older place)
    let again = ctx.req.every_game_again() && ctx.done.load(Ordering::SeqCst) > 0;
    let (card, folders) = (ctx.card.clone(), ctx.req.folders.clone());
    let change = move || {
        // (the card is gone: no folder is to be made in its place)
        if !card.join("roms").is_dir() {
            return false;
        }
        let written = Notes::change(&card, |n| {
            n.pending = pending;
            for (id, answered) in asked {
                let games = n.no_details.entry(id.folder).or_default();
                if answered {
                    games.remove(&id.key);
                } else {
                    games.insert(id.key);
                }
            }
            if let Some((id, p)) = picked {
                n.picked.entry(id.folder).or_default().insert(id.key, p);
            }
            match place {
                Some((from, left)) if again && left > 0 => n.set_place(Place { folders, from, left }),
                _ if again && last => n.finished(&folders),
                _ => {}
            }
        });
        written.is_ok()
    };
    if tokio::task::spawn_blocking(change).await.unwrap_or(false) {
        ctx.noted.store(true, Ordering::SeqCst);
    }
}

/// STOP came while it was looked up: it is not done.
fn cut_off(out: &Outcome) -> bool {
    match out.what {
        What::Stopped | What::Error(_) => true,
        // (it was to get its names and details)
        What::Own => out.asked == Some(false),
        _ => false,
    }
}

/// A game, tried once. None: the scrape ends, and it is not done.
async fn once(ctx: &Arc<Ctx>, t: &Task) -> Option<Outcome> {
    // a task of its own: a mistake of the app in one game does not end the
    // scrape
    let (ctx2, t2) = (ctx.clone(), t.clone());
    let out = match tauri::async_runtime::spawn(async move { process(&ctx2, &t2).await }).await {
        Ok(Ok(out)) => out,
        Ok(Err(why)) => {
            ctx.stop(why);
            return None;
        }
        Err(_) => Outcome::error("the app made a mistake with this game"),
    };
    ctx.watch_ss();
    let over = matches!(out.what, What::Stopped) || ctx.stopped() && cut_off(&out);
    (!over).then_some(out)
}

/// The same until it is done: tried again when nobody could be asked
/// meanwhile.
async fn attempt(ctx: &Arc<Ctx>, t: &Task) -> Option<Outcome> {
    loop {
        let out = once(ctx, t).await?;
        if !out.silent {
            *ctx.heard.lock().unwrap() = Some(Instant::now());
            return Some(out);
        }
        match ctx.silence().await {
            Next::Again => {}
            Next::On => return (!ctx.stopped()).then_some(out),
            Next::End(why) => {
                ctx.stop(why);
                return None;
            }
        }
    }
}

/// The game is done: count it, keep what is to be written, tell the window.
/// `first`: what was counted of it when it was tried the first time.
fn done(ctx: &Ctx, t: &Task, out: Outcome, first: Option<&Outcome>) {
    if let Some(first) = first {
        ctx.count(t, first, false);
    }
    ctx.count(t, &out, true);
    let (mut source, mut message) = (None, None);
    let status = match &out.what {
        What::Sticker(from) => {
            source = Some(freeart::source_name(from).to_string());
            "sticker"
        }
        What::NoPicture => {
            message = Some("Found, but no source has a picture for the sticker".to_string());
            "nopicture"
        }
        What::Own => "own",
        What::Details => "details",
        What::Kept(why) => {
            message = Some(why.clone());
            "kept"
        }
        What::NotFound => "notfound",
        What::Error(why) => {
            message = Some(why.clone());
            "error"
        }
        What::Stopped => "error",
    };
    let label = out.label.as_ref().map(|data| base64::engine::general_purpose::STANDARD.encode(data));
    let name = out.meta.as_ref().and_then(|m| m.name.clone()).unwrap_or_else(|| t.game.name.clone());
    let without = ctx.without(t, &out);
    {
        let mut open = ctx.open.lock().unwrap();
        let noted = match first {
            Some(first) => ctx.without(t, first),
            None => ctx.notes.no_details.get(&t.folder).is_some_and(|keys| keys.contains(&t.game.key)),
        };
        if noted != without && (without || out.asked == Some(true)) {
            open.asked.push((t.id(), !without));
        }
        if let Some(m) = out.meta {
            open.unsaved.entry(t.folder.clone()).or_default().push((t.n, m));
        }
        open.put_down(t);
    }
    let done = match first {
        Some(_) => ctx.done.load(Ordering::SeqCst),
        None => ctx.done.fetch_add(1, Ordering::SeqCst) + 1,
    };
    let _ = ctx.app.emit(
        "scrape-progress",
        Progress {
            done,
            total: ctx.total,
            folder: t.folder.clone(),
            key: t.game.key.clone(),
            name,
            status: status.into(),
            source,
            similar: out.similar,
            is_new: status == "sticker" && !t.game.has_label && !t.game.own_picture,
            message,
            label,
        },
    );
}

/// [save], when it was long ago, and after the first game.
async fn save_now_and_then(ctx: &Ctx) {
    let due = {
        let mut saved = ctx.saved.lock().unwrap();
        let due = saved.is_none_or(|t| t.elapsed() >= WRITE_EVERY);
        if due {
            *saved = Some(Instant::now());
        }
        due
    };
    if due {
        save(ctx, false).await;
    }
}

async fn worker(ctx: Arc<Ctx>) {
    while !ctx.stopped() {
        let heard = ctx.heard().is_some();
        let Some(task) = ctx.open.lock().unwrap().next(heard) else { break };
        let Some(out) = attempt(&ctx, &task).await else {
            ctx.open.lock().unwrap().put_back(task);
            break;
        };
        if out.silent && ctx.heard().is_none() {
            ctx.open.lock().unwrap().aside.push((task, out));
            continue;
        }
        let first = out.brief();
        done(&ctx, &task, out, None);
        // (one game alone: right after, it would not be any different)
        if ctx.total > 1 && first.owing().any(|s| ctx.asks(s) != Asks::Never) {
            ctx.open.lock().unwrap().later.push_back((task, first));
        }
        save_now_and_then(&ctx).await;
    }
}

/// How many games wait for one of the sources that are `so`, and which
/// those are.
fn owed(ctx: &Ctx, so: impl Fn(&str) -> bool) -> (usize, Vec<&'static str>) {
    let so: Vec<&'static str> = ctx.on.iter().copied().filter(|s| so(s)).collect();
    let open = ctx.open.lock().unwrap();
    let of = |s: &str| open.later.iter().any(|(_, first)| first.owing().any(|x| x == s));
    let games = open.later.iter().filter(|(_, first)| first.owing().any(|s| so.contains(&s))).count();
    (games, so.iter().copied().filter(|s| of(s)).collect())
}

/// The games a source did not answer for, once more: it may be back.
async fn once_more(ctx: &Arc<Ctx>, threads: u32, began: Instant) {
    // one that is left alone is worth waiting for as long as the scrape took
    let limit = Instant::now() + began.elapsed().clamp(Duration::from_secs(60), NET_LIMIT);
    let soon = |s: &str| matches!(ctx.asks(s), Asks::Later(t) if Instant::now() + t <= limit);
    let (n, who) = owed(ctx, soon);
    if n > 0 {
        let wait = format!("{} did not answer for {}: waiting to ask once more", source_names(&who), games(n));
        ctx.say_lasting(Some(wait), Some(waiting_for(&who)));
        while !ctx.stopped() && owed(ctx, soon).0 > 0 {
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    }
    let now = |s: &str| ctx.asks(s) == Asks::Now;
    let (n, who) = owed(ctx, now);
    ctx.open.lock().unwrap().later.retain(|(_, first)| first.owing().any(|s| who.contains(&s)));
    if n > 0 && !ctx.stopped() {
        let more = format!("{} did not answer for {}: asking once more", source_names(&who), games(n));
        ctx.say_lasting(Some(more), Some("asking once more".into()));
        let more = || tauri::async_runtime::spawn(second_worker(ctx.clone()));
        for h in (0..threads).map(|_| more()).collect::<Vec<_>>() {
            let _ = h.await;
        }
    }
    ctx.say_lasting(None, None);
}

async fn second_worker(ctx: Arc<Ctx>) {
    while !ctx.stopped() {
        let Some((mut task, first)) = ctx.open.lock().unwrap().later.pop_front() else { break };
        // It is gone again, or was never back? (Another game may be finding
        // that out just now.) Then there is nothing to do all of this for.
        let asks = || first.owing().map(|s| ctx.asks(s)).min().unwrap_or(Asks::Never);
        while matches!(asks(), Asks::Later(t) if t <= Duration::from_secs(5)) && !ctx.stopped() {
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        if asks() != Asks::Now {
            continue;
        }
        // (what it got the first time stays when there is nothing better)
        task.game.has_label |= matches!(first.what, What::Sticker(_));
        let Some(out) = once(&ctx, &task).await else { break };
        if let Some(out) = out.or(&first) {
            done(&ctx, &task, out, Some(&first));
        }
        save_now_and_then(&ctx).await;
    }
}

impl ScrapeRequest {
    /// "Every game again", of the card or of systems
    fn every_game_again(&self) -> bool {
        !self.missing_only && !self.details_only && self.keys.is_none() && self.game_id.is_none()
    }

    /// The databases of LaunchBox and TheGamesDB (100 MB and more) are
    /// downloaded at its start: for whole systems only. One game uses what is
    /// there already, and gets LaunchBox's when it comes to that.
    fn downloads(&self) -> bool {
        self.keys.is_none() && self.game_id.is_none()
    }
}

/// The card's notes, when no scrape is going on. The last one may have been cut
/// off, by a card that was pulled out or a computer that went off: the games
/// that got a sticker from it and nothing else are without names and details
/// ([Open::pending]).
pub fn settle(card: &Path) -> Notes {
    let mut notes = Notes::load(card);
    if notes.pending.is_empty() {
        return notes;
    }
    let mut without = Vec::new();
    for (folder, keys) in notes.pending.iter().filter(|(f, _)| systems::by_folder(f).is_some()) {
        let games = scan::scan(&card.join("roms").join(folder)).into_iter();
        let of = games.filter(|g| (g.has_label || g.own_picture) && !g.named && keys.contains(&g.key));
        without.extend(of.map(|g| GameId { folder: folder.clone(), key: g.key }));
    }
    let change = |n: &mut Notes| {
        for id in &without {
            n.no_details.entry(id.folder.clone()).or_default().insert(id.key.clone());
        }
        n.pending.clear();
    };
    let _ = Notes::change(card, change);
    // (also of a card that can't be written)
    change(&mut notes);
    notes
}

/// What a request covers.
#[derive(Default)]
struct Listed {
    tasks: Vec<Task>,
    /// left out: they have a sticker already
    skipped: usize,
    /// left out: they are their own picture
    own: usize,
    /// the notes have them, the card does not any more
    gone: Vec<GameId>,
}

/// The games in the order of their files: the names in gamelist.xml change
/// while a scrape goes on, and with them the order the console shows.
pub fn by_file(a: &str, b: &str) -> std::cmp::Ordering {
    let fold = |s: &str| s.bytes().map(|c| c.to_ascii_lowercase()).collect::<Vec<_>>();
    fold(a).cmp(&fold(b)).then_with(|| a.cmp(b))
}

fn tasks(card: &Path, req: &ScrapeRequest, notes: &Notes) -> Listed {
    let mut out = Listed::default();
    let mut n = 0;
    // going on: at that game, or where it was
    let from = req.from.as_ref().and_then(|f| Some((systems::turn(&f.folder)?, f.key.as_str())));
    for (i, sys) in systems::scraped().enumerate() {
        let wanted = req.folders.is_empty() || req.folders.iter().any(|f| f == sys.folder);
        let dir = card.join("roms").join(sys.folder);
        if !wanted || from.is_some_and(|(at, _)| i < at) || !dir.is_dir() {
            continue;
        }
        let without = notes.no_details.get(sys.folder);
        if req.details_only && without.is_none() {
            continue;
        }
        let mut games = scan::scan(&dir);
        games.sort_by(|a, b| by_file(&a.key, &b.key));
        if let Some(keys) = without.filter(|_| req.details_only) {
            let gone = keys.iter().filter(|k| !games.iter().any(|g| g.key == **k));
            out.gone.extend(gone.map(|k| GameId { folder: sys.folder.into(), key: k.clone() }));
            games.retain(|g| keys.contains(&g.key));
        }
        for g in games {
            if req.keys.as_ref().is_some_and(|keys| !keys.contains(&g.key))
                || from.is_some_and(|(at, key)| i == at && by_file(&g.key, key).is_lt())
            {
                continue;
            }
            // a cart that is its own picture misses none
            if req.missing_only && g.own_picture {
                out.own += 1;
            } else if req.missing_only && g.has_label {
                out.skipped += 1;
            } else {
                out.tasks.push(Task { n, folder: sys.folder.into(), game: g });
                n += 1;
            }
        }
    }
    out
}

fn finish(app: &AppHandle, fin: Finished) {
    let _ = app.emit("scrape-finished", fin);
}

/// The scrape ended without a word of its own.
pub fn broke_off(app: &AppHandle) {
    let message = Some("The scrape ended because of a mistake in the app. What was found is on the card.".into());
    finish(app, Finished { message, cancelled: true, ..Default::default() });
}

/// Ask ScreenScraper about the user's account, for the pace and the number
/// of requests at a time that it allows. How many those are; Err: the
/// account is refused (Fatal), none of the sources answers (Down). `alone`:
/// there is nobody else to begin with.
async fn sign_in(client: &Client, free: &FreeArt, settings: &Settings, on: &[&str], alone: bool) -> Result<u32, SsError> {
    // without an account: one request after the other
    client.set_rate(0, 1);
    if !client.signed_in() {
        return Ok(1);
    }
    // it is patient with a server that does not answer: is there any?
    let asked = async { if alone { client.user_info().await } else { client.user_info_brief().await } };
    tokio::pin!(asked);
    let account = tokio::select! {
        a = &mut asked => a,
        yes = async {
            tokio::time::sleep(Duration::from_secs(8)).await;
            online(free, Some(client)).await
        } => if yes { asked.await } else { return Err(SsError::Down(nobody(on, false).end)) },
    };
    let u = match account {
        Ok(u) => u,
        Err(e @ SsError::Fatal(_)) => return Err(e),
        Err(SsError::Down(_)) if !online(free, Some(client)).await => return Err(SsError::Down(nobody(on, false).end)),
        Err(_) => return Ok(1),
    };
    if u.max_requests_per_day > 0 && u.requests_today >= u.max_requests_per_day {
        return Err(SsError::Fatal("Your ScreenScraper quota for today is used up. Try again tomorrow.".into()));
    }
    let threads = if settings.threads > 0 { settings.threads.min(u.max_threads) } else { u.max_threads }.clamp(1, 8);
    client.set_rate(u.max_requests_per_min, threads);
    Ok(threads)
}

pub async fn run(
    app: AppHandle,
    card: PathBuf,
    cache: PathBuf,
    settings: Settings,
    client: Option<Client>,
    req: ScrapeRequest,
    cancel: Arc<AtomicBool>,
) {
    let _awake = Awake::new();
    let (card2, req2) = (card.clone(), req.clone());
    let listed = tokio::task::spawn_blocking(move || {
        let there = card2.join("roms").is_dir();
        let notes = settle(&card2);
        let listed = if there { tasks(&card2, &req2, &notes) } else { Listed::default() };
        // before a hundred games are looked up in vain
        let trouble = if there { card::unreadable(&card2) } else { card::trouble(&card2, None) };
        let trouble = trouble.or_else(|| (!listed.tasks.is_empty()).then(|| card::trouble(&card2, None)).flatten());
        (listed, notes, trouble)
    });
    let Ok((Listed { tasks: list, skipped, own, gone }, notes, trouble)) = listed.await else {
        let _ = app.emit("scrape-started", serde_json::json!({ "total": 0 }));
        let message = Some("The games on the SD card could not be read".into());
        return finish(&app, Finished { message, cancelled: true, ..Default::default() });
    };
    let total = list.len();
    let _ = app.emit("scrape-started", serde_json::json!({ "total": total }));
    let mut fin = Finished { skipped, own, total, ..Default::default() };
    // it ends before its first game: START offers what it did before
    let from = req.from.clone();
    let give_up = |mut fin: Finished, why: Option<String>| {
        fin.cancelled = true;
        fin.message = why;
        fin.next = from.clone();
        fin.noted = true;
        fin.leave(&list.iter().collect::<Vec<_>>());
        finish(&app, fin);
    };
    if trouble.is_some() {
        return give_up(fin, trouble);
    }
    let free = match FreeArt::new(&cache, &settings.sources, cancel.clone()) {
        Ok(f) => f,
        Err(e) => return give_up(fin, Some(e)),
    };
    let only_ss = free.is_empty() || req.details_only;
    let on: Vec<&'static str> = freeart::SOURCES
        .iter()
        .map(|(id, _)| *id)
        .filter(|id| settings.sources.iter().any(|s| s == id))
        .filter(|id| if *id == "ss" { client.is_some() } else { !req.details_only })
        .collect();
    // (a download tells of every piece that comes in: said when it reads
    // differently)
    let last = Mutex::new(String::new());
    let say = |m: String| {
        let mut last = last.lock().unwrap();
        if *last != m {
            let _ = app.emit("scrape-status", serde_json::json!({ "message": m }));
            *last = m;
        }
    };
    // the cheats: libretro-database's files into the card's cheats/<system>/,
    // named after the game files. They need no picture source and are copied
    // even when every sticker is there already.
    if settings.cheats && !req.details_only {
        let limit = settings.hash_limit_mb.saturating_mul(1 << 20);
        match freeart::cheats::copy(&free, &cache, &card, &req, limit, &say, &cancel).await {
            Ok(a) => {
                fin.cheats = a.games;
                fin.warnings.extend(a.warnings);
            }
            Err(_) if cancel.load(Ordering::SeqCst) => return give_up(fin, None),
            Err(why) => fin.warnings.push(why),
        }
        say(String::new());
    }
    if total == 0 {
        fin.message = Some(match () {
            _ if req.details_only => "No names and details are missing".into(),
            _ if skipped + own > 0 => "Every game already has a sticker".into(),
            _ if req.from.is_some() => "No games are left".into(),
            _ => "No games to scrape".into(),
        });
        let _ = tokio::task::spawn_blocking(move || {
            Notes::change(&card, |n| {
                forget(n, gone);
                if req.every_game_again() {
                    n.finished(&req.folders);
                }
            })
        })
        .await;
        return finish(&app, fin);
    }
    if on.is_empty() {
        return give_up(fin, Some(ALL_OFF.into()));
    }

    let mut at_once = 1;
    let mut refused = None;
    if let Some(client) = &client {
        say("ScreenScraper: looking up your account...".into());
        match sign_in(client, &free, &settings, &on, only_ss).await {
            Ok(n) => at_once = n,
            Err(SsError::Fatal(why)) if !only_ss => refused = Some(why),
            Err(e) => return give_up(fin, Some(e.to_string())),
        }
    }

    // the databases the free sources match against, before the games
    if !only_ss {
        let mut folders: Vec<String> = list.iter().map(|t| t.folder.clone()).collect();
        folders.dedup();
        let failed = free.prepare(&folders, req.downloads(), &say, &cancel).await;
        if cancel.load(Ordering::SeqCst) {
            return give_up(fin, None);
        }
        if !failed.is_empty() && !online(&free, client.as_ref()).await {
            return give_up(fin, Some(nobody(&on, false).end));
        }
        fin.warnings.extend(failed);
    }
    // nobody is left to ask (LaunchBox alone, without its database): that is
    // no "not found" for every game
    if on.iter().all(|s| if *s == "ss" { refused.is_some() } else { free.asks(s) == Asks::Never }) {
        let why = refused.unwrap_or_else(|| match on[..] {
            ["thegamesdb"] if req.keys.is_some() => {
                "TheGamesDB's database is not on this computer yet: it is downloaded when you scrape a whole system.".into()
            }
            _ => nobody(&on, true).end,
        });
        return give_up(fin, Some(why));
    }
    say(String::new());

    // one game at a time for each request ScreenScraper takes at a time; the
    // free sources take more, and the ones that wait for it do not hold them
    // up
    let threads = match settings.threads {
        _ if only_ss => at_once,
        0 => 4,
        n => n.min(8),
    };
    let open = Open { waiting: list.into(), asked: gone.into_iter().map(|id| (id, true)).collect(), ..Default::default() };
    let ctx = Arc::new(Ctx {
        app: app.clone(),
        card,
        req,
        client,
        ss_off: AtomicBool::new(false),
        ss_paused: AtomicBool::new(false),
        heard: Default::default(),
        lasting: Default::default(),
        free,
        on,
        settings,
        cancel: cancel.clone(),
        notes,
        open: Mutex::new(open),
        saved: Mutex::new(None),
        noted: AtomicBool::new(false),
        lists: Default::default(),
        internet: Default::default(),
        done: AtomicUsize::new(0),
        total,
        result: Mutex::new(fin),
        fatal: Mutex::new(None),
        by_source: Default::default(),
        missed: Default::default(),
        without_ss: AtomicUsize::new(0),
        reasons: Default::default(),
    });
    if let Some(why) = refused {
        let _ = ctx.ss_refused(why);
    }
    ctx.watch_ss();
    if ctx.client.is_some() {
        write_notes(&ctx, false).await;
    }
    let began = Instant::now();
    let mut handles = Vec::new();
    for _ in 0..threads {
        handles.push(tauri::async_runtime::spawn(worker(ctx.clone())));
    }
    for h in handles {
        let _ = h.await;
    }
    // nobody ever answered: with these the scrape goes on another time, or
    // they were all there is
    if ctx.stopped() {
        ctx.open.lock().unwrap().back_from_aside();
    }
    let aside = std::mem::take(&mut ctx.open.lock().unwrap().aside);
    for (t, out) in aside {
        done(&ctx, &t, out, None);
    }
    if !ctx.stopped() && !ctx.open.lock().unwrap().later.is_empty() {
        save(&ctx, false).await;
        once_more(&ctx, threads, began).await;
    }
    save(&ctx, true).await;

    let mut fin = ctx.result.lock().unwrap().clone();
    let by = |m: &Mutex<HashMap<&'static str, usize>>| -> Vec<(&'static str, usize)> {
        let m = m.lock().unwrap();
        freeart::SOURCES.iter().filter_map(|(id, _)| m.get(id).filter(|n| **n > 0).map(|n| (*id, *n))).collect()
    };
    fin.by_source = by(&ctx.by_source).into_iter().map(|(id, n)| (freeart::source_name(id).to_string(), n)).collect();
    let missed = by(&ctx.missed);
    for (id, _) in freeart::SOURCES {
        let next_best = missed.iter().find(|(m, _)| m == id).map_or(0, |(_, n)| *n);
        let n = if *id == "ss" { ctx.without_ss.load(Ordering::SeqCst) } else { next_best };
        // (one that could not be asked at all was told of already)
        if n > 0 && ctx.asks(id) != Asks::Never {
            fin.warnings.push(did_not_answer(id, n, next_best));
        }
    }
    fin.warnings.extend(ctx.lists.lock().await.warnings());
    let mut reasons: Vec<(String, usize)> = ctx.reasons.lock().unwrap().drain().filter(|(_, n)| *n > 0).collect();
    reasons.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    reasons.truncate(3);
    fin.reasons = reasons;
    // stopped early: what was not reached (the systems in scrape order). It
    // goes on there, or at a game whose details could not be saved.
    let open = ctx.open.lock().unwrap();
    fin.leave(&open.waiting.iter().collect::<Vec<_>>());
    fin.noted = ctx.noted.load(Ordering::SeqCst);
    if fin.left > 0 {
        let done = ctx.done.load(Ordering::SeqCst) > 0;
        fin.next = open.place().filter(|_| done).map_or(from, |(at, _)| Some(at)).filter(|_| fin.noted);
    }
    drop(open);
    // (while it only asked once more, every game was done)
    fin.cancelled = fin.left > 0 && cancel.load(Ordering::SeqCst);
    fin.message = ctx.fatal.lock().unwrap().take();
    finish(&app, fin);
}

/// The source did not answer for `n` games, and these of them got the next best
/// picture.
fn did_not_answer(source: &str, n: usize, next_best: usize) -> String {
    let what = format!("{} did not answer for {}", freeart::source_name(source), games(n));
    match next_best {
        0 => what,
        1 if n == 1 => format!("{what}: it got the next best picture"),
        _ if next_best >= n => format!("{what}: they got the next best picture"),
        _ => format!("{what}: {} of them got the next best picture", num(next_best)),
    }
}

/// These games are not without names and details any more.
fn forget(n: &mut Notes, games: Vec<GameId>) {
    for g in games {
        if let Some(keys) = n.no_details.get_mut(&g.folder) {
            keys.remove(&g.key);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn many_systems_are_counted() {
        let of = |n: usize| ["NES", "SNES", "Game Boy", "Mega Drive", "PlayStation", "Arcade"][..n].iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(some_of(&of(1)), "NES");
        assert_eq!(some_of(&of(4)), "NES, SNES, Game Boy, Mega Drive");
        assert_eq!(some_of(&of(5)), "NES, SNES, Game Boy and 2 more systems");
        let mut lists = Lists::default();
        lists.notes.insert(Note::Mended, of(6));
        assert_eq!(
            lists.warnings(),
            ["The game list of NES, SNES, Game Boy and 3 more systems was damaged. It was mended, and a copy is in system/x7-scraper/backup"]
        );
        assert_eq!([0, 12, 999, 1000, 23456, 1234567].map(num), ["0", "12", "999", "1,000", "23,456", "1,234,567"]);
        assert_eq!(waiting_for(&["launchbox"]), "waiting for LaunchBox");
        assert_eq!(waiting_for(&["launchbox", "ss"]), "waiting for the sources");
    }

    #[test]
    fn sticker_order() {
        use Want::*;
        let sys = |f| systems::by_folder(f).unwrap();
        assert_eq!(wants("label-box", sys("snes")), [Label, Box]);
        assert_eq!(wants("label", sys("snes")), [Label]);
        assert_eq!(wants("box-label", sys("snes")), [Box, Label]);
        for board in ["fbneo", "mame"] {
            for setting in ["label-box", "box-label", "label"] {
                assert_eq!(wants(setting, sys(board)), [Title, Play]);
            }
        }
        assert_eq!(wants("box-label", sys("neogeo")), [Box, Label, Title]);
        // "Label only": no box fronts from anywhere
        assert_eq!(wants("label", sys("neogeo")), [Label, Title]);
        // OpenBOR's games go on the arcade board
        assert_eq!(wants("box-label", sys("openbor")), [Title, Play]);
        // a screen for a sticker: what the game shows, the box last
        for screen in ["gw", "arduboy", "pocketstation", "j2me", "tic80", "lowresnx", "chip8", "vaporspec"] {
            assert_eq!(wants("label-box", sys(screen)), [Title, Play, Box], "{screen}");
            assert_eq!(wants("box-label", sys(screen)), [Title, Play, Box], "{screen}");
            assert_eq!(wants("label", sys(screen)), [Title, Play], "{screen}");
            assert_eq!(shows_as(Title, sys(screen)), Shows::Screen);
            assert_eq!(shows_as(Play, sys(screen)), Shows::Screen);
        }
        // a computer's disk or cassette: its label, its box, and the title
        // screen for want of both, cut to the label
        for computer in ["c64", "vic20", "amiga600", "atari800", "atarist", "zx81", "thomson", "pc88", "x1", "dos", "scummvm"] {
            assert_eq!(wants("label-box", sys(computer)), [Label, Box, Title, Play], "{computer}");
            assert_eq!(wants("label", sys(computer)), [Label, Title, Play], "{computer}");
            assert_eq!(shows_as(Title, sys(computer)), Shows::Box);
            assert_eq!(shows_as(Play, sys(computer)), Shows::Box);
            assert_eq!(shows_as(Label, sys(computer)), Shows::Label);
        }
        // the new cartridge and disc systems: as every console's
        for label in ["supergrafx", "pcfx", "channelf", "supervision", "pico8"] {
            assert_eq!(wants("label-box", sys(label)), [Label, Box], "{label}");
        }
        // the title screen of an arcade game stays whole
        assert_eq!(shows_as(Title, sys("neogeo")), Shows::Screen);
        assert_eq!(shows_as(Title, sys("mame")), Shows::Screen);
        assert_eq!(shows_as(Box, sys("gw")), Shows::Box);
    }

    #[test]
    fn source_order() {
        use Want::*;
        let of = |setting: &str, f: &str| plan(setting, systems::by_folder(f).unwrap());
        // LaunchBox first, then libretro, then ScreenScraper: a source's
        // label, else its box front, before the next source is asked
        let cart = [(Label, "launchbox"), (Box, "launchbox"), (Box, "libretro"), (Label, "ss"), (Box, "ss"), (Box, "thegamesdb")];
        assert_eq!(of("label-box", "nes"), cart);
        assert_eq!(of("label", "nes"), [(Label, "launchbox"), (Label, "ss")]);
        // a box front from anywhere before any label
        assert_eq!(
            of("box-label", "nes"),
            [(Box, "launchbox"), (Box, "libretro"), (Box, "ss"), (Box, "thegamesdb"), (Label, "launchbox"), (Label, "ss")]
        );
        // for want of both, the title screen: neogeo's from ScreenScraper
        assert_eq!(of("label-box", "neogeo")[..6], cart);
        assert_eq!(of("label-box", "neogeo")[6..], [(Title, "ss")]);
        // every source's title screen before any picture of the game
        let screens =
            [(Title, "launchbox"), (Title, "libretro"), (Title, "ss"), (Play, "launchbox"), (Play, "libretro"), (Play, "ss")];
        assert_eq!(of("label-box", "c64")[6..], screens);
        assert_eq!(of("label-box", "mame"), screens);
        let gw = of("label-box", "gw");
        assert_eq!(gw[..6], screens);
        assert_eq!(gw[6..], [(Box, "launchbox"), (Box, "libretro"), (Box, "ss"), (Box, "thegamesdb")]);
    }

    fn every() -> ScrapeRequest {
        ScrapeRequest {
            folders: vec![],
            keys: None,
            missing_only: false,
            details_only: false,
            game_id: None,
            game_system: None,
            from: None,
        }
    }

    #[test]
    fn a_sticker_in_a_folder_that_was_one_game() {
        let dir = std::env::temp_dir().join(format!("x7put-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let has = |key: &str| std::fs::read(scan::label_path(&dir, key)).ok();
        assert!(put_sticker(&dir, "a.sfc", None, b"1").is_err() && !dir.exists());
        std::fs::create_dir_all(&dir).unwrap();
        put_sticker(&dir, "Action", None, b"1").unwrap();
        put_sticker(&dir, "Action/Contra.sfc", Some("Action"), b"2").unwrap();
        assert_eq!((has("Action"), has("Action/Contra.sfc").as_deref()), (None, Some(&b"2"[..])));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn what_a_scrape_leaves_out() {
        use std::fs;
        let card = std::env::temp_dir().join(format!("x7tasks-{}", std::process::id()));
        let _ = fs::remove_dir_all(&card);
        let roms = card.join("roms");
        for sys in ["pico8", "nes"] {
            fs::create_dir_all(roms.join(sys).join("media/x7")).unwrap();
        }
        fs::write(roms.join("pico8/celeste.p8.png"), "x").unwrap();
        fs::write(roms.join("pico8/Jelpi (demo).p8"), "x").unwrap();
        fs::write(roms.join("nes/Has one.nes"), "x").unwrap();
        fs::write(roms.join("nes/Has none.nes"), "x").unwrap();
        // a sticker of one pixel
        let mut sticker = b"X7L1".to_vec();
        sticker.extend([1, 0, 1, 0, 0, 0]);
        fs::write(scan::label_path(&roms.join("nes"), "Has one.nes"), sticker).unwrap();
        let none = Notes::default();
        let listed = |req: &ScrapeRequest| {
            let l = tasks(&card, req, &none);
            (l.tasks, l.skipped, l.own)
        };
        let keys = |t: &[Task]| t.iter().map(|t| format!("{}/{}", t.folder, t.game.key)).collect::<Vec<_>>();
        let at = |folder: &str, key: &str| Some(GameId { folder: folder.into(), key: key.into() });
        // the missing stickers only: the game that has one is left out, and
        // so is the cart that is its own picture, counted apart
        let (list, skipped, own) = listed(&ScrapeRequest { missing_only: true, ..every() });
        assert_eq!(keys(&list), ["nes/Has none.nes", "pico8/Jelpi (demo).p8"]);
        assert_eq!((skipped, own), (1, 1));
        // every game: the cart too, for its name and details
        let (list, skipped, own) = listed(&every());
        assert_eq!(keys(&list), ["nes/Has none.nes", "nes/Has one.nes", "pico8/celeste.p8.png", "pico8/Jelpi (demo).p8"]);
        assert_eq!((skipped, own), (0, 0));
        // by their files, whatever the game list calls them
        fs::write(
            roms.join("nes/gamelist.xml"),
            "<gameList><game><path>./Has one.nes</path><name>1 A new name</name></game></gameList>",
        )
        .unwrap();
        assert_eq!(keys(&listed(&every()).0), keys(&list));
        // stopped with the games of two workers given back: the next scrape
        // goes on at the first of them
        let mut fin = Finished::default();
        fin.leave(&[&list[2], &list[1], &list[3]]);
        assert_eq!((fin.left, fin.left_systems.len()), (3, 2));
        let open = Open { waiting: [2, 1, 3].map(|i| list[i].clone()).into(), ..Default::default() };
        let from = open.place().map(|(from, _)| from);
        assert_eq!(from, at("nes", "Has one.nes"));
        let rest = |from| keys(&listed(&ScrapeRequest { from, ..every() }).0);
        assert_eq!(rest(from), keys(&list[1..]));
        // that game or its system is gone from the card: where it was
        assert_eq!(rest(at("nes", "Has nothing.nes")), keys(&list[1..]));
        assert_eq!(rest(at("nes", "Z.nes")), keys(&list[2..]));
        assert_eq!(rest(at("snes", "A.sfc")), keys(&list[2..]));
        assert_eq!(rest(at("vaporspec", "a")).len(), 0);
        // no such system any more: all of them
        assert_eq!(rest(at("gone", "a")).len(), 4);
        // stopped by 0.6.0, whose list had Game & Watch near its end
        fs::create_dir_all(roms.join("gw")).unwrap();
        fs::write(roms.join("gw/Ball.mgw"), b"x").unwrap();
        assert_eq!(rest(at("pico8", "Jelpi (demo).p8")), ["pico8/Jelpi (demo).p8", "gw/Ball.mgw"]);
        fs::remove_dir_all(roms.join("gw")).unwrap();
        // the systems in the card's order, each once
        let two = vec!["pico8".to_string(), "nes".to_string(), "nes".to_string()];
        assert_eq!(keys(&listed(&ScrapeRequest { folders: two, ..every() }).0), keys(&list));
        // only the details: the games of the notes that are still there
        let mut notes = Notes::default();
        for (f, k) in [("nes", "Has one.nes"), ("nes", "Gone.nes"), ("snes", "a.sfc"), ("pico8", "celeste.p8.png")] {
            notes.no_details.entry(f.into()).or_default().insert(k.into());
        }
        let l = tasks(&card, &ScrapeRequest { details_only: true, ..every() }, &notes);
        assert_eq!(keys(&l.tasks), ["nes/Has one.nes", "pico8/celeste.p8.png"]);
        assert_eq!((l.skipped, l.own, l.gone), (0, 0, vec![at("nes", "Gone.nes").unwrap()]));
        let _ = fs::remove_dir_all(&card);
    }

    #[test]
    fn label_regions() {
        let media = |r: &str| serde_json::json!({"type": "support-texture", "url": format!("https://x/{r}"), "region": r});
        let j = serde_json::json!({ "medias": [media("jp"), media("eu"), media("us")] });
        let order: Vec<String> = ["jp", "us"].map(String::from).to_vec();
        let of = |f| ss_pictures(&j, Want::Label, systems::by_folder(f).unwrap(), &order);
        assert_eq!(of("snes"), ["https://x/jp", "https://x/us", "https://x/eu"]);
        // the Famicom's label only when there is no Game Pak's
        assert_eq!(of("nes")[0], "https://x/us");
        assert!(ss_pictures(&j, Want::Box, systems::by_folder("nes").unwrap(), &order).is_empty());
    }

    #[test]
    fn the_best_sticker() {
        let s = |loss| Sticker { data: vec![], loss };
        let mut p = Pick::default();
        // a label that is cut too much: another one is looked for
        assert!(!p.offer(Want::Label, s(0.7), "ss", false));
        assert!(!p.offer(Want::Label, s(0.8), "launchbox", false));
        assert_eq!(p.0.as_ref().map(|b| b.1), Some("ss"));
        // a box front ends the search, and is used when it is cut less
        assert!(p.offer(Want::Box, s(0.75), "libretro", false));
        assert_eq!(p.0.as_ref().map(|b| b.1), Some("ss"));
        assert!(p.offer(Want::Box, s(0.2), "libretro", false));
        assert_eq!(p.0.as_ref().map(|b| b.1), Some("libretro"));
        assert!(Pick::default().offer(Want::Label, s(0.1), "ss", false));
    }

    #[test]
    fn stems() {
        let g = |key: &str, sub: bool| Game {
            key: key.into(),
            rel: key.into(),
            sub_folder: sub,
            ..Default::default()
        };
        assert_eq!(file_stem(&g("Tetris (World).gb", false)), "Tetris (World)");
        assert_eq!(file_stem(&g("Final Fantasy VII (USA)", true)), "Final Fantasy VII (USA)");
        assert_eq!(file_stem(&g("sf2.zip", false)), "sf2");
        assert_eq!(file_stem(&g("celeste.p8.png", false)), "celeste");
        assert_eq!(file_stem(&g("celeste.p8", false)), "celeste");
        // in a folder of games: the game's own name; a folder's dots stay
        assert_eq!(file_stem(&g("Puzzle/Tetris (World).gb", false)), "Tetris (World)");
        assert_eq!(file_stem(&g("Puzzle/Dr. Mario (USA)", true)), "Dr. Mario (USA)");
        assert_eq!(file_stem(&g("Doom (USA).pc", true)), "Doom (USA)");
    }
    #[test]
    fn where_a_scrape_goes_on() {
        let task = |n: usize| Task {
            n,
            folder: "nes".into(),
            game: Game { key: format!("{n}.nes"), rel: format!("{n}.nes"), ..Default::default() },
        };
        let mut open = Open { waiting: (0..5).map(task).collect(), ..Default::default() };
        let place = |o: &Open| o.place().map(|(id, left)| (id.key, left));
        assert_eq!(place(&open), Some(("0.nes".into(), 5)));
        // three at work, the last one is ready first
        let mut next = || open.next(true).unwrap();
        let (a, b, c) = (next(), next(), next());
        open.put_down(&c);
        assert_eq!(place(&open), Some(("0.nes".into(), 4)));
        // the first is ready too, but its details are not on the card
        open.put_down(&a);
        let meta = GameMeta { key: a.game.key.clone(), ..Default::default() };
        open.unsaved.entry("nes".into()).or_default().push((a.n, meta));
        assert_eq!(place(&open), Some(("0.nes".into(), 3)));
        open.unsaved.clear();
        assert_eq!(place(&open), Some(("1.nes".into(), 3)));
        // stopped: given back
        open.put_back(b);
        assert_eq!(place(&open), Some(("1.nes".into(), 3)));
        assert_eq!(open.next(true).unwrap().n, 1);
        open.put_down(&task(1));
        while let Some(t) = open.next(true) {
            open.put_down(&t);
        }
        assert_eq!(place(&open), None);
        // nobody answers yet: these are not done either, and the next ones
        // again once somebody does
        let mut open = Open { waiting: (0..5).map(task).collect(), ..Default::default() };
        for _ in 0..2 {
            let t = open.next(false).unwrap();
            open.aside.push((t, Outcome::error("no answer")));
        }
        assert_eq!(place(&open), Some(("0.nes".into(), 5)));
        assert_eq!(open.next(false).unwrap().n, 2);
        assert_eq!([open.next(true).unwrap().n, open.next(true).unwrap().n, open.next(true).unwrap().n], [0, 1, 3]);
        assert_eq!(place(&open), Some(("0.nes".into(), 5)));
    }

    #[test]
    fn a_scrape_that_is_cut_off() {
        use std::fs;
        let game = |folder: &str, n: usize, has_label| Task {
            n,
            folder: folder.into(),
            game: Game { key: format!("{n}.x"), rel: format!("{n}.x"), has_label, ..Default::default() },
        };
        // at work on the first two; the third is done, without its details on
        // the card; the fourth has had a sticker all along
        let waiting = [("nes", false), ("nes", true), ("nes", false), ("snes", true), ("snes", false)];
        let list = waiting.iter().enumerate().map(|(n, (folder, label))| game(folder, n, *label));
        let mut open = Open { waiting: list.collect(), ..Default::default() };
        let (_, _, c) = (open.next(true), open.next(true), open.next(true).unwrap());
        open.put_down(&c);
        let meta = GameMeta { key: c.game.key.clone(), ..Default::default() };
        open.unsaved.entry("nes".into()).or_default().push((c.n, meta));
        let pending = open.pending();
        let all: Vec<String> = pending.iter().flat_map(|(f, keys)| keys.iter().map(move |k| format!("{f}/{k}"))).collect();
        assert_eq!(all, ["nes/0.x", "nes/1.x", "nes/2.x", "snes/4.x"]);
        // no more of the waiting ones than it gets done until the next note
        let open = Open { waiting: (0..5000).map(|n| game("nes", n, false)).collect(), ..Default::default() };
        assert_eq!(open.pending()["nes"].len(), AHEAD);

        // the card, looked at the next time: a sticker and no name, a sticker
        // and a name, no sticker (not reached), and one that is not noted
        let card = std::env::temp_dir().join(format!("x7settle-{}", std::process::id()));
        let _ = fs::remove_dir_all(&card);
        let nes = card.join("roms/nes");
        fs::create_dir_all(nes.join("media/x7")).unwrap();
        let mut sticker = b"X7L1".to_vec();
        sticker.extend([1, 0, 1, 0, 0, 0]);
        for (name, label) in [("Cut off", true), ("Named", true), ("Not reached", false), ("Older", true)] {
            fs::write(nes.join(format!("{name}.nes")), "x").unwrap();
            if label {
                fs::write(scan::label_path(&nes, &format!("{name}.nes")), &sticker).unwrap();
            }
        }
        fs::write(
            nes.join("gamelist.xml"),
            "<gameList><game><path>./Named.nes</path><name>Named</name></game></gameList>",
        )
        .unwrap();
        assert_eq!(settle(&card), Notes::default());
        Notes::change(&card, |n| {
            let keys = ["Cut off.nes", "Named.nes", "Not reached.nes", "Gone.nes"].map(String::from);
            n.pending.insert("nes".into(), keys.into());
            n.pending.insert("../nes".into(), ["Older.nes".to_string()].into());
        })
        .unwrap();
        let notes = settle(&card);
        assert_eq!(notes.no_details, [("nes".to_string(), ["Cut off.nes".to_string()].into())].into());
        assert!(notes.pending.is_empty());
        // and so it is on the card
        assert_eq!(Notes::load(&card), notes);
        let _ = fs::remove_dir_all(&card);
    }

    #[test]
    fn stopped_in_the_middle_of_a_game() {
        let of = |what: What, asked| cut_off(&Outcome { what, asked, ..Outcome::error("") });
        assert!(of(What::Stopped, None) && of(What::Error("stopped".into()), Some(true)));
        // a cart that did not get its details yet; one that did, or has none to get
        assert!(of(What::Own, Some(false)) && !of(What::Own, Some(true)) && !of(What::Own, None));
        assert!(!of(What::Sticker("libretro"), Some(false)));
    }

    #[test]
    fn tried_once_more() {
        let got = |what: What, missed: Option<&'static str>, asked: bool| Outcome {
            what,
            label: Some(vec![1]),
            missed,
            asked: Some(asked),
            ..Outcome::error("")
        };
        let what = |o: &Outcome| match &o.what {
            What::Sticker(from) => from.to_string(),
            What::Error(why) => why.clone(),
            What::NotFound => "not found".into(),
            _ => "other".into(),
        };
        // a source that did not answer may have more, and ScreenScraper the
        // details
        let box_front = got(What::Sticker("libretro"), Some("launchbox"), false).brief();
        assert!(box_front.label.is_none());
        assert_eq!(box_front.owing().collect::<Vec<_>>(), ["launchbox", "ss"]);
        assert_eq!(got(What::NotFound, None, true).owing().count(), 0);
        // the better one, and the same one when it is now known to be the best
        let o = got(What::Sticker("launchbox"), None, true).or(&box_front).unwrap();
        assert!(what(&o) == "launchbox" && o.label.is_some() && o.owing().count() == 0);
        assert!(got(What::Sticker("libretro"), None, false).or(&box_front).unwrap().missed.is_none());
        // no answer again, or nothing found now: what it has stays, and gets
        // the details if they came
        assert!(got(What::Kept("no answer".into()), Some("launchbox"), false).or(&box_front).is_none());
        assert!(got(What::NotFound, None, false).or(&box_front).is_none());
        let o = got(What::Kept("no answer".into()), Some("launchbox"), true).or(&box_front).unwrap();
        assert!(what(&o) == "libretro" && o.label.is_none() && o.missed == Some("launchbox") && o.asked == Some(true));
        // it had nothing: what there is to say now
        let nothing = got(What::Error("no answer".into()), Some("launchbox"), true).brief();
        assert_eq!(what(&got(What::NotFound, None, true).or(&nothing).unwrap()), "not found");
        assert!(got(What::Error("again".into()), Some("launchbox"), true).or(&nothing).is_none());
        assert!(got(What::Stopped, None, true).or(&nothing).is_none());
    }

    #[test]
    fn the_right_game_of_a_search() {
        let hit = |title: &str, stem: &str, found: &[&[&str]]| {
            let games: Vec<Vec<String>> = found.iter().map(|g| g.iter().map(|n| n.to_string()).collect()).collect();
            same_game(title, changed(stem), &games)
        };
        // the same title under any of a game's names, wherever it is listed
        assert_eq!(hit("1942", "1942 (USA)", &[&["1943: The Battle of Midway"], &["1942"]]), Some((1, false)));
        assert_eq!(hit("Rockman 2", "", &[&["Mega Man 2", "Rockman 2: Dr. Wily no Nazo", "Rockman 2"]]), Some((0, false)));
        assert_eq!(hit("Legend of Zelda, The", "", &[&["The Legend of Zelda"]]), Some((0, false)));
        assert_eq!(hit("Final Fantasy 3", "", &[&["Final Fantasy II"], &["Final Fantasy III"]]), Some((1, false)));
        assert_eq!(hit("Final Fantasy V", "", &[&["Final Fantasy 5"]]), Some((0, false)));
        assert_eq!(hit("Super_Mario_Bros._3", "", &[&["Super Mario Bros. 3"]]), Some((0, false)));
        // its first hit for something it does not have
        assert_eq!(hit("My Own Homebrew", "", &[&["Home Alone"], &["Home Alone 2: Lost in New York"]]), None);
        assert_eq!(hit("Mega Man X", "", &[&["Mega Man 10"]]), None);
        // only like it: with a subtitle, when there is only one such game
        assert_eq!(hit("Wario Land", "", &[&["Wario Land II"], &["Wario Land: Super Mario Land 3"]]), Some((1, true)));
        let castles: &[&[&str]] = &[&["Castlevania: Aria of Sorrow"], &["Castlevania: Harmony of Dissonance"]];
        assert_eq!(hit("Castlevania", "", castles), None);
        assert_eq!(hit("Sonic", "", &[&["Sonic the Hedgehog"], &["Sonic the Hedgehog 2"]]), Some((0, true)));
        assert_eq!(hit("Sonic", "", &[&["Sonic the Hedgehog 2"]]), None);
        assert_eq!(hit("Final Fantasy", "", &[&["Final Fantasy VII"]]), None);
        // the file has one, ScreenScraper does not
        assert_eq!(hit("Turrican II - The Final Fight", "Turrican II - The Final Fight", &[&["Turrican II"]]), Some((0, true)));
        assert_eq!(hit("Super Mario Bros 3 - Mix", "Super Mario Bros 3 - Mix (Hack)", &[&["Super Mario Bros. 3"]]), None);
        assert_eq!(hit("Super Mario Bros 3 Mix", "", &[&["Super Mario Bros. 3"]]), None);
        // which disc it is, is no part of the title, and no number after it
        let kill: &[&[&str]] = &[&["Duke Nukem: Total Meltdown"], &["Duke Nukem: Time to Kill"]];
        assert_eq!(hit("Duke Nukem - Time to Kill - Disc 1", "", kill), Some((1, false)));
        assert_eq!(hit("Final Fantasy VII CD1", "", &[&["Final Fantasy"], &["Final Fantasy VII"]]), Some((1, false)));
        assert_eq!(hit("Command & Conquer CD 2", "", &[&["Command & Conquer: Red Alert"]]), Some((0, true)));
        // two titles in one, two scripts, a Pokémon game's whole name
        assert_eq!(hit("Samurai Shodown ~ Samurai Spirits", "", &[&["Samurai Spirits"]]), Some((0, false)));
        assert_eq!(hit("魂斗罗 Contra", "", &[&["Contra III"], &["Contra"]]), Some((1, false)));
        let leaf: &[&[&str]] = &[&["Pokemon: Leaf Green Edition"], &["Pokémon LeafGreen Version"]];
        assert_eq!(hit("Pokemon Leaf Green", "", leaf), Some((1, false)));
        assert_eq!(hit("Pokemon Yellow", "", &[&["Pokemon Yellow Version: Special Pikachu Edition"]]), Some((0, true)));
        // written another way: sure when one alone is called so
        assert_eq!(hit("Megaman 2", "", &[&["Mega Man"], &["Mega Man 2"]]), Some((1, false)));
        assert_eq!(hit("Super Mario Brothers", "", &[&["Super Mario Bros. 2"], &["Super Mario Bros."]]), Some((1, false)));
        assert_eq!(hit("Megaman", "", &[&["Mega Man"], &["Mega Man!"]]), None);
        // only like it without the "and"
        assert_eq!(hit("Ren Stimpy Show", "", &[&["The Ren & Stimpy Show"], &["Stimpy"]]), Some((0, true)));
        assert_eq!(hit("The Lion King", "", &[&["Lion and the King"], &["Disney's The Lion King"]]), Some((1, false)));
        // more than one may be meant: the one with a subtitle, or that goes on
        let ecco: &[&[&str]] = &[&["Ecco: The Tides of Time"], &["Ecco the Dolphin"]];
        assert_eq!(hit("Ecco", "", ecco), None);
        assert_eq!(hit("Ecco", "", &ecco[..1]), Some((0, true)));
        assert_eq!(hit("", "", &[&[""]]), None);
        assert_eq!(hit("作", "", &[&["戦"]]), None);
        assert!(changed("X (Beta 2)") && changed("X (Aftermarket) (Unl)") && !changed("Tetris (World) (Rev 1)"));
    }

    #[test]
    fn who_does_not_answer() {
        let n = nobody(&["launchbox", "ss"], false);
        assert!(n.wait.starts_with("No internet") && n.end.starts_with("No internet"));
        let n = nobody(&["ss"], false);
        assert!(n.wait.starts_with("ScreenScraper does not answer") && n.end.contains("internet"));
        assert_eq!(n.lasting, "waiting for ScreenScraper");
        let n = nobody(&["launchbox", "libretro", "ss"], true);
        assert_eq!(n.wait, "LaunchBox, libretro thumbnails and ScreenScraper do not answer: waiting for them to come back");
        assert_eq!(n.end, "LaunchBox, libretro thumbnails and ScreenScraper do not answer at the moment. Try again later.");
        assert_eq!(nobody(&["ss"], true).end, "ScreenScraper does not answer at the moment. Try again later.");
        // the best that one of them can do
        let (soon, late) = (Asks::Later(Duration::from_secs(5)), Asks::Later(Duration::from_secs(50)));
        assert_eq!([Asks::Never, soon, Asks::Now].into_iter().min(), Some(Asks::Now));
        assert_eq!([Asks::Never, late, soon].into_iter().min(), Some(soon));
        // and what the end says of a source that was silent now and then
        assert_eq!(did_not_answer("launchbox", 1, 1), "LaunchBox did not answer for 1 game: it got the next best picture");
        assert_eq!(did_not_answer("launchbox", 1200, 1200), "LaunchBox did not answer for 1,200 games: they got the next best picture");
        assert_eq!(did_not_answer("ss", 12, 0), "ScreenScraper did not answer for 12 games");
        assert_eq!(did_not_answer("ss", 12, 5), "ScreenScraper did not answer for 12 games: 5 of them got the next best picture");
    }

    #[test]
    fn what_the_answers_say() {
        let mut a = Answers::default();
        assert!(!a.silent && a.trouble.is_none());
        a.none("no answer".into());
        assert!(a.silent && a.missed.is_none());
        // somebody else answered: the internet is there
        a.came();
        assert!(!a.silent);
        a.no_picture("launchbox", NetError::Refused("no".into()));
        assert!(!a.silent && a.missed.is_none());
        // (it may refuse everything: that is no "it has none")
        let mut b = Answers::default();
        b.no_picture("launchbox", NetError::Denied("403".into()));
        assert!(!b.silent && b.missed == Some("launchbox") && b.trouble.as_deref() == Some("403"));
        a.no_picture("launchbox", NetError::Stopped);
        a.no_picture("libretro", NetError::Down("gone".into()));
        a.no_picture("thegamesdb", NetError::Down("gone".into()));
        assert!(a.silent && a.missed == Some("libretro") && a.trouble.as_deref() == Some("no answer"));
        // libretro's list is on this computer, and the one it needs from
        // GitHub is not to be had: that is nobody's answer
        a.no_picture("libretro", NetError::NoList("lists".into()));
        assert!(a.silent);
        let mut c = Answers::default();
        c.no_picture("libretro", NetError::NoList("lists".into()));
        assert!(!c.silent && c.missed.is_none() && c.trouble.as_deref() == Some("lists"));
    }
}
