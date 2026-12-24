// SPDX-License-Identifier: GPL-3.0-or-later
//! What of XML a gamelist.xml needs, read the way the X7 Game frontend reads
//! it (x7-frontend gamelist.c): there is no parser there. The tags are looked
//! for in the raw text, an element's text ends at the next '<', and what is
//! damaged or unknown is passed over instead of making the whole file
//! unreadable.
//!
//! All of it works on bytes and hands out places in the file: a list is
//! changed at those places (gamelist.rs), never written out anew.

/// The '>' that ends the tag at `p`. None: another '<' or the end comes
/// first (damaged). Attributes may hold quoted '>'s.
pub fn tag_end(s: &[u8], p: usize, end: usize) -> Option<usize> {
    let mut quote = 0u8;
    for (i, &c) in s[..end].iter().enumerate().skip(p) {
        match c {
            _ if quote != 0 => {
                if c == quote {
                    quote = 0;
                }
            }
            b'"' | b'\'' => quote = c,
            b'>' => return Some(i),
            b'<' => return None,
            _ => {}
        }
    }
    None
}

/// Does the tag whose name starts at `p` (after the '<' or "</") have that
/// name?
fn tag_is(s: &[u8], p: usize, end: usize, name: &str) -> bool {
    let n = p + name.len();
    n < end && &s[p..n] == name.as_bytes() && matches!(s[n], b'>' | b'/' | b' ' | b'\t' | b'\r' | b'\n')
}

const CDATA: &[u8] = b"<![CDATA[";

pub fn find(s: &[u8], p: usize, end: usize, what: &[u8]) -> Option<usize> {
    s.get(p..end)?.windows(what.len()).position(|w| w == what).map(|i| p + i)
}

/// The place after the CDATA section at `p`, or `end` when it is not closed.
fn cdata_end(s: &[u8], p: usize, end: usize) -> usize {
    find(s, p + CDATA.len(), end, b"]]>").map_or(end, |c| c + 3)
}

/// The '<' of the next tag for which `is` says yes, from `p` on. What stands
/// in a CDATA section is text, not tags.
fn find_tag(s: &[u8], mut p: usize, end: usize, is: impl Fn(usize) -> bool) -> Option<usize> {
    while p < end {
        p += s[p..end].iter().position(|&c| c == b'<')?;
        if s[p..end].starts_with(CDATA) {
            p = cdata_end(s, p, end);
        } else if is(p + 1) {
            return Some(p);
        } else {
            p += 1;
        }
    }
    None
}

/// The '<' of the next opening tag with one of the names.
pub fn find_open(s: &[u8], p: usize, end: usize, names: &[&str]) -> Option<usize> {
    find_tag(s, p, end, |at| names.iter().any(|n| tag_is(s, at, end, n)))
}

/// The closing tag of that name: its '<' and the place after its '>'.
pub fn find_close(s: &[u8], p: usize, end: usize, name: &str) -> Option<(usize, usize)> {
    let at = find_tag(s, p, end, |at| at < end && s[at] == b'/' && tag_is(s, at + 1, end, name))?;
    Some((at, tag_end(s, at + 1, end)? + 1))
}

/// A child element: from the '<' of its opening tag to the end of its text,
/// and what comes after (a closing tag of its own, or not).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Child {
    pub open: usize,
    /// its raw text
    pub text: (usize, usize),
    /// the place after the element: after its closing tag, else after its
    /// text
    pub end: usize,
    pub closed: bool,
}

/// The elements the app writes. None is part of another one: what lies
/// between them and a closing tag further on belongs to something else (a
/// piece of the file is lost).
const OURS: [&str; 9] =
    ["path", "name", "desc", "rating", "releasedate", "developer", "publisher", "genre", "players"];

/// The first element of that name between `p` and `end`. Its text ends at the
/// next '<' that opens no complete CDATA section.
pub fn child(s: &[u8], p: usize, end: usize, name: &str) -> Option<Child> {
    let open = find_open(s, p, end, &[name])?;
    let from = tag_end(s, open + 1, end)? + 1;
    if s[from - 2] == b'/' {
        // <desc/>
        return Some(Child { open, text: (from, from), end: from, closed: true });
    }
    let mut to = from;
    loop {
        to += s[to..end].iter().position(|&c| c == b'<').unwrap_or(end - to);
        if !s[to..end].starts_with(CDATA) || find(s, to, end, b"]]>").is_none() {
            break;
        }
        to = cdata_end(s, to, end);
    }
    let close = find_close(s, to, find_open(s, to, end, &OURS).unwrap_or(end), name);
    Some(Child { open, text: (from, to), end: close.map_or(to, |c| c.1), closed: close.is_some() })
}

