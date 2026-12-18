//! The inflow source protocol.
//!
//! A channel is a URL that answers `GET` with a JSON Feed 1.1 document whose items carry their update as
//! `content_html`. The optional `_inflow` member adds a cursor for buffered sources and the source's own
//! notices about its health. PROTOCOL.md at the root of the repository is the specification; this crate is
//! its types, one lenient reader (used by the hub) and nothing else.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// The version of the `_inflow` extension.
pub const VERSION: u32 = 1;

/// The instructions an agent follows to write a source and to repair one, as they stand in `skills/` at the
/// root of the repository. They are here so that a hub or a command-line program can hand them out.
pub mod skills {
    pub const NEW_SOURCE: &str = include_str!("../../skills/inflow-new-source/SKILL.md");
    pub const FIX_SOURCE: &str = include_str!("../../skills/inflow-fix-source/SKILL.md");
}
pub const JSON_FEED: &str = "https://jsonfeed.org/version/1.1";
pub const CONTENT_TYPE: &str = "application/feed+json";
/// The query parameter a hub adds to hand a source its last cursor back.
pub const AFTER: &str = "after";

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Feed {
    pub version: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home_page_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub items: Vec<Item>,
    #[serde(default, rename = "_inflow", skip_serializing_if = "Option::is_none")]
    pub inflow: Option<Extension>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Item {
    /// Stable and unique within the channel: the hub never stores the same id twice.
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The update itself: a fragment or a whole document. The hub sanitizes it before storing.
    #[serde(default)]
    pub content_html: String,
    /// One or two plain sentences for the feed row.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// RFC 3339.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub date_published: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub authors: Vec<Author>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Author {
    pub name: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Extension {
    pub version: u32,
    /// The connector's name, e.g. `youtube`: the hub suggests it as the directory for the channel's files.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_version: Option<String>,
    /// Opaque. The hub passes the last one it stored back as `?after=`; a source may use it to trim its buffer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    /// What the source wants its owner to know: upstream changed shape, a login expired, items were dropped.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notices: Vec<Notice>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Notice {
    pub level: Level,
    /// A short stable word for the kind of problem, e.g. `upstream-changed`.
    pub code: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Info,
    Warn,
    Error,
}

impl Level {
    pub fn as_str(self) -> &'static str {
        match self {
            Level::Info => "info",
            Level::Warn => "warn",
            Level::Error => "error",
        }
    }
}

impl Notice {
    pub fn new(level: Level, code: &str, message: impl Into<String>) -> Self {
        Notice { level, code: code.to_string(), message: message.into(), at: Some(jiff::Timestamp::now().to_string()) }
    }
}

/// What a source says about itself at its root, so a hub can offer its channels without the URL being typed.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Descriptor {
    pub inflow: u32,
    pub source: String,
    pub version: String,
    pub description: String,
    pub channels: Vec<Template>,
}

/// One kind of channel a source serves: a path and the query parameters that pick the channel.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Template {
    pub path: String,
    pub title: String,
    pub params: Vec<Param>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Param {
    pub name: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub example: Option<String>,
    #[serde(default)]
    pub required: bool,
    /// A yes/no parameter, sent as `1` when set.
    #[serde(default)]
    pub flag: bool,
}

/// The body of a failed request, so the hub's log says why.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Failure {
    pub error: FailureBody,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct FailureBody {
    pub code: String,
    pub message: String,
}

/// A feed as the hub takes it: everything usable, and a line for everything that was not.
pub struct Reading {
    pub feed: Feed,
    pub issues: Vec<String>,
}

