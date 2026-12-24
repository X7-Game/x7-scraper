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
    Regex::new(r"(?i)^(Beta|Proto|Prototype|Demo|Sample|Kiosk|Promo|Pirate|Hack|Unl|Aftermarket|Alt|Bootleg|Debug|Program|Test|Possible Proto|Preview|Promotion|Interactive Sampler|Taiken(ban)?|Tentou)\b").unwrap()
});
// ", The" before " - ", ": ", " (" or the end (the regex crate has no
// look-ahead: the follower is captured and put back)
static TRAILING_ARTICLE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i), (The|A|An)( - |: | \(|$)").unwrap());
static LEADING_ARTICLE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(The|A|An) ").unwrap());
static DISC: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^Disc \d+").unwrap());
// (letters of any script: without them "魂斗罗2" and "冒险岛2" are both "2")
static NON_ALNUM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^\p{L}\p{N}]+").unwrap());
// "CD1", " - Disc 1", "Side A", " v4.1" at the end of a title
static PART: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)[\s_-]+((cd|dis[ck]|side|tape)[\s_-]*(\d{1,2}|[ab])([\s_-]*of[\s_-]*\d+)?|v\d+(\.\d+)+[a-z]?)$").unwrap()
});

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

/// A name's title and what follows it: its (...) and [...] tags, with or
/// without a space before them ("Tekken 3(USA)"). A bracket the name begins
/// with is part of the title.
fn split_tags(name: &str) -> (&str, &str) {
    let end = name.char_indices().skip(1).find(|(_, c)| matches!(c, '(' | '['));
    let (title, tags) = name.split_at(end.map_or(name.len(), |(i, _)| i));
    (title.trim_matches(|c: char| c.is_whitespace() || c == '_'), tags)
}

