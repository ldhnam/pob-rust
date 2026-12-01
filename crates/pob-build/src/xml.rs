//! A small XML document model that keeps everything: element order, attribute order and text.
//!
//! Keeping everything means saving a build preserves the parts we don't understand. [`parse`]
//! turns text into an [`Element`] tree, and [`write()`] turns it back into text. Parsing enforces
//! the limits in docs/10-security.md: no DOCTYPE, and bounded depth and size. Build files can
//! come from strangers, so these limits stop crafted files from using up memory.

use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};

use crate::BuildError;

/// Maximum accepted document size (real builds are well under 1 MB).
pub const MAX_XML_BYTES: usize = 16 * 1024 * 1024;
/// Maximum element nesting depth (real builds use about 5).
pub const MAX_DEPTH: usize = 64;
/// The most elements a document may have. Real builds have a few thousand.
pub const MAX_ELEMENTS: usize = 200_000;
/// The most attributes one element may have (PoB's widest elements have about 25).
pub const MAX_ATTRIBUTES: usize = 64;

/// One child of an element: another element, or a run of text.
#[derive(Debug, Clone, PartialEq)]
pub enum Node {
    Element(Element),
    Text(String),
}

/// An XML element with its attributes (in document order) and children.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Element {
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub children: Vec<Node>,
}

impl Element {
    /// An empty element with the given name.
    pub fn new(name: &str) -> Element {
        Element { name: name.to_string(), ..Default::default() }
    }

    /// The value of an attribute, if present.
    pub fn attr(&self, key: &str) -> Option<&str> {
        self.attrs.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }

    /// Sets an attribute, keeping its position if it already exists.
    ///
    /// `impl Into<String>` lets callers pass a `&str` or an owned `String`.
    pub fn set_attr(&mut self, key: &str, value: impl Into<String>) {
        let value = value.into();
        match self.attrs.iter_mut().find(|(k, _)| k == key) {
            Some(slot) => slot.1 = value,
            None => self.attrs.push((key.to_string(), value)),
        }
    }

    /// The child elements, skipping text. Returns `impl Iterator`: some iterator type that
    /// callers don't need to name.
    pub fn elements(&self) -> impl Iterator<Item = &Element> {
        self.children.iter().filter_map(|c| match c {
            Node::Element(e) => Some(e),
            Node::Text(_) => None,
        })
    }

    /// The first child element with the given name.
    pub fn child(&self, name: &str) -> Option<&Element> {
        self.elements().find(|e| e.name == name)
    }

    /// Mutable version of [`Element::child`].
    pub fn child_mut(&mut self, name: &str) -> Option<&mut Element> {
        self.children.iter_mut().find_map(|c| match c {
            Node::Element(e) if e.name == name => Some(e),
            _ => None,
        })
    }

    /// The child element `name`, appended first if it's missing.
    pub fn child_or_insert(&mut self, name: &str) -> &mut Element {
        if self.child(name).is_none() {
            self.children.push(Node::Element(Element::new(name)));
        }
        self.child_mut(name).expect("just inserted")
    }

    /// Concatenated text content of this element (not of descendants).
    pub fn text(&self) -> String {
        self.children
            .iter()
            .filter_map(|c| match c {
                Node::Text(t) => Some(t.as_str()),
                Node::Element(_) => None,
            })
            .collect()
    }

    /// Replaces all text content with `text`, placed before any child elements.
    pub fn set_text(&mut self, text: &str) {
        self.children.retain(|c| matches!(c, Node::Element(_)));
        self.children.insert(0, Node::Text(text.to_string()));
    }

    /// Removes all child elements named `name`, returning them in order.
    pub fn take_children(&mut self, name: &str) -> Vec<Element> {
        let mut taken = Vec::new();
        self.children.retain(|c| match c {
            Node::Element(e) if e.name == name => {
                taken.push(e.clone());
                false
            }
            _ => true,
        });
        taken
    }
}

