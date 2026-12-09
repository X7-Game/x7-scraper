// SPDX-License-Identifier: GPL-3.0-or-later
//! A small XML reader and writer for gamelist.xml: elements, attributes,
//! text, CDATA, comments and processing instructions, with the five named
//! entities and numeric character references. Enough to read any
//! EmulationStation / RecalBox gamelist and to write one back with every
//! element it does not know kept as it was.

#[derive(Debug, Clone, PartialEq)]
pub enum Node {
    Element(Element),
    Text(String),
    CData(String),
    Comment(String),
    /// <?...?> and <!DOCTYPE ...>, kept verbatim
    Raw(String),
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Element {
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub children: Vec<Node>,
}

impl Element {
    pub fn new(name: &str) -> Self {
        Element { name: name.to_string(), ..Default::default() }
    }

    pub fn elements(&self) -> impl Iterator<Item = &Element> {
        self.children.iter().filter_map(|n| match n {
            Node::Element(e) => Some(e),
            _ => None,
        })
    }

    pub fn child(&self, name: &str) -> Option<&Element> {
        self.elements().find(|e| e.name == name)
    }

    /// the text of the element: its text and CDATA children joined
    pub fn text(&self) -> String {
        let mut s = String::new();
        for n in &self.children {
            match n {
                Node::Text(t) | Node::CData(t) => s.push_str(t),
                _ => {}
            }
        }
        s
    }

    pub fn child_text(&self, name: &str) -> Option<String> {
        self.child(name).map(|e| e.text())
    }

    /// set <name>text</name>: the first such child gets the text, or a new
    /// child is added at the end
    pub fn set_child_text(&mut self, name: &str, text: &str) {
        for n in &mut self.children {
            if let Node::Element(e) = n {
                if e.name == name {
                    e.children = vec![Node::Text(text.to_string())];
                    return;
                }
            }
        }
        let mut e = Element::new(name);
        e.children.push(Node::Text(text.to_string()));
        self.children.push(Node::Element(e));
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }

    pub fn set_attr(&mut self, name: &str, value: &str) {
        if let Some(a) = self.attrs.iter_mut().find(|(k, _)| k == name) {
            a.1 = value.to_string();
        } else {
            self.attrs.push((name.to_string(), value.to_string()));
        }
    }
}

/// decode the entities of raw text; an unknown entity stays as written
pub fn decode(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let semi = rest[..rest.len().min(12)].find(';');
        let Some(semi) = semi else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let ent = &rest[1..semi];
        let ch = match ent {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ if ent.starts_with("#x") || ent.starts_with("#X") => {
                u32::from_str_radix(&ent[2..], 16).ok().and_then(char::from_u32)
            }
            _ if ent.starts_with('#') => ent[1..].parse::<u32>().ok().and_then(char::from_u32),
            _ => None,
        };
        match ch {
            Some(c) if c != '\0' => {
                out.push(c);
                rest = &rest[semi + 1..];
            }
            _ => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

pub fn escape_text(s: &str) -> String {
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

fn escape_attr(s: &str) -> String {
    escape_text(s).replace('"', "&quot;")
}

struct Parser<'a> {
    s: &'a str,
    i: usize,
}

impl<'a> Parser<'a> {
    fn rest(&self) -> &'a str {
        &self.s[self.i..]
    }

    fn take_until(&mut self, pat: &str) -> Result<&'a str, String> {
        match self.rest().find(pat) {
            Some(n) => {
                let r = &self.s[self.i..self.i + n];
                self.i += n + pat.len();
                Ok(r)
            }
            None => Err(format!("unclosed construct at byte {}", self.i)),
        }
    }

    fn skip_ws(&mut self) {
        let r = self.rest();
        let t = r.trim_start();
        self.i += r.len() - t.len();
    }

    fn name(&mut self) -> Result<String, String> {
        let r = self.rest();
        let n = r
            .find(|c: char| c.is_whitespace() || c == '>' || c == '/' || c == '=')
            .unwrap_or(r.len());
        if n == 0 {
            return Err(format!("expected a name at byte {}", self.i));
        }
        self.i += n;
        Ok(r[..n].to_string())
    }

    /// after "<": an element (start tag, attributes, children, end tag)
    fn element(&mut self) -> Result<Element, String> {
        let name = self.name()?;
        let mut el = Element::new(&name);
        loop {
            self.skip_ws();
            let r = self.rest();
            if r.starts_with("/>") {
                self.i += 2;
                return Ok(el);
            }
            if r.starts_with('>') {
                self.i += 1;
                break;
            }
            if r.is_empty() {
                return Err("unexpected end in a tag".into());
            }
            let an = self.name()?;
            self.skip_ws();
            if !self.rest().starts_with('=') {
                // an attribute without a value: keep it empty
                el.attrs.push((an, String::new()));
                continue;
            }
            self.i += 1;
            self.skip_ws();
            let q = self.rest().chars().next().ok_or("unexpected end")?;
            if q != '"' && q != '\'' {
                return Err(format!("unquoted attribute at byte {}", self.i));
            }
            self.i += 1;
            let v = self.take_until(if q == '"' { "\"" } else { "'" })?;
            el.attrs.push((an, decode(v)));
        }
        el.children = self.content(Some(&name))?;
        Ok(el)
    }

    /// nodes until the end tag of `parent` (or the end of the input)
    fn content(&mut self, parent: Option<&str>) -> Result<Vec<Node>, String> {
        let mut nodes = Vec::new();
        loop {
            let r = self.rest();
            if r.is_empty() {
                return match parent {
                    None => Ok(nodes),
                    Some(p) => Err(format!("<{p}> is not closed")),
                };
            }
            if !r.starts_with('<') {
                let n = r.find('<').unwrap_or(r.len());
                nodes.push(Node::Text(decode(&r[..n])));
                self.i += n;
                continue;
            }
            if r.starts_with("<!--") {
                self.i += 4;
                let c = self.take_until("-->")?;
                nodes.push(Node::Comment(c.to_string()));
            } else if r.starts_with("<![CDATA[") {
                self.i += 9;
                let c = self.take_until("]]>")?;
                nodes.push(Node::CData(c.to_string()));
            } else if r.starts_with("<?") {
                self.i += 2;
                let c = self.take_until("?>")?;
                nodes.push(Node::Raw(format!("<?{c}?>")));
            } else if r.starts_with("<!") {
                self.i += 2;
                let c = self.take_until(">")?;
                nodes.push(Node::Raw(format!("<!{c}>")));
            } else if r.starts_with("</") {
                self.i += 2;
                let n = self.name()?;
                self.skip_ws();
                if !self.rest().starts_with('>') {
                    return Err(format!("bad end tag </{n}"));
                }
                self.i += 1;
                return match parent {
                    Some(p) if p == n => Ok(nodes),
                    Some(p) => Err(format!("</{n}> closes <{p}>")),
                    None => Err(format!("stray </{n}>")),
                };
            } else {
                self.i += 1;
                nodes.push(Node::Element(self.element()?));
            }
        }
    }
}

/// Parse a whole document: the top-level nodes (declaration, comments,
/// the root element).
pub fn parse(src: &str) -> Result<Vec<Node>, String> {
    let src = src.strip_prefix('\u{feff}').unwrap_or(src);
    let mut p = Parser { s: src, i: 0 };
    p.content(None)
}

fn only_text(e: &Element) -> bool {
    e.children
        .iter()
        .all(|n| matches!(n, Node::Text(_) | Node::CData(_)))
}

fn open_tag(e: &Element) -> String {
    let mut s = format!("<{}", e.name);
    for (k, v) in &e.attrs {
        s.push_str(&format!(" {k}=\"{}\"", escape_attr(v)));
    }
    s.push('>');
    s
}

fn write_el(e: &Element, depth: usize, out: &mut String) {
    let ind = "\t".repeat(depth);
    out.push_str(&ind);
    out.push_str(&open_tag(e));
    if only_text(e) {
        for n in &e.children {
            match n {
                Node::Text(t) => out.push_str(&escape_text(t)),
                Node::CData(t) => out.push_str(&format!("<![CDATA[{t}]]>")),
                _ => {}
            }
        }
        out.push_str(&format!("</{}>", e.name));
        return;
    }
    out.push('\n');
    let ind1 = "\t".repeat(depth + 1);
    for n in &e.children {
        match n {
            Node::Element(c) => {
                write_el(c, depth + 1, out);
                out.push('\n');
            }
            Node::Text(t) => {
                let t = t.trim();
                if !t.is_empty() {
                    out.push_str(&ind1);
                    out.push_str(&escape_text(t));
                    out.push('\n');
                }
            }
            Node::CData(t) => {
                out.push_str(&ind1);
                out.push_str(&format!("<![CDATA[{t}]]>\n"));
            }
            Node::Comment(c) => {
                out.push_str(&ind1);
                out.push_str(&format!("<!--{c}-->\n"));
            }
            Node::Raw(r) => {
                out.push_str(&ind1);
                out.push_str(r);
                out.push('\n');
            }
        }
    }
    out.push_str(&ind);
    out.push_str(&format!("</{}>", e.name));
}

/// Write a document: the XML declaration, the comments that stood before
/// the root, the root indented with tabs (as the X7 Game frontend writes).
pub fn write(top: &[Node]) -> String {
    let mut out = String::from("<?xml version=\"1.0\"?>\n");
    for n in top {
        match n {
            Node::Comment(c) => out.push_str(&format!("<!--{c}-->\n")),
            Node::Element(e) => {
                write_el(e, 0, &mut out);
                out.push('\n');
            }
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let src = "<?xml version=\"1.0\"?>\n<!-- hi -->\n<gameList>\n<game id=\"1\"><path>./a &amp; b.zip</path><name>A &#233;<![CDATA[<x>]]></name><image/></game>\n</gameList>";
        let doc = parse(src).unwrap();
        let root = doc.iter().find_map(|n| match n { Node::Element(e) => Some(e), _ => None }).unwrap();
        let g = root.child("game").unwrap();
        assert_eq!(g.child_text("path").unwrap(), "./a & b.zip");
        assert_eq!(g.child_text("name").unwrap(), "A é<x>");
        assert_eq!(g.attr("id"), Some("1"));
        let out = write(&doc);
        assert!(out.contains("<!-- hi -->"));
        assert!(out.contains("\t\t<path>./a &amp; b.zip</path>"));
        assert!(out.contains("</gameList>"));
        let again = parse(&out).unwrap();
        let root2 = again.iter().find_map(|n| match n { Node::Element(e) => Some(e), _ => None }).unwrap();
        let g2 = root2.child("game").unwrap();
        assert_eq!(g2.child_text("path").unwrap(), "./a & b.zip");
        assert_eq!(g2.child_text("name").unwrap(), "A é<x>");
        assert_eq!(write(&again), out);
    }

    #[test]
    fn errors() {
        assert!(parse("<a><b></a>").is_err());
        assert!(parse("<a>").is_err());
    }
}
