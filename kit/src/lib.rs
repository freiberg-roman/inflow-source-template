//! The kit a source written in Rust starts from: serve channels, answer in the protocol, fail in the protocol,
//! keep a buffer, and write a log a person can read. A source in any other language needs none of this, only
//! PROTOCOL.md.

mod buffer;

pub use buffer::Buffer;
pub use inflow_protocol as protocol;
pub use inflow_protocol::text_of;

use axum::extract::Request;
use axum::http::{HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use protocol::{Descriptor, Extension, Feed, Item, Level, Notice};
use std::time::Duration;

/// Serves a source: its descriptor at `/`, `/healthz`, and the channel routes it brings.
///
/// `INFLOW_LISTEN` is the address (default `0.0.0.0:<port>`); with `INFLOW_SOURCE_TOKEN` set, every channel
/// request must carry it as a bearer token.
pub async fn serve(descriptor: Descriptor, port: u16, channels: Router) -> std::io::Result<()> {
    let name = named(&descriptor.source);
    let listen = std::env::var("INFLOW_LISTEN").unwrap_or_else(|_| format!("0.0.0.0:{port}"));
    let token = std::env::var("INFLOW_SOURCE_TOKEN").ok().filter(|token| !token.is_empty());

    let version = VERSION.get_or_init(|| descriptor.version.clone()).clone();
    let app = Router::new()
        .route("/", get(move || async move { Json(descriptor) }))
        .merge(channels)
        .layer(middleware::from_fn(move |request: Request, next: Next| {
            let token = token.clone();
            async move { guard(token, request, next).await }
        }))
        .route("/healthz", get(|| async { "ok" }));

    let listener = tokio::net::TcpListener::bind(&listen).await?;
    log(Level::Info, "started", &format!("{name} {version} listening on {listen}"));
    axum::serve(listener, app).with_graceful_shutdown(shutdown()).await
}

static SOURCE: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();
/// The version the source gave in its descriptor, which its feeds repeat: the hub logs when it changes, and
/// that line is how a reader of the log tells a fixed source from an outage that passed.
static VERSION: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// Names the source for its log and its feeds. `serve` does this itself; a source that listens on its own
/// calls it first.
pub fn named(source: &str) -> &'static str {
    SOURCE.get_or_init(|| Box::leak(source.to_string().into_boxed_str()))
}

/// Resolves when the process is asked to stop.
pub async fn stopped() {
    shutdown().await
}

async fn guard(token: Option<String>, request: Request, next: Next) -> Response {
    if let Some(token) = &token {
        let given = request.headers().get(header::AUTHORIZATION).and_then(|value| value.to_str().ok());
        if given != Some(&format!("Bearer {token}")) {
            return Failure::new(StatusCode::UNAUTHORIZED, "unauthorized", "this source wants its bearer token")
                .into_response();
        }
    }
    let line = format!("{} {}", request.method(), request.uri());
    let started = std::time::Instant::now();
    let response = next.run(request).await;
    let level = if response.status().is_success() { Level::Info } else { Level::Error };
    log(level, "request", &format!("{line} -> {} in {} ms", response.status().as_u16(), started.elapsed().as_millis()));
    response
}

async fn shutdown() {
    let mut terminate =
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).expect("a signal handler");
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = terminate.recv() => {}
    }
}

/// One line on stdout: time, level, source, a stable code, and what happened.
pub fn log(level: Level, code: &str, message: &str) {
    let source = SOURCE.get().copied().unwrap_or("source");
    println!(
        "{} {:5} {source} {code}: {message}",
        jiff::ZonedDateTime::now().strftime("%Y-%m-%dT%H:%M:%S%:z"),
        level.as_str().to_uppercase()
    );
}

/// What a source collects while answering one request and hands to the hub with the feed. Each notice is also
/// written to the source's own log.
#[derive(Default)]
pub struct Notices(Vec<Notice>);

impl Notices {
    pub fn info(&mut self, code: &str, message: impl Into<String>) {
        self.push(Level::Info, code, message.into());
    }

    pub fn warn(&mut self, code: &str, message: impl Into<String>) {
        self.push(Level::Warn, code, message.into());
    }

    pub fn error(&mut self, code: &str, message: impl Into<String>) {
        self.push(Level::Error, code, message.into());
    }

    /// Passes on a notice someone else wrote, as it is.
    pub fn pass(&mut self, notice: Notice) {
        self.0.push(notice);
    }

    fn push(&mut self, level: Level, code: &str, message: String) {
        log(level, code, &message);
        self.0.push(Notice::new(level, code, message));
    }
}

/// A channel's answer in the protocol.
pub struct Channel {
    pub title: String,
    pub home: Option<String>,
    pub items: Vec<Item>,
    pub cursor: Option<String>,
    pub notices: Notices,
}

impl IntoResponse for Channel {
    fn into_response(self) -> Response {
        let feed = Feed {
            version: protocol::JSON_FEED.to_string(),
            title: self.title,
            home_page_url: self.home,
            description: None,
            items: self.items,
            inflow: Some(Extension {
                version: protocol::VERSION,
                source: SOURCE.get().map(|name| name.to_string()),
                // A source that listens on its own has given none; it is built with this kit, at its version.
                source_version: Some(VERSION.get().cloned().unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_string())),
                cursor: self.cursor,
                notices: self.notices.0,
            }),
        };
        let mut response = Json(feed).into_response();
        response.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static(protocol::CONTENT_TYPE));
        response
    }
}