/// Parses an XML document and returns its root element.
///
/// `quick_xml` reads the text as a stream of events (start tag, end tag, text, ...). A stack
/// holds the elements that are still open: a start tag pushes one, an end tag pops it and adds
/// it to its parent (or makes it the root).
pub fn parse(xml: &str) -> Result<Element, BuildError> {
    if xml.len() > MAX_XML_BYTES {
        return Err(BuildError::TooLarge);
    }
    let mut reader = Reader::from_str(xml);
    // Keep text exactly as written; item text depends on its line breaks.
    reader.config_mut().trim_text(false);
    let mut stack: Vec<Element> = Vec::new();
    let mut root: Option<Element> = None;
    let mut elements = 0usize;
    loop {
        let event = reader.read_event().map_err(|e| BuildError::Xml(e.to_string()))?;
        if matches!(event, Event::Start(_) | Event::Empty(_)) {
            elements += 1;
            if elements > MAX_ELEMENTS {
                return Err(BuildError::Xml(format!("more than {MAX_ELEMENTS} elements")));
            }
        }
        match event {
            Event::Start(start) => {
                if stack.len() >= MAX_DEPTH {
                    return Err(BuildError::Xml(format!("nesting deeper than {MAX_DEPTH}")));
                }
                stack.push(element_from(&start)?);
            }
            // A self-closing tag like `<Slot/>` has no end tag, so it's added right away.
            Event::Empty(start) => push_node(&mut stack, &mut root, element_from(&start)?)?,
            Event::End(_) => {
                let done =
                    stack.pop().ok_or_else(|| BuildError::Xml("unbalanced end tag".into()))?;
                push_node(&mut stack, &mut root, done)?;
            }
            Event::Text(t) => {
                let text = t.xml_content(quick_xml::XmlVersion::Implicit1_0).into_owned();
                if let Some(top) = stack.last_mut() {
                    push_text(top, text);
                }
            }
            // An entity reference such as `&amp;` or `&#10;`. Like PoB, only the five standard
            // entities mean something; anything else (numeric references included) is dropped
            // (see docs/upstream-quirks.md, Q39).
            Event::GeneralRef(r) => {
                let resolved = entity(&r).unwrap_or_default().to_string();
                if let Some(top) = stack.last_mut() {
                    match top.children.last_mut() {
                        Some(Node::Text(t)) => t.push_str(&resolved),
                        _ => top.children.push(Node::Text(resolved)),
                    }
                }
            }
            Event::CData(c) => {
                if let Some(top) = stack.last_mut() {
                    push_text(top, c.to_string());
                }
            }
            // A DOCTYPE can define custom entities, which enable "billion laughs" style attacks.
            Event::DocType(_) => {
                return Err(BuildError::Xml("DOCTYPE is not allowed in build files".into()));
            }
            Event::Eof => break,
            Event::Decl(_) | Event::Comment(_) | Event::PI(_) => {}
        }
    }
    if !stack.is_empty() {
        return Err(BuildError::Xml("unclosed elements at end of document".into()));
    }
    if let Some(r) = &mut root {
        drop_formatting_whitespace(r);
    }
    root.ok_or_else(|| BuildError::Xml("empty document".into()))
}

/// Appends text, merging it into a preceding text node. Entity references split text into
/// several events, and this joins them back up.
fn push_text(el: &mut Element, text: String) {
    match el.children.last_mut() {
        Some(Node::Text(t)) => t.push_str(&text),
        _ => el.children.push(Node::Text(text)),
    }
}

/// Removes whitespace-only text nodes (indentation) from elements that also contain elements,
/// recursively. Text-only elements keep their text as is.
fn drop_formatting_whitespace(el: &mut Element) {
    let has_elements = el.children.iter().any(|c| matches!(c, Node::Element(_)));
    if has_elements {
        el.children.retain(|c| !matches!(c, Node::Text(t) if t.trim().is_empty()));
    }
    for c in &mut el.children {
        if let Node::Element(e) = c {
            drop_formatting_whitespace(e);
        }
    }
}