/// Reads a channel's answer leniently. Only a body that is not a JSON Feed at all is an error; an item that
/// breaks the protocol is left out and named in `issues`, so one bad item never hides the others.
pub fn read(body: &str) -> Result<Reading, String> {
    let value: Value = serde_json::from_str(body).map_err(|e| format!("the body is not JSON: {e}"))?;
    let Value::Object(top) = value else { return Err("the body is JSON but not an object".into()) };
    let mut issues = Vec::new();

    let version = text(&top, "version").unwrap_or_default();
    if !version.starts_with("https://jsonfeed.org/version/1") {
        if !top.contains_key("items") {
            return Err("the body is not a JSON Feed: no `version` and no `items`".into());
        }
        issues.push(format!("`version` is {version:?}, expected {JSON_FEED:?}"));
    }
    let Some(Value::Array(raw)) = top.get("items") else { return Err("`items` is missing or not an array".into()) };
    let title = text(&top, "title").unwrap_or_else(|| {
        issues.push("the feed has no `title`".into());
        String::new()
    });

    let mut items = Vec::with_capacity(raw.len());
    let mut seen = std::collections::HashSet::new();
    for (index, raw) in raw.iter().enumerate() {
        match item(raw) {
            Ok((item, mut notes)) => {
                if !seen.insert(item.id.clone()) {
                    issues.push(format!("item {index}: id {:?} appears twice; the second one is ignored", item.id));
                    continue;
                }
                issues.extend(notes.drain(..).map(|note| format!("item {index} ({}): {note}", item.id)));
                items.push(item);
            }
            Err(problem) => issues.push(format!("item {index}: {problem}; skipped")),
        }
    }

    let inflow = match top.get("_inflow") {
        None | Some(Value::Null) => None,
        Some(value) => match serde_json::from_value::<Extension>(value.clone()) {
            Ok(extension) => Some(extension),
            Err(e) => {
                issues.push(format!("`_inflow` does not follow the protocol and is ignored: {e}"));
                None
            }
        },
    };

    let feed = Feed {
        version,
        title,
        home_page_url: text(&top, "home_page_url"),
        description: text(&top, "description"),
        items,
        inflow,
    };
    Ok(Reading { feed, issues })
}

fn item(raw: &Value) -> Result<(Item, Vec<String>), String> {
    let Value::Object(map) = raw else { return Err("not an object".into()) };
    let mut notes = Vec::new();
    // JSON Feed asks for a string, but feeds in the wild use numbers.
    let id = match map.get("id") {
        Some(Value::String(id)) if !id.trim().is_empty() => id.trim().to_string(),
        Some(Value::Number(id)) => id.to_string(),
        _ => return Err("no `id`".into()),
    };
    // An update may be its title alone: a count that changed, a teaser whose article could not be fetched.
    let content_html = match (text(map, "content_html"), text(map, "content_text")) {
        (Some(html), _) => html,
        (None, Some(plain)) => paragraphs(&plain),
        (None, None) if text(map, "title").is_some() => String::new(),
        (None, None) => return Err(format!("{id:?} has neither a title nor content")),
    };
    let date_published = text(map, "date_published").and_then(|date| match date.parse::<jiff::Timestamp>() {
        Ok(_) => Some(date),
        Err(_) => {
            notes.push(format!("`date_published` {date:?} is not RFC 3339; the pull time is used instead"));
            None
        }
    });
    // `authors` since 1.1, a single `author` before.
    let mut authors: Vec<Author> = match map.get("authors") {
        Some(Value::Array(list)) => list.iter().filter_map(author).collect(),
        _ => Vec::new(),
    };
    if authors.is_empty() {
        authors.extend(map.get("author").and_then(author));
    }
    let item = Item {
        id,
        url: text(map, "url").or_else(|| text(map, "external_url")),
        title: text(map, "title"),
        content_html,
        summary: text(map, "summary"),
        date_published,
        authors,
    };
    Ok((item, notes))
}

fn author(value: &Value) -> Option<Author> {
    let name = value.get("name")?.as_str()?.trim();
    (!name.is_empty()).then(|| Author { name: name.to_string() })
}

fn text(map: &Map<String, Value>, key: &str) -> Option<String> {
    let value = map.get(key)?.as_str()?.trim();
    (!value.is_empty()).then(|| value.to_string())
}