/// A request the source could not answer: the status and a body that tells the hub's log why.
#[derive(Debug)]
pub struct Failure {
    pub status: StatusCode,
    pub code: String,
    pub message: String,
    /// The status upstream answered with, when `fetch` got an answer and it was a refusal. A source reads it
    /// to tell "there is no such thing" from "something is wrong".
    pub answered: Option<u16>,
}

impl Failure {
    pub fn new(status: StatusCode, code: &str, message: impl Into<String>) -> Self {
        Failure { status, code: code.to_string(), message: message.into(), answered: None }
    }

    /// The request itself is wrong: a parameter is missing or makes no sense.
    pub fn request(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, "bad-request", message)
    }

    /// Upstream did not answer, or answered with something this source cannot read.
    pub fn upstream(code: &str, message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_GATEWAY, code, message)
    }
}

impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        log(Level::Error, &self.code, &self.message);
        let body = protocol::Failure { error: protocol::FailureBody { code: self.code, message: self.message } };
        (self.status, Json(body)).into_response()
    }
}

/// An HTTP client that looks like a browser, because some publishers answer nothing else.
pub fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .user_agent(
            "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/141.0.0.0 Safari/537.36",
        )
        .timeout(Duration::from_secs(30))
        .connect_timeout(Duration::from_secs(10))
        .build()
        .expect("an HTTP client")
}

/// Fetches a page upstream. Whatever goes wrong becomes a failure that names the URL and the reason.
pub async fn fetch(request: reqwest::RequestBuilder) -> Result<String, Failure> {
    let (client, request) = request.build_split();
    let request = request.map_err(|e| Failure::request(format!("not a URL this source can fetch: {e}")))?;
    let url = request.url().to_string();
    let response = client
        .execute(request)
        .await
        .map_err(|e| Failure::upstream("upstream-unreachable", format!("{url} did not answer: {}", chain(&e))))?;
    let status = response.status();
    let body = response.text().await.map_err(|e| {
        Failure::upstream("upstream-unreachable", format!("{url} broke off while answering: {}", chain(&e)))
    })?;
    if !status.is_success() {
        let excerpt: String = body.chars().take(300).collect();
        return Err(Failure {
            answered: Some(status.as_u16()),
            ..Failure::upstream("upstream-status", format!("{url} answered HTTP {}: {excerpt}", status.as_u16()))
        });
    }
    Ok(body)
}

/// The readable part of a page, as Firefox's reader view would find it: the article without what stands
/// around it. `Err` says why the page has none.
pub async fn readable(page: String, address: &str) -> Result<String, String> {
    let address = address.to_string();
    let read = move || {
        let mut readability =
            dom_smoothie::Readability::new(page, Some(address.as_str()), None).map_err(|e| e.to_string())?;
        let article = readability.parse().map_err(|e| e.to_string())?;
        Ok(article.content.to_string())
    };
    tokio::task::spawn_blocking(read).await.map_err(|e| e.to_string())?
}

/// An error with its causes, on one line.
fn chain(error: &dyn std::error::Error) -> String {
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        text.push_str(": ");
        text.push_str(&cause.to_string());
        source = cause.source();
    }
    text
}

/// At most `max` characters of a text, cut at a word where one is near.
pub fn excerpt(text: &str, max: usize) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.chars().count() <= max {
        return text;
    }
    let cut: String = text.chars().take(max).collect();
    let cut = match cut.rfind(' ') {
        Some(space) if space > max / 2 => &cut[..space],
        _ => &cut,
    };
    format!("{}…", cut.trim_end_matches(|c: char| c.is_ascii_punctuation()))
}

/// Plain text as HTML paragraphs, with its web addresses made into links.
pub fn linked(plain: &str) -> String {
    let paragraph = |block: &str| {
        let lines: Vec<String> = block
            .lines()
            .map(|line| {
                line.split(' ')
                    .map(|word| {
                        if !(word.starts_with("https://") || word.starts_with("http://")) {
                            return protocol::escape(word);
                        }
                        let address = word.trim_end_matches(['.', ',', ';', ':', '!', '?', ')', ']', '"', '\'']);
                        let (address, trail) = word.split_at(address.len());
                        let address = protocol::escape(address);
                        format!("<a href=\"{address}\">{address}</a>{}", protocol::escape(trail))
                    })
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .collect();
        format!("<p>{}</p>", lines.join("<br>\n"))
    };
    plain
        .replace("\r\n", "\n")
        .split("\n\n")
        .map(str::trim)
        .filter(|block| !block.is_empty())
        .map(paragraph)
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_in_plain_text() {
        assert_eq!(
            linked("See https://example.com/a?b=1&c=2.\nBye\n\nNext <tag>"),
            "<p>See <a href=\"https://example.com/a?b=1&amp;c=2\">https://example.com/a?b=1&amp;c=2</a>.<br>\nBye</p>\n<p>Next &lt;tag&gt;</p>"
        );
    }

    #[test]
    fn excerpts_cut_at_words() {
        assert_eq!(excerpt("one two three four", 12), "one two…");
        assert_eq!(excerpt("short", 12), "short");
    }
}