/// One of the five standard XML entities, by name (`amp` → `&`).
fn entity(name: &str) -> Option<&'static str> {
    Some(match name {
        "lt" => "<",
        "gt" => ">",
        "amp" => "&",
        "apos" => "'",
        "quot" => "\"",
        _ => return None,
    })
}

/// PoB's `decodeContent` (`runtime/lua/xml.lua`): every `&name;` becomes its standard entity,
/// or nothing when the name isn't one of the five (so `&#10;` disappears). An `&` with no `;`
/// after it stays as it is.
fn decode_content(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    // Lua's `gsub("&(.-);", ...)`: from each `&`, the shortest run up to the next `;`.
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        match after.find(';') {
            Some(semi) => {
                out.push_str(entity(&after[..semi]).unwrap_or(""));
                rest = &after[semi + 1..];
            }
            None => {
                out.push_str(&rest[amp..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

/// Builds an element (name and attributes, no children yet) from a start tag.
///
/// `'_` is an elided lifetime: the tag borrows from the input text, and we don't need to name
/// how long.
fn element_from(start: &BytesStart<'_>) -> Result<Element, BuildError> {
    let name = start.name().as_ref().to_string();
    let mut attrs = Vec::new();
    for attr in start.attributes() {
        if attrs.len() >= MAX_ATTRIBUTES {
            return Err(BuildError::Xml(format!("more than {MAX_ATTRIBUTES} attributes")));
        }
        let attr = attr.map_err(|e| BuildError::Xml(e.to_string()))?;
        let key = attr.key.as_ref().to_string();
        // PoB's reader keeps the raw value (line breaks included) and decodes only the five
        // standard entities, unlike XML's attribute normalization.
        attrs.push((key, decode_content(&attr.value)));
    }
    Ok(Element { name, attrs, children: Vec::new() })
}

/// Adds a finished element to the innermost open element, or makes it the root. A second root
/// is an error.
fn push_node(
    stack: &mut [Element],
    root: &mut Option<Element>,
    el: Element,
) -> Result<(), BuildError> {
    match stack.last_mut() {
        Some(parent) => parent.children.push(Node::Element(el)),
        None if root.is_none() => *root = Some(el),
        None => return Err(BuildError::Xml("more than one root element".into())),
    }
    Ok(())
}

/// Serializes a document with an XML declaration. Element-only content is indented with tabs,
/// as Path of Building does.
pub fn write(root: &Element) -> String {
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    write_element(&mut out, root, 0);
    out.push('\n');
    out
}

/// Writes one element and its children at the given indent depth.
fn write_element(out: &mut String, el: &Element, depth: usize) {
    out.push_str(&"\t".repeat(depth));
    out.push('<');
    out.push_str(&el.name);
    for (k, v) in &el.attrs {
        out.push(' ');
        out.push_str(k);
        out.push_str("=\"");
        out.push_str(&escape(v, true));
        out.push('"');
    }
    if el.children.is_empty() {
        out.push_str("/>");
        return;
    }
    out.push('>');
    let has_text = el.children.iter().any(|c| matches!(c, Node::Text(t) if !t.trim().is_empty()));
    let has_elements = el.children.iter().any(|c| matches!(c, Node::Element(_)));
    if has_text || !has_elements {
        // Mixed or text content: write verbatim (item text depends on its line breaks).
        for c in &el.children {
            match c {
                Node::Text(t) => out.push_str(&escape(t, false)),
                Node::Element(e) => write_element(out, e, 0),
            }
        }
    } else {
        for c in &el.children {
            if let Node::Element(e) = c {
                out.push('\n');
                write_element(out, e, depth + 1);
            }
        }
        out.push('\n');
        out.push_str(&"\t".repeat(depth));
    }
    out.push_str("</");
    out.push_str(&el.name);
    out.push('>');
}

/// Escapes XML special characters, and quotes in attributes (`attr`). Line breaks stay raw, as
/// PoB writes them: PoB's reader keeps raw line breaks but would drop a `&#10;`.
fn escape(s: &str, attr: bool) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' if attr => out.push_str("&quot;"),
            c => out.push(c),
        }
    }
    out
}

/// Escapes text the way PoB's XML writer does (`<`, `>`, `&`, `'` and `"`).
fn pob_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '&' => out.push_str("&amp;"),
            '\'' => out.push_str("&apos;"),
            '"' => out.push_str("&quot;"),
            c => out.push(c),
        }
    }
    out
}

