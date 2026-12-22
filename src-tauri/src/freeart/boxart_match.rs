// SPDX-License-Identifier: GPL-3.0-or-later
//! Picks the box art for a game among the names a picture set has,
//! preferring an exact identification and refusing to guess (MainUI's
//! BoxArtMatch.kt): a title match must be the same title once case,
//! punctuation, accents and articles are ignored ("Legend of Zelda, The -
//! A Link to the Past" = "The Legend of Zelda: A Link to the Past"), never
//! "Super Mario Bros." for "Super Mario Bros. 3". Among same-title
//! pictures the dump's own region wins, then the user's region order;
//! betas, demos, hacks and the like only match their own kind.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use regex::Regex;
use unicode_normalization::char::is_combining_mark;
use unicode_normalization::UnicodeNormalization;

/// The region words of No-Intro / Redump names ("(USA, Europe)").
pub const REGIONS: &[&str] = &[
    "USA", "Europe", "Japan", "World", "Asia", "Korea", "China", "Taiwan", "Hong Kong", "Brazil",
    "Australia", "Canada", "France", "Germany", "Spain", "Italy", "Netherlands", "Sweden", "UK", "Russia",
    "Scandinavia", "Denmark", "Finland", "Norway", "Portugal", "Greece", "Poland", "Mexico", "Latin America",
];

static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\(([^()]*)\)").unwrap());
static UNWANTED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(Beta|Proto|Prototype|Demo|Sample|Kiosk|Promo|Pirate|Hack|Unl|Aftermarket|Alt|Bootleg|Debug|Program|Test|Possible Proto)\b").unwrap()
});
// ", The" before " - ", ": ", " (" or the end (the regex crate has no
// look-ahead: the follower is captured and put back)
static TRAILING_ARTICLE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i), (The|A|An)( - |: | \(|$)").unwrap());
static LEADING_ARTICLE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(The|A|An) ").unwrap());
static DISC: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^Disc \d+").unwrap());
static NON_ALNUM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^a-z0-9]+").unwrap());

fn is_region(s: &str) -> bool {
    REGIONS.contains(&s)
}

/// The libretro thumbnail file name for a game name: the characters
/// & * / : ` < > ? \ | become _.
pub fn thumb_name(name: &str) -> String {
    name.chars()
        .map(|c| if "&*/:`<>?\\|".contains(c) { '_' } else { c })
        .collect()
}

/// The (...) groups of a name, trimmed.
pub fn tags(name: &str) -> Vec<String> {
    TAG.captures_iter(name).map(|c| c[1].trim().to_string()).collect()
}

/// The region words of a name's tags, in order, each once.
pub fn regions(name: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for t in tags(name) {
        for w in t.split(',').map(str::trim) {
            if is_region(w) && !out.iter().any(|x| x == w) {
                out.push(w.to_string());
            }
        }
    }
    out
}

/// The title in small letters, without its (...) tags, accents and a leading
/// or trailing article.
fn words(name: &str) -> String {
    let t = name.split(" (").next().unwrap_or("");
    let t = t.split(" [").next().unwrap_or("").trim();
    let t = TRAILING_ARTICLE.replace_all(t, "$2");
    let t = LEADING_ARTICLE.replace(&t, "");
    // accents don't count ("Pokémon" = "Pokemon")
    let t: String = t.nfd().filter(|c| !is_combining_mark(*c)).collect();
    t.to_lowercase().replace('&', " and ").replace('\'', "")
}

/// The title alone, compared without case, punctuation, accents or a
/// leading / trailing article.
pub fn title(name: &str) -> String {
    NON_ALNUM.replace_all(&words(name), " ").trim().to_string()
}

