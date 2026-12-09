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

/// The order to pick a game's names, dates and pictures in: the file's own
/// regions, the preferred region, then the usual fallbacks.
pub fn order(file_regions: &[String], preferred: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut add = |c: &str| {
        if !c.is_empty() && !out.iter().any(|x| x == c) {
            out.push(c.to_string());
        }
    };
    for r in file_regions {
        add(r);
    }
    add(preferred);
    for r in ["wor", "us", "eu", "ss", "jp", "uk", "fr", "de", "cus"] {
        add(r);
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
}