/// Writes a document exactly like PoB's `xml.ComposeXML`: attributes sorted by name, one tab
/// per level, each child on its own line (text included, indented once), and an element with
/// no children closed as `<name/>`. An empty text child still counts as a child.
pub fn compose_pob(root: &Element) -> String {
    fn node(out: &mut String, e: &Element, lvl: usize) {
        out.push_str(&"\t".repeat(lvl));
        out.push('<');
        out.push_str(&e.name);
        let mut attrs: Vec<&(String, String)> = e.attrs.iter().collect();
        attrs.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
        for (k, v) in attrs {
            out.push_str(&format!(" {k}=\"{}\"", pob_escape(v)));
        }
        if e.children.is_empty() {
            out.push_str("/>\n");
            return;
        }
        out.push_str(">\n");
        for c in &e.children {
            match c {
                Node::Element(child) => node(out, child, lvl + 1),
                Node::Text(t) => {
                    out.push_str(&"\t".repeat(lvl + 1));
                    out.push_str(&pob_escape(t));
                    out.push('\n');
                }
            }
        }
        out.push_str(&"\t".repeat(lvl));
        out.push_str(&format!("</{}>\n", e.name));
    }
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    node(&mut out, root, 0);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_keeps_structure() {
        let xml = "<?xml version=\"1.0\"?><Root a=\"1\" b=\"x &amp; y\"><Child k=\"v\"/><T>line1\nline2 &lt;3</T></Root>";
        let root = parse(xml).unwrap();
        assert_eq!(root.attr("b"), Some("x & y"));
        assert_eq!(root.child("T").unwrap().text(), "line1\nline2 <3");
        let again = parse(&write(&root)).unwrap();
        assert_eq!(again, root);
    }

    /// PoB's reader decodes only the five standard entities and drops every other reference,
    /// numeric ones included (see docs/upstream-quirks.md, Q39).
    #[test]
    fn entities_decode_like_pob() {
        let xml = "<Root a=\"x&#10;y\" b=\"&lt;&amp;&gt;&quot;&apos;\" c=\"&nbsp;z\" d=\"a & b\">\
                   p&#10;q &amp; r&#x41;</Root>";
        let root = parse(xml).unwrap();
        assert_eq!(root.attr("a"), Some("xy"));
        assert_eq!(root.attr("b"), Some("<&>\"'"));
        assert_eq!(root.attr("c"), Some("z"));
        // An `&` with no `;` after it stays.
        assert_eq!(root.attr("d"), Some("a & b"));
        assert_eq!(root.text(), "pq & r");
    }

    /// Line breaks in attributes stay raw both ways, as PoB reads and writes them.
    #[test]
    fn attribute_line_breaks_stay_raw() {
        let root = parse("<Root a=\"line1\nline2\"/>").unwrap();
        assert_eq!(root.attr("a"), Some("line1\nline2"));
        let written = write(&root);
        assert!(written.contains("a=\"line1\nline2\""), "{written}");
        assert_eq!(parse(&written).unwrap(), root);
    }

    #[test]
    fn rejects_doctype_and_bad_documents() {
        assert!(parse("<!DOCTYPE x [<!ENTITY a \"b\">]><x>&a;</x>").is_err());
        assert!(parse("<a><b></a>").is_err());
        assert!(parse("").is_err());
        let deep = "<a>".repeat(MAX_DEPTH + 1) + &"</a>".repeat(MAX_DEPTH + 1);
        assert!(parse(&deep).is_err());
    }
}