/// [title], but signs and other scripts count: "Chrono Trigger+" and "Super
/// Mario Bros. -2" are not "Chrono Trigger" and "Super Mario Bros. 2".
pub fn close_title(name: &str) -> String {
    let t: String = words(name).replace(" - ", " ").chars().filter(|c| !":,.!?".contains(*c)).collect();
    t.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// [title] -> the names having it, for a whole picture set (built once).
pub fn title_index<'a, I>(names: I) -> HashMap<String, Vec<String>>
where
    I: IntoIterator<Item = &'a String>,
{
    let mut m: HashMap<String, Vec<String>> = HashMap::new();
    for n in names {
        m.entry(title(n)).or_default().push(n.clone());
    }
    m
}

/// The No-Intro region words in order of preference, from ScreenScraper
/// region codes in order ("us", "wor", "eu", "ss", "jp", ...).
pub fn region_prefs(codes: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for c in codes {
        let r = match c.trim() {
            "us" => "USA",
            "wor" => "World",
            "eu" => "Europe",
            "jp" => "Japan",
            "fr" => "France",
            "de" => "Germany",
            "es" => "Spain",
            "it" => "Italy",
            "uk" => "UK",
            "au" => "Australia",
            "kr" => "Korea",
            "br" => "Brazil",
            "cn" => "China",
            "tw" => "Taiwan",
            "asi" => "Asia",
            "nl" => "Netherlands",
            "se" => "Sweden",
            _ => continue,
        };
        if !out.iter().any(|x| x == r) {
            out.push(r.to_string());
        }
    }
    out
}

/// How well `candidate` (a picture's name) fits the dump called `source`;
/// below -100 it is never taken.
pub fn score(candidate: &str, source: &str, prefs: &[String]) -> i32 {
    let c_tags = tags(candidate);
    let s_tags = tags(source);
    let c_regions = regions(candidate);
    let s_regions = regions(source);
    let mut s = 0i32;
    if !s_regions.is_empty() && c_regions.iter().any(|r| s_regions.contains(r)) {
        s += 100;
    }
    if let Some(p) = prefs.iter().position(|p| c_regions.contains(p)) {
        s += (prefs.len() - p) as i32 * 10;
    }
    let has = |t: &str| s_tags.iter().any(|x| x.eq_ignore_ascii_case(t));
    for t in &c_tags {
        // never a beta / demo / hack picture for another dump
        if UNWANTED.is_match(t) && !has(t) {
            s -= 1000;
        }
        if DISC.is_match(t) {
            s += if has(t) { 50 } else { -30 };
        } else if !is_region(t) && !t.split(',').any(|w| is_region(w.trim())) && has(t) {
            s += 5;
        }
    }
    s - (c_tags.len() as i32 - s_tags.len() as i32).max(0)
}

/// The picture (its name, without .png) for a game, or None when no
/// picture of the set is the same game.
/// - `identified`: canonical names the dump's CRC / serial / file name
///   gave (exact);
/// - `file_name`: the game's file name without its extension, used when
///   nothing identified it;
/// - `available`: the set's names, None when its list could not be read
///   (then only an identified name is tried, blind);
/// - `titles`: [title_index] of `available`, to spare normalising the
///   whole set for every game.
pub fn pick(
    identified: &[String],
    file_name: &str,
    available: Option<&HashSet<String>>,
    prefs: &[String],
    titles: Option<&HashMap<String, Vec<String>>>,
) -> Option<String> {
    let Some(available) = available else {
        return identified.first().map(|n| thumb_name(n));
    };
    for n in identified {
        let t = thumb_name(n);
        if available.contains(&t) {
            return Some(t);
        }
    }
    // same title: from the identified name (its tags give the region),
    // else the file name
    let source = identified.first().map(String::as_str).unwrap_or(file_name);
    let ts = thumb_name(source);
    if available.contains(&ts) {
        return Some(ts);
    }
    // normalised like the picture names it is compared with ("&" is "_")
    let t = title(&ts);
    if t.is_empty() {
        return None;
    }
    let same: Vec<&String> = match titles {
        Some(ix) => ix.get(&t).map(|v| v.iter().collect()).unwrap_or_default(),
        None => available.iter().filter(|n| title(n) == t).collect(),
    };
    // best score, then the shorter name, then the smaller name (MainUI's
    // maxWith(compareBy(score).thenBy(-length).thenByDescending(name)))
    let best = same.into_iter().max_by(|a, b| {
        score(a, source, prefs)
            .cmp(&score(b, source, prefs))
            .then_with(|| b.chars().count().cmp(&a.chars().count()))
            .then_with(|| b.cmp(a))
    })?;
    (score(best, source, prefs) > -100).then(|| best.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(names: &[&str]) -> HashSet<String> {
        names.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn titles() {
        assert_eq!(title("Legend of Zelda, The - A Link to the Past (USA)"), title("The Legend of Zelda: A Link to the Past"));
        assert_eq!(title("Pokémon - Blue Version (USA, Europe)"), "pokemon blue version");
        assert_eq!(title("Tom & Jerry (Europe)"), "tom and jerry");
        assert_eq!(title("Simpsons, The (USA)"), "simpsons");
        assert_ne!(title("Super Mario Bros. (World)"), title("Super Mario Bros. 3 (USA)"));
        assert_eq!(thumb_name("Q*bert: A/B?"), "Q_bert_ A_B_");
    }

    #[test]
    fn regions_and_prefs() {
        assert_eq!(regions("Sonic (USA, Europe) (Rev 1)"), ["USA", "Europe"]);
        let codes: Vec<String> = ["us", "wor", "eu", "ss", "jp"].iter().map(|s| s.to_string()).collect();
        assert_eq!(region_prefs(&codes), ["USA", "World", "Europe", "Japan"]);
    }

    #[test]
    fn picks() {
        let prefs: Vec<String> = vec!["USA".into(), "Europe".into(), "Japan".into()];
        let avail = set(&[
            "Super Mario Bros. (World)",
            "Super Mario Bros. 3 (USA)",
            "Tetris (Japan)",
            "Tetris (USA) (Beta)",
            "Tetris (Europe)",
            "Legend of Zelda, The - A Link to the Past (USA)",
        ]);
        // exact identification wins
        let id = vec!["Tetris (Japan)".to_string()];
        assert_eq!(pick(&id, "whatever", Some(&avail), &prefs, None).as_deref(), Some("Tetris (Japan)"));
        // by title: the preferred region, never the beta
        assert_eq!(pick(&[], "Tetris", Some(&avail), &prefs, None).as_deref(), Some("Tetris (Europe)"));
        // never a different game with a longer title
        assert_eq!(pick(&[], "Super Mario Bros. 2 (USA)", Some(&avail), &prefs, None), None);
        // articles and punctuation
        let ix = title_index(avail.iter());
        assert_eq!(
            pick(&[], "The Legend of Zelda - A Link to the Past", Some(&avail), &prefs, Some(&ix)).as_deref(),
            Some("Legend of Zelda, The - A Link to the Past (USA)")
        );
        // no list: the identified name, blind
        assert_eq!(pick(&["A: B".into()], "x", None, &prefs, None).as_deref(), Some("A_ B"));
        // a beta is only taken for a beta
        let only_beta = set(&["Tetris (USA) (Beta)"]);
        assert_eq!(pick(&[], "Tetris (USA)", Some(&only_beta), &prefs, None), None);
        assert_eq!(pick(&[], "Tetris (USA) (Beta)", Some(&only_beta), &prefs, None).as_deref(), Some("Tetris (USA) (Beta)"));
    }
}
