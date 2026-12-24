// SPDX-License-Identifier: GPL-3.0-or-later
//! Regions and languages: the ScreenScraper region codes a file name's tags
//! point to ("(USA, Europe)", "(J)", ...), and the order in which the
//! names, dates and pictures of a game are picked.

/// The regions the settings offer: (ScreenScraper code, label).
pub const REGIONS: &[(&str, &str)] = &[
    ("us", "USA"),
    ("eu", "Europe"),
    ("jp", "Japan"),
    ("wor", "World"),
    ("uk", "United Kingdom"),
    ("fr", "France"),
    ("de", "Germany"),
    ("es", "Spain"),
    ("it", "Italy"),
    ("nl", "Netherlands"),
    ("br", "Brazil"),
    ("au", "Australia"),
    ("kr", "Korea"),
    ("cn", "China"),
    ("asi", "Asia"),
];

/// The languages the settings offer for descriptions and genres.
pub const LANGUAGES: &[(&str, &str)] = &[
    ("en", "English"),
    ("fr", "Français"),
    ("de", "Deutsch"),
    ("es", "Español"),
    ("it", "Italiano"),
    ("pt", "Português"),
    ("nl", "Nederlands"),
    ("ja", "日本語"),
];

fn tag_region(word: &str) -> Option<&'static [&'static str]> {
    let w = word.trim().to_ascii_lowercase();
    Some(match w.as_str() {
        "usa" | "us" | "u" | "america" => &["us"],
        "europe" | "eu" | "e" => &["eu"],
        "japan" | "jp" | "j" => &["jp"],
        "world" | "w" => &["wor"],
        "ue" | "eu, usa" => &["us", "eu"],
        "ju" | "uj" => &["jp", "us"],
        "je" => &["jp", "eu"],
        "jue" | "jeu" | "uej" => &["jp", "us", "eu"],
        "uk" | "united kingdom" => &["uk", "eu"],
        "france" | "f" | "fr" => &["fr", "eu"],
        "germany" | "g" | "de" => &["de", "eu"],
        "spain" | "s" | "es" => &["es", "eu"],
        "italy" | "i" | "it" => &["it", "eu"],
        "netherlands" | "nl" | "holland" => &["nl", "eu"],
        "sweden" | "sw" => &["se", "eu"],
        "brazil" | "b" | "br" => &["br"],
        "australia" | "a" | "au" => &["au", "eu"],
        "korea" | "k" | "kr" => &["kr"],
        "china" | "c" | "cn" | "ch" => &["cn"],
        "asia" | "as" => &["asi"],
        "canada" | "ca" => &["us"],
        _ => return None,
    })
}

/// The regions the tags of a file name name, in order: "Sonic (USA,
/// Europe) (Rev 1).md" gives ["us", "eu"]. Only (...) groups whose every
/// comma-separated word is a region count.
pub fn from_file_name(name: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut rest = name;
    while let Some(o) = rest.find('(') {
        let after = &rest[o + 1..];
        let Some(c) = after.find(')') else { break };
        let group = &after[..c];
        let words: Vec<Option<&[&str]>> = group.split(',').map(tag_region).collect();
        if !words.is_empty() && words.iter().all(|w| w.is_some()) {
            for codes in words.into_iter().flatten() {
                for code in codes {
                    if !out.iter().any(|x| x == code) {
                        out.push(code.to_string());
                    }
                }
            }
        }
        rest = &after[c + 1..];
    }
    out
}

/// The countries whose games are the European ones: the next best for each of
/// them is "eu".
const EUROPEAN: &[&str] = &["uk", "fr", "de", "es", "it", "nl", "se", "au"];

/// The order to pick a game's names, dates and pictures in: the file's own
/// regions, the preferred region, then the usual fallbacks. Of a file for
/// several regions (a worldwide release is "(Japan, USA)", always in that
/// order) the preferred one comes first, else the one the fallbacks begin
/// with. A preferred country of Europe comes before "(Europe)", and Europe
/// before the fallbacks.
pub fn order(file_regions: &[String], preferred: &str) -> Vec<String> {
    const USUAL: &[&str] = &["wor", "us", "eu", "ss", "jp", "uk", "fr", "de", "cus"];
    let in_europe = |c: &str| EUROPEAN.contains(&c);
    let country = file_regions.iter().position(|c| in_europe(c)).unwrap_or(file_regions.len());
    let mut own: Vec<(usize, &str)> = Vec::new();
    for (i, c) in file_regions.iter().enumerate() {
        let place = if c == "eu" && i > country {
            // "(Germany)" is read as de, eu: that eu is a fallback already
            USUAL.len() + 2
        } else if c == preferred || c == "eu" && in_europe(preferred) {
            0
        } else {
            1 + USUAL.iter().position(|u| u == c).unwrap_or(USUAL.len())
        };
        own.push((place, c.as_str()));
    }
    own.sort_by_key(|c| c.0);
    let mut out: Vec<String> = Vec::new();
    let mut add = |c: &str| {
        if !c.is_empty() && !out.iter().any(|x| x == c) {
            out.push(c.to_string());
        }
    };
    if own.first() == Some(&(0, "eu")) {
        add(preferred);
    }
    for (_, c) in own {
        add(c);
    }
    add(preferred);
    if in_europe(preferred) {
        add("eu");
    }
    for c in USUAL {
        add(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags() {
        assert_eq!(from_file_name("Sonic (USA, Europe) (Rev 1).md"), ["us", "eu"]);
        assert_eq!(from_file_name("Tetris (J) [!].gb"), ["jp"]);
        assert_eq!(from_file_name("Game (Disc 1) (Japan).cue"), ["jp"]);
        assert!(from_file_name("Game (Beta).sfc").is_empty());
        assert_eq!(order(&["jp".into()], "eu")[..3], ["jp", "eu", "wor"]);
    }

    /// The file's own regions first; of several, the user's.
    #[test]
    fn whose_pictures_come_first() {
        let first = |name: &str, preferred: &str, n: usize| order(&from_file_name(name), preferred)[..n].join(" ");
        let wario = "Virtual Boy Wario Land (Japan, USA).vb";
        assert_eq!(first(wario, "us", 3), "us jp wor");
        assert_eq!(first(wario, "jp", 3), "jp us wor");
        // neither is the user's: the one in English
        assert_eq!(first(wario, "eu", 3), "us jp eu");
        assert_eq!(first("Sonic The Hedgehog (USA, Europe).md", "us", 3), "us eu wor");
        assert_eq!(first("Sonic The Hedgehog (USA, Europe).md", "eu", 3), "eu us wor");
        assert_eq!(first("Sonic The Hedgehog (Japan, Europe, Korea) (En).md", "us", 4), "eu jp kr us");
        // a country of Europe
        assert_eq!(first("Sonic The Hedgehog (USA, Europe).md", "fr", 4), "fr eu us wor");
        assert_eq!(first("Terranigma (Europe).sfc", "fr", 3), "fr eu wor");
        assert_eq!(first("Terranigma (Europe).sfc", "us", 3), "eu us wor");
        assert_eq!(first("Tetris.gb", "fr", 4), "fr eu wor us");
        // a dump of one region stays that one's
        assert_eq!(first("Super Metroid (Japan).sfc", "us", 2), "jp us");
        assert_eq!(first("Terranigma (Germany).sfc", "fr", 4), "de eu fr wor");
        assert_eq!(first("Asterix (France, Germany).sfc", "de", 3), "de fr eu");
        assert_eq!(first("Tetris (World).gb", "us", 3), "wor us eu");
        assert_eq!(first("Tetris.gb", "us", 4), "us wor eu ss");
    }
}