/// Plain text as HTML paragraphs.
pub fn paragraphs(plain: &str) -> String {
    plain
        .split("\n\n")
        .map(str::trim)
        .filter(|block| !block.is_empty())
        .map(|block| format!("<p>{}</p>", escape(block).replace('\n', "<br>")))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Text made safe to place in HTML, in an element or in a quoted attribute.
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

/// The text of a piece of HTML: tags dropped, entities decoded, whitespace folded.
pub fn text_of(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(open) = rest.find('<') {
        out.push_str(&rest[..open]);
        out.push(' ');
        let tag = &rest[open..];
        let lower: String = tag.chars().take(8).collect::<String>().to_ascii_lowercase();
        // What a script or a style holds is not text.
        let skip_to =
            ["script", "style"].iter().find(|name| lower[1..].starts_with(**name)).map(|name| format!("</{name}"));
        let after = match skip_to.and_then(|close| tag.to_ascii_lowercase().find(&close)) {
            Some(close) => &tag[close..],
            None => tag,
        };
        rest = match after.find('>') {
            Some(close) => &after[close + 1..],
            None => "",
        };
    }
    out.push_str(rest);
    decode(&out).split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Text with its character references resolved: `&amp;` is `&`.
pub fn decode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        rest = &rest[amp..];
        let end = rest.find(';').filter(|end| *end <= 10);
        let decoded = end.and_then(|end| {
            let name = &rest[1..end];
            match name {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                "nbsp" => Some(' '),
                "mdash" => Some('—'),
                "ndash" => Some('–'),
                "hellip" => Some('…'),
                "rsquo" => Some('’'),
                "lsquo" => Some('‘'),
                "rdquo" => Some('”'),
                "ldquo" => Some('“'),
                _ => {
                    let code = name.strip_prefix('#')?;
                    let number = match code.strip_prefix(['x', 'X']) {
                        Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                        None => code.parse().ok()?,
                    };
                    char::from_u32(number)
                }
            }
        });
        match (decoded, end) {
            (Some(c), Some(end)) => {
                out.push(c);
                rest = &rest[end + 1..];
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_of_html() {
        assert_eq!(text_of("<p>Tom &amp; Jerry</p><p>run&nbsp;&#8212; fast</p>"), "Tom & Jerry run — fast");
        assert_eq!(text_of("a<script>var x = '<b>';</script>b <style>p{}</style>c"), "a b c");
        assert_eq!(text_of("fish & chips <3"), "fish & chips");
    }

    #[test]
    fn reads_a_plain_json_feed() {
        let body = r#"{"version":"https://jsonfeed.org/version/1.1","title":"T","items":[
            {"id":"a","title":"A","content_html":"<p>x</p>","date_published":"2026-12-05T10:00:00Z","authors":[{"name":"N"}]},
            {"id":7,"content_text":"one\n\ntwo"}]}"#;
        let reading = read(body).unwrap();
        assert!(reading.issues.is_empty(), "{:?}", reading.issues);
        assert_eq!(reading.feed.items.len(), 2);
        assert_eq!(reading.feed.items[0].authors[0].name, "N");
        assert_eq!(reading.feed.items[1].id, "7");
        assert_eq!(reading.feed.items[1].content_html, "<p>one</p>\n<p>two</p>");
    }

    #[test]
    fn keeps_good_items_and_names_bad_ones() {
        let body = r#"{"version":"https://jsonfeed.org/version/1.1","title":"T","items":[
            {"title":"no id"},{"id":"a","content_html":"x"},{"id":"a","content_html":"again"},
            {"id":"b","content_html":"y","date_published":"yesterday"},{"id":"c"},{"id":"d","title":"only a title"}],
            "_inflow":{"version":1,"cursor":"c1","notices":[{"level":"warn","code":"upstream-changed","message":"m"}]}}"#;
        let reading = read(body).unwrap();
        assert_eq!(reading.feed.items.len(), 3);
        assert_eq!(reading.issues.len(), 4, "{:?}", reading.issues);
        assert_eq!(reading.feed.items[1].date_published, None);
        assert_eq!(reading.feed.items[2].content_html, "");
        let extension = reading.feed.inflow.unwrap();
        assert_eq!(extension.cursor.as_deref(), Some("c1"));
        assert_eq!(extension.notices[0].level, Level::Warn);
    }

    #[test]
    fn refuses_what_is_not_a_feed() {
        assert!(read("<html>").is_err());
        assert!(read("[]").is_err());
        assert!(read(r#"{"hello":"world"}"#).is_err());
    }

    #[test]
    fn escapes_for_html() {
        assert_eq!(escape(r#"<a href="x">&'"#), "&lt;a href=&quot;x&quot;&gt;&amp;&#39;");
    }
}