/// The file with its comments blanked out (nothing else moves), and where
/// reading it ends: a comment or a CDATA section that is never closed ends
/// the file.
pub fn blank_comments(s: &[u8]) -> (Vec<u8>, usize) {
    let mut out = s.to_vec();
    let mut p = 0;
    while let Some(i) = s[p..].iter().position(|&c| c == b'<') {
        p += i;
        if s[p..].starts_with(CDATA) {
            let Some(q) = find(s, p + CDATA.len(), s.len(), b"]]>") else { return (out, p) };
            p = q + 3;
        } else if s[p..].starts_with(b"<!--") {
            let Some(q) = find(s, p + 4, s.len(), b"-->") else { return (out, p) };
            out[p..q + 3].fill(b' ');
            p = q + 3;
        } else {
            p += 1;
        }
    }
    (out, s.len())
}

/// An entity at the start of `s`: the character, and the entity's length.
fn entity(s: &[u8]) -> Option<(char, usize)> {
    let semi = s.iter().position(|&c| c == b';')?;
    let c = match &s[1..semi] {
        b"amp" => '&',
        b"lt" => '<',
        b"gt" => '>',
        b"quot" => '"',
        b"apos" => '\'',
        [b'#', n @ ..] => {
            let n = std::str::from_utf8(n).ok().filter(|n| !n.starts_with('+'))?;
            let v = match n.strip_prefix(['x', 'X']) {
                Some(h) if !h.starts_with('+') => u32::from_str_radix(h, 16),
                Some(_) => return None,
                None => n.parse(),
            };
            char::from_u32(v.ok()?).filter(|&c| c != '\0')?
        }
        _ => return None,
    };
    Some((c, semi + 1))
}

