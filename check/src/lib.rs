//! The test a source is written and fixed against: asks an address directly, as the hub would, reads the
//! answer with the hub's own reader, and says whether what answers is a channel. It needs no hub, only the
//! source.

use inflow_protocol::{AFTER, Level};
use serde_json::{Value, json};
use std::time::Duration;

/// What the address answered, read as the hub reads it.
pub struct Report {
    /// True when the hub could pull this channel.
    pub ok: bool,
    /// The same findings for a program: `url`, `ok`, `problems`, `warnings`, `feed`.
    pub json: Value,
    /// The findings for a person, ending with the verdict.
    pub text: String,
}

/// Why no report could be made.
#[derive(Debug)]
pub enum Trouble {
    /// What was asked for is not a channel's address.
    Usage(String),
    /// The address did not answer, or broke off.
    Network(String),
}

impl Trouble {
    pub fn message(&self) -> &str {
        match self {
            Trouble::Usage(message) | Trouble::Network(message) => message,
        }
    }
}

struct Got {
    status: u16,
    kind: String,
    body: String,
}

fn agent() -> ureq::Agent {
    // Redirects are not followed: a token must never travel to an address its channel points to.
    ureq::Agent::config_builder()
        .max_redirects(0)
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(60)))
        .user_agent(concat!("inflow/", env!("CARGO_PKG_VERSION")))
        .build()
        .new_agent()
}

fn escape(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(byte as char),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

fn get(url: &str, token: Option<&str>) -> Result<Got, String> {
    let mut request = agent().get(url).header("Accept", "application/feed+json, application/json");
    if let Some(token) = token {
        request = request.header("Authorization", &format!("Bearer {token}"));
    }
    let mut response = request.call().map_err(|e| format!("{url} did not answer: {e}"))?;
    let kind =
        response.headers().get("content-type").and_then(|value| value.to_str().ok()).unwrap_or_default().to_string();
    let body = response
        .body_mut()
        .with_config()
        .limit(64 << 20)
        .read_to_string()
        .map_err(|e| format!("{url} broke off: {e}"))?;
    Ok(Got { status: response.status().as_u16(), kind, body })
}

/// Asks `url` once, and once more with the cursor if it handed one out.
pub fn run(url: &str, token: Option<&str>) -> Result<Report, Trouble> {
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return Err(Trouble::Usage("a channel's address is http or https".into()));
    }
    let got = get(url, token).map_err(Trouble::Network)?;
    let mut problems: Vec<String> = Vec::new();
    let mut remarks: Vec<String> = Vec::new();
    let mut text =
        format!("{url}\n  HTTP {} · {}\n", got.status, if got.kind.is_empty() { "no content type" } else { &got.kind });

    if !(200..300).contains(&got.status) {
        // A failure is conformant too, if it says what failed in the protocol's way.
        match serde_json::from_str::<inflow_protocol::Failure>(&got.body) {
            Ok(failure) => text.push_str(&format!(
                "  the source reports a failure, properly: {}: {}\n",
                failure.error.code, failure.error.message
            )),
            Err(_) => problems.push(format!(
                "a failure must carry {{\"error\": {{\"code\", \"message\"}}}}; this one carries: {}",
                got.body.chars().take(160).collect::<String>()
            )),
        }
        problems.push(format!("the channel answered HTTP {}", got.status));
        return Ok(finish(url, text, problems, remarks, Value::Null));
    }
    if !got.kind.starts_with("application/feed+json") && !got.kind.starts_with("application/json") {
        remarks.push(format!("the content type should be application/feed+json, not {:?}", got.kind));
    }
    let reading = match inflow_protocol::read(&got.body) {
        Ok(reading) => reading,
        Err(problem) => {
            problems.push(format!("not a feed of the channel protocol: {problem}"));
            return Ok(finish(url, text, problems, remarks, Value::Null));
        }
    };
    let feed = &reading.feed;
    let extension = feed.inflow.clone().unwrap_or_default();
    text.push_str(&format!("  title    {}\n", if feed.title.is_empty() { "(none)" } else { &feed.title }));
    text.push_str(&format!(
        "  source   {} {}\n",
        extension.source.as_deref().unwrap_or("(not named)"),
        extension.source_version.as_deref().unwrap_or_default()
    ));
    text.push_str(&format!("  items    {}\n", feed.items.len()));
    for item in feed.items.iter().take(5) {
        let size = item.content_html.len();
        text.push_str(&format!(
            "    {}  {}  ({} bytes of html)\n",
            item.date_published.as_deref().and_then(|date| date.get(..10)).unwrap_or("no date   "),
            item.title.as_deref().unwrap_or("(no title)"),
            size
        ));
    }
    if feed.items.len() > 5 {
        text.push_str(&format!("    … and {} more\n", feed.items.len() - 5));
    }
    remarks.extend(reading.issues.iter().cloned());
    if feed.inflow.is_none() {
        remarks.push("there is no `_inflow` extension: the hub cannot tell the source's name or version, and the source cannot send notices".into());
    }
    if feed.items.iter().any(|item| item.date_published.is_none()) {
        remarks.push("some items have no `date_published`: they are filed under the day they were pulled".into());
    }
    for notice in &extension.notices {
        let line = format!("the source says, {}: {}: {}", notice.level.as_str(), notice.code, notice.message);
        if notice.level == Level::Error { problems.push(line) } else { remarks.push(line) }
    }

    // The cursor: asked again with it, a channel has nothing more to say.
    match &extension.cursor {
        None => text.push_str("  cursor   none: every pull gets the whole feed, and the hub sorts out what is new\n"),
        Some(cursor) => {
            let again = format!("{url}{}{AFTER}={}", if url.contains('?') { '&' } else { '?' }, escape(cursor));
            match get(&again, token).and_then(|got| inflow_protocol::read(&got.body)) {
                Ok(second) if second.feed.items.is_empty() => text.push_str(&format!(
                    "  cursor   {cursor}: asked again with ?{AFTER}=, nothing more comes, as it should\n"
                )),
                // A source may still send everything: the hub knows what it has seen. The cursor is a hint that
                // saves work.
                Ok(second) => text.push_str(&format!(
                    "  cursor   {cursor}: asked again with ?{AFTER}=, {} of {} items come again; the hub drops what it has seen\n",
                    second.feed.items.len(),
                    feed.items.len()
                )),
                Err(error) => problems.push(format!("asked again with ?{AFTER}={cursor}, the channel fails: {error}")),
            }
        }
    }
    let seen = json!({ "title": feed.title, "source": extension.source, "source_version": extension.source_version, "items": feed.items.len(), "cursor": extension.cursor });
    Ok(finish(url, text, problems, remarks, seen))
}

fn finish(url: &str, mut text: String, problems: Vec<String>, remarks: Vec<String>, seen: Value) -> Report {
    for remark in &remarks {
        text.push_str(&format!("  warning  {remark}\n"));
    }
    for problem in &problems {
        text.push_str(&format!("  PROBLEM  {problem}\n"));
    }
    let ok = problems.is_empty();
    text.push_str(match (ok, remarks.is_empty()) {
        (true, true) => "ok: this is a channel the hub can pull.",
        (true, false) => "ok, with warnings: the hub can pull this, and will log each warning at every pull.",
        (false, _) => "not ok: the hub would log this pull as failed.",
    });
    let json = json!({ "url": url, "ok": ok, "problems": problems, "warnings": remarks, "feed": seen });
    Report { ok, json, text }
}