/// The title in small letters, without its (...) tags, accents and a leading
/// or trailing article.
fn words(name: &str) -> String {
    let (t, _) = split_tags(name);
    // "Legend_of_Zelda,_The_(USA)"
    let t = if t.contains(' ') { t.to_string() } else { t.replace('_', " ") };
    let t = TRAILING_ARTICLE.replace_all(&t, "$2");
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
/// ("Gotcha¡" is LaunchBox's name of a second "Gotcha!".)
pub fn close_title(name: &str) -> String {
    let t: String = words(name).replace(" - ", " ").chars().filter(|c| !":,.!?¡¿".contains(*c)).collect();
    t.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The title as it is written, but for its case and what a file name writes
/// another way or can't have ("Sentinel, The", " - " for ": ", no "?"): "The
/// Sentinel" is not "Sentinel", "Arena!" is not "Arena".
pub fn spelling(name: &str) -> String {
    let (t, _) = split_tags(name);
    let article = TRAILING_ARTICLE.captures(t).map_or(String::new(), |c| format!("{} ", &c[1]));
    let t = (article + &TRAILING_ARTICLE.replace(t, "$2")).replace(" - ", ": ").replace('?', "");
    t.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

/// A title's word that is a Roman number, in digits. (An X is a letter: "Mega
/// Man X".)
pub fn numeral(word: &str) -> Option<&'static str> {
    const ALL: &[&str] = &["ii", "iii", "iv", "v", "vi", "vii", "viii", "ix", "", "xi", "xii", "xiii", "xiv", "xv"];
    const DIGITS: &[&str] = &["2", "3", "4", "5", "6", "7", "8", "9", "10", "11", "12", "13", "14", "15"];
    ALL.iter().position(|n| *n == word && !word.is_empty()).map(|i| DIGITS[i])
}

/// [title] without what is written now one way, now the other, for a second
/// look when nothing has it: "Gradius II" is "Gradius 2", "Brothers" is
/// "Bros.", "and" is "n", and "the" and "Disney's" in front don't count. The
/// first word is no number, and an X is none ("Mega Man X").
pub fn loose_title(name: &str) -> String {
    let t = title(name);
    let t = t.strip_prefix("walt ").filter(|t| t.starts_with("disneys ")).unwrap_or(&t);
    let word = |(i, w)| match w {
        "and" | "n" => "&",
        "the" => "",
        "brothers" => "bros",
        w if i > 0 => numeral(w).unwrap_or(w),
        w => w,
    };
    t.strip_prefix("disneys ").unwrap_or(t).split(' ').enumerate().map(word).collect()
}

/// [loose_title] without its "and"s: "Ren Stimpy" of "Ren & Stimpy", but "The
/// Lion King" of "Lion and the King" too.
pub fn loosest_title(name: &str) -> String {
    loose_title(name).replace('&', "")
}

/// [loose_title] of a name that has a subtitle, without it: "Crash Bandicoot
/// 3" of "Crash Bandicoot 3: Warped".
pub fn head(name: &str) -> Option<String> {
    let (t, _) = split_tags(name);
    let end = [": ", " - "].iter().filter_map(|s| t.find(s)).min()?;
    Some(loose_title(&t[..end]))
}

/// The whole name of a Pokémon game that goes without its "Version":
/// "Pokemon Leaf Green (USA)". ("Pokemon Red++" is a hack.)
pub fn pokemon_version(name: &str) -> Option<String> {
    let title = close_title(name);
    let short = title.starts_with("pokemon ") && !title.contains("version") && !title.contains('+');
    short.then(|| format!("{title} version {}", name.find(['(', '[']).map_or("", |i| &name[i..])))
}

/// The title without its tags and what may stand at its end: see [parts].
pub fn bare(name: &str) -> &str {
    let (mut title, _) = split_tags(name);
    while let Some(end) = PART.find(title) {
        title = &title[..end.start()];
    }
    title
}

/// What else a name that nothing is called by may mean, each with the name's
/// tags. The game without what may stand at its end: "CD1", " - Disc 1" and
/// "Side A" (a tag then), a hack's " v4.1". Of two titles in one ("Samurai
/// Shodown / Samurai Spirits", "Breakout ~ Breakaway IV") the one, then the
/// other; a second one of one word says too little: "The King of Fighters
/// 2004 Plus / Hero". Of a title in two scripts ("魂斗罗 Contra") the one in
/// Latin letters.
pub fn parts(name: &str) -> Vec<String> {
    let (mut one, tags) = split_tags(name);
    let (mut out, mut disc) = (Vec::new(), String::new());
    // ("Disk 1 Side A" is two of them)
    while let Some(end) = PART.captures(one) {
        if let Some(n) = end.get(3) {
            disc = format!("(Disc {}) ", n.as_str());
        }
        one = &one[..end.get(0).unwrap().start()];
        out.push(format!("{one} {disc}{tags}"));
    }
    let halves: Vec<&str> = one.split(" / ").flat_map(|t| t.split(" ~ ")).map(str::trim).collect();
    if halves.len() > 1 {
        let halves = halves.iter().enumerate().filter(|(i, t)| *i == 0 || t.contains(' '));
        out.extend(halves.map(|(_, t)| format!("{t} {disc}{tags}")));
    }
    // (the longest piece of it, when that is a word at least)
    if one.contains(other_script) {
        let latin = one.split(other_script).map(|p| p.trim_matches(|c: char| !c.is_alphanumeric())).max_by_key(|p| p.len());
        let latin = latin.unwrap_or("").trim_start_matches(|c: char| !c.is_alphabetic());
        if latin.chars().filter(|c| c.is_alphabetic()).count() > 2 {
            out.push(format!("{latin} {disc}{tags}"));
        }
    }
    out
}

/// A letter that is not Latin. (Not "Ⅱ", nor the wide "Ａ"; and a Greek one is
/// a sign: "Street Fighter α".)
fn other_script(c: char) -> bool {
    c >= '\u{400}' && c.is_alphabetic() && !matches!(c, '\u{1d00}'..='\u{218f}' | '\u{ff00}'..='\u{ff5e}')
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
    let called = |name: &str| -> Vec<&String> {
        // normalised like the picture names it is compared with ("&" is "_")
        let t = title(&thumb_name(name));
        match titles {
            _ if t.is_empty() => Vec::new(),
            Some(ix) => ix.get(&t).map(|v| v.iter().collect()).unwrap_or_default(),
            None => available.iter().filter(|n| title(n) == t).collect(),
        }
    };
    let mut readings = std::iter::once(source.to_string()).chain(parts(source));
    let (source, same) = readings.find_map(|n| Some(called(&n)).filter(|s| !s.is_empty()).map(|s| (n, s)))?;
    // best score, then the shorter name, then the smaller name (MainUI's
    // maxWith(compareBy(score).thenBy(-length).thenByDescending(name)))
    let best = same.into_iter().max_by(|a, b| {
        score(a, &source, prefs)
            .cmp(&score(b, &source, prefs))
            .then_with(|| b.chars().count().cmp(&a.chars().count()))
            .then_with(|| b.cmp(a))
    })?;
    (score(best, &source, prefs) > -100).then(|| best.clone())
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
        // no space before the brackets, or none at all
        for name in ["Tekken 3(USA)", "Tekken_3_(USA)", "Tekken 3_(USA)", "Tekken_3_[U]", "Tekken 3 (USA)"] {
            assert_eq!(title(name), "tekken 3", "{name}");
        }
        assert_eq!(title("Legend_of_Zelda,_The_(USA)"), "legend of zelda");
        assert_eq!(title("(500) Days (Europe)"), "500 days");
        // names in other letters are names, not just the "2" in them
        assert_ne!(title("魂斗罗2"), title("冒险岛2"));
        assert_eq!(title("ソニック (Japan)"), title("ソニック"));
    }

    #[test]
    fn what_else_a_name_may_mean() {
        assert!(parts("Metal Gear Solid (USA) (Disc 1)").is_empty());
        assert_eq!(pokemon_version("Pokemon - Leaf Green (USA)").unwrap(), "pokemon leaf green version (USA)");
        assert_eq!(pokemon_version("Pokémon Yellow").unwrap(), "pokemon yellow version ");
        for name in ["Pokemon - Red Version (USA)", "Pokemon Red++", "Pokemon", "Pinball"] {
            assert_eq!(pokemon_version(name), None);
        }
        // the disc, tape side or version without brackets
        assert_eq!(parts("Final Fantasy VII CD1"), ["Final Fantasy VII (Disc 1) "]);
        assert_eq!(parts("Metal Gear Solid - Disc 1 (USA)"), ["Metal Gear Solid (Disc 1) (USA)"]);
        assert_eq!(parts("Metal_Gear_Solid_Disc_2_of_2"), ["Metal_Gear_Solid (Disc 2) "]);
        assert_eq!(parts("Target Renegade - Side A"), ["Target Renegade (Disc A) "]);
        assert_eq!(
            parts("California Games Disk 1 Side B (USA)"),
            ["California Games Disk 1 (Disc B) (USA)", "California Games (Disc 1) (USA)"]
        );
        assert_eq!(parts("Pokemon Radical Red v4.1"), ["Pokemon Radical Red "]);
        // titles that end like that all the same
        for name in ["Micro Machines V3", "The Last V8", "Side Arms", "Command HQ", "Tape Head"] {
            assert!(parts(name).is_empty(), "{name}");
        }
        // two titles in one, each with the tags; not one of one word
        assert_eq!(
            parts("Art of Fighting / Ryuuko no Ken (NGM-044 ~ NGH-044)"),
            ["Art of Fighting (NGM-044 ~ NGH-044)", "Ryuuko no Ken (NGM-044 ~ NGH-044)"]
        );
        assert_eq!(parts("Breakout ~ Breakaway IV (USA)"), ["Breakout (USA)", "Breakaway IV (USA)"]);
        assert_eq!(parts("The King of Fighters 2004 Plus / Hero"), ["The King of Fighters 2004 Plus "]);
        // both: first the whole
        assert_eq!(parts("Hogs of War / Worms CD1"), ["Hogs of War / Worms (Disc 1) ", "Hogs of War (Disc 1) "]);
        // a title in two scripts, in front of the Latin one or after it
        assert_eq!(parts("魂斗罗 Contra (Japan)"), ["Contra (Japan)"]);
        assert_eq!(parts("Соник - Sonic the Hedgehog 2 CD1"), ["Соник - Sonic the Hedgehog 2 (Disc 1) ", "Sonic the Hedgehog 2 (Disc 1) "]);
        assert_eq!(parts("King of Fighters '95, The 拳皇95"), ["King of Fighters '95, The "]);
        // but no number or letter alone, and "Ⅲ" is no other script
        for name in ["冒险岛 2", "ロックマンX", "大航海时代 IV", "Final Fantasy Ⅲ", "ＦＦ Ⅶ", "Pokémon", "Metal Fighter μ"] {
            assert!(parts(name).is_empty(), "{name}");
        }
        assert_eq!(bare("Final Fantasy VII - Disc 1 (USA)"), "Final Fantasy VII");
        assert_eq!(bare("California Games Disk 1 Side B"), "California Games");
        assert_eq!(bare("Side Arms (World)"), "Side Arms");
    }

    #[test]
    fn titles_that_come_close() {
        for (a, b) in [
            ("Gradius II - Gofer no Yabou (Japan)", "Gradius 2: Gofer no Yabou"),
            ("Contra III", "Contra 3"),
            ("Power League V (Japan)", "Power League 5"),
            ("Final Fantasy XIII", "Final Fantasy 13"),
            ("Super Mario Brothers 3", "Super Mario Bros. 3"),
            ("Kirby - Tilt and Tumble (USA)", "Kirby Tilt 'n' Tumble"),
            ("SNK vs. Capcom - Match of the Millennium (World)", "SNK vs. Capcom: The Match of the Millennium"),
            ("Aladdin", "Disney's Aladdin"),
            ("Walt Disney's The Jungle Book", "The Jungle Book"),
        ] {
            assert_eq!(loose_title(a), loose_title(b));
        }
        for (a, b) in [
            ("Mega Man X (USA)", "Mega Man 10"),
            ("Mega Man X (USA)", "Mega Man"),
            ("II (USA)", "2"),
            ("V-Rally", "5 Rally"),
            ("Contra", "Contra III"),
        ] {
            assert_ne!(loose_title(a), loose_title(b));
        }
        // an "and" may be left out, but that is no sure sign
        for (a, b) in [("Ren & Stimpy Show, The", "Ren Stimpy Show"), ("The Lion King", "Lion and the King")] {
            assert_ne!(loose_title(a), loose_title(b));
            assert_eq!(loosest_title(a), loosest_title(b));
        }
        assert_eq!(head("Crash Bandicoot 3: Warped").unwrap(), loose_title("Crash Bandicoot III (USA)"));
        assert_eq!(head("Gradius 2 - Gofer no Yabou").unwrap(), "gradius2");
        assert_eq!(head("Tetris (Tengen - Atari)"), None);
        // written just so: the article and "!" count, " - " is ": "
        assert_eq!(spelling("Sentinel, The (Europe)"), spelling("The Sentinel"));
        assert_ne!(spelling("Sentinel (Europe)"), spelling("The Sentinel"));
        assert_ne!(spelling("Arena"), spelling("Arena!"));
        assert_eq!(spelling("Legend of Zelda, The - Link's Awakening DX"), spelling("The Legend of Zelda: Link's Awakening DX"));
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
        // nothing is called so: the disc that is meant, not the demo; the
        // first of two titles that there is
        let more = set(&[
            "Final Fantasy VII (USA) (Disc 1)",
            "Final Fantasy VII (USA) (Disc 2)",
            "Final Fantasy VII (USA) (Interactive Sampler CD)",
            "Streets of Rage (World) (En,Ja)",
        ]);
        let one = |name: &str| pick(&[], name, Some(&more), &prefs, None);
        assert_eq!(one("Final Fantasy VII CD2").as_deref(), Some("Final Fantasy VII (USA) (Disc 2)"));
        assert_eq!(one("Final Fantasy VII").as_deref(), Some("Final Fantasy VII (USA) (Disc 1)"));
        assert_eq!(one("Bare Knuckle ~ Streets of Rage (World)").as_deref(), Some("Streets of Rage (World) (En,Ja)"));
        assert_eq!(one("Final Fantasy VIII CD1"), None);
    }
}