/// Raw text as text: the entities, and the CDATA sections without their
/// brackets. A '<' that opens no complete CDATA section ends it; a '&' that
/// is no entity stays as it is.
pub fn decode(raw: &[u8]) -> String {
    let mut out: Vec<u8> = Vec::with_capacity(raw.len());
    let mut p = 0;
    while p < raw.len() {
        let rest = &raw[p..];
        match rest[0] {
            b'<' => {
                if !rest.starts_with(CDATA) {
                    break;
                }
                let Some(q) = find(raw, p + CDATA.len(), raw.len(), b"]]>") else { break };
                out.extend_from_slice(&raw[p + CDATA.len()..q]);
                p = q + 3;
            }
            b'&' => match entity(&rest[..rest.len().min(13)]) {
                Some((c, n)) => {
                    out.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes());
                    p += n;
                }
                None => {
                    out.push(b'&');
                    p += 1;
                }
            },
            c => {
                out.push(c);
                p += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Text for an element.
pub fn escape(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            // XML 1.0 forbids most control characters
            c if (c as u32) < 0x20 && c != '\t' && c != '\n' && c != '\r' => {}
            c => o.push(c),
        }
    }
    o
}

/// The attribute of the opening tag at `open` (its '<'), whose '>' is at
/// `gt`: the place of its raw value, without the quotes.
pub fn attr(s: &[u8], open: usize, gt: usize, name: &str) -> Option<(usize, usize)> {
    let space = |c: u8| c.is_ascii_whitespace();
    let skip = |p: usize, f: &dyn Fn(u8) -> bool| p + s[p..gt].iter().take_while(|&&c| f(c)).count();
    let mut p = skip(open + 1, &|c| !space(c) && c != b'/');
    loop {
        p = skip(p, &|c| space(c) || c == b'/');
        if p >= gt {
            return None;
        }
        let n = p;
        p = skip(p, &|c| !space(c) && c != b'=');
        let here = &s[n..p] == name.as_bytes();
        p = skip(p, &space);
        if p >= gt || s[p] != b'=' {
            continue; // an attribute without a value
        }
        p = skip(p + 1, &space);
        if p >= gt {
            return None;
        }
        let (from, to) = match s[p] {
            q @ (b'"' | b'\'') => (p + 1, skip(p + 1, &|c| c != q)),
            _ => (p, skip(p, &|c| !space(c))),
        };
        if here {
            return Some((from, to));
        }
        p = (to + usize::from(from > p)).min(gt);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_like_the_console() {
        let d = |s: &str| decode(s.as_bytes());
        assert_eq!(d("Tom &amp; Jerry &lt;3 &quot;x&quot; &apos;y&apos;"), "Tom & Jerry <3 \"x\" 'y'");
        assert_eq!(d("&#233;&#xE9;&#X1F3AE;"), "éé🎮");
        assert_eq!(d("A<![CDATA[ <&amp;> ]]>B"), "A <&amp;> B");
        // no entity: it stays; a '<' ends the text
        assert_eq!(d("R&D &foo; &#0; &#xD800; &#+5; & "), "R&D &foo; &#0; &#xD800; &#+5; & ");
        assert_eq!(d("I <3 this one"), "I ");
        assert_eq!(d("I <![CDATA[ never closed"), "I ");
        // every place a letter of two, three or four bytes can have after a '&'
        for c in ['é', '’', '作', '🎮'] {
            for n in 0..14 {
                let s = format!("a & {}{c}; b", "x".repeat(n));
                assert_eq!(d(&s), s);
                assert_eq!(d(&s.replace('&', "&amp;")), s);
            }
        }
        for s in ["a & b <c> \"d\" 'e' é作🎮", "&amp;", "]]>", "\ttab\r\nline"] {
            assert_eq!(d(&escape(s)), s);
        }
        assert_eq!(escape("a\u{1}b\u{0}c"), "abc");
    }

    #[test]
    fn tags() {
        let s = b"<a><name x='>'>N<![CDATA[</name>]]>M</name ><names>x</names><desc/><path>P<b>q</b></path></a>";
        let get = |n: &str| child(s, 0, s.len(), n).map(|c| (decode(&s[c.text.0..c.text.1]), c.closed));
        assert_eq!(get("name"), Some(("N</name>M".into(), true)));
        assert_eq!(get("names"), Some(("x".into(), true)));
        assert_eq!(get("desc"), Some((String::new(), true)));
        // the text ends at the '<', the element at its closing tag
        assert_eq!(get("path"), Some(("P".into(), true)));
        let c = child(s, 0, s.len(), "path").unwrap();
        assert_eq!(&s[c.end..], b"</a>");
        assert_eq!(get("nam"), None);
        let s = b"<path>./a <game>";
        let c = child(s, 0, s.len(), "path").unwrap();
        assert!(!c.closed && c.end == 10);
        // nor is this one's the closing tag of the next
        let s = b"<players>1-2 <path>b</path><players>3</players>";
        let c = child(s, 0, s.len(), "players").unwrap();
        assert!(!c.closed && c.end == 13);
        assert!(child(b"<desc>I <3 <b>it</b></desc>", 0, 27, "desc").unwrap().closed);
        // damaged opening tags
        assert_eq!(child(b"<path <name>x</name>", 0, 20, "path"), None);
        assert_eq!(child(b"<path", 0, 5, "path"), None);
    }

    #[test]
    fn comments() {
        let s = b"a<!-- <game> -->b<![CDATA[<!-- ]]>c<!-- open";
        let (t, end) = blank_comments(s);
        assert_eq!(&t[..end], b"a               b<![CDATA[<!-- ]]>c");
        assert_eq!(t.len(), s.len());
        assert_eq!(blank_comments(b"a<![CDATA[ open <b> <!-- c -->").1, 1);
    }

    #[test]
    fn attributes() {
        let get = |s: &str, n: &str| {
            attr(s.as_bytes(), 0, s.len() - 1, n).map(|(a, b)| s[a..b].to_string())
        };
        let s = "<game id=\"12\" source = 'ScreenScraper.fr' flag bare=x7 last=\"\">";
        assert_eq!(get(s, "id").unwrap(), "12");
        assert_eq!(get(s, "source").unwrap(), "ScreenScraper.fr");
        assert_eq!(get(s, "bare").unwrap(), "x7");
        assert_eq!(get(s, "last").unwrap(), "");
        assert_eq!(get(s, "flag"), None);
        assert_eq!(get(s, "d"), None);
        assert_eq!(get("<game id='a id=\"no\"' x=1/>", "id").unwrap(), "a id=\"no\"");
        for s in ["<game>", "<game/>", "<game id>", "<game id=>", "<game =>", "<game id= >", "<game id=\"1>"] {
            let _ = get(s, "x");
        }
    }
}
