//! The title of a web page as an inflow channel: one update whenever the page is called something else.
//!
//! This is where a new source starts, small enough to read in one go. It does what every source does:
//! describe itself, read its parameters, fetch upstream, fail loudly when upstream is not what was expected,
//! and give each update an id that is the same every time the same thing is served.
//!
//! Holds nothing: the id is made from the title, so a title the hub has filed is never filed again and
//! another one is a new update. A source that has to remember more keeps a `Buffer` from the kit.

use axum::Router;
use axum::extract::Query;
use axum::routing::get;
use inflow_source::protocol::{Descriptor, Item, Param, Template, decode, escape};
use inflow_source::{Channel, Failure, Notices, client, fetch};
use jiff::Timestamp;
use serde::Deserialize;

#[derive(Deserialize)]
struct Params {
    url: Option<String>,
}

#[tokio::main]
async fn main() -> std::io::Result<()> {
    // What the hub shows on its Sources page. A template with parameters gets an "Add channel" form with one
    // field for each; a template without any is the one channel of a source written for one website.
    let descriptor = Descriptor {
        inflow: inflow_source::protocol::VERSION,
        source: "example".into(),
        version: env!("CARGO_PKG_VERSION").into(),
        description: "The title of a web page, whenever it changes.".into(),
        channels: vec![Template {
            path: "/page".into(),
            title: "A web page".into(),
            params: vec![Param {
                name: "url".into(),
                label: "Page address".into(),
                example: Some("https://example.com/".into()),
                required: true,
                flag: false,
            }],
        }],
    };
    inflow_source::serve(descriptor, 7200, Router::new().route("/page", get(page))).await
}

async fn page(Query(params): Query<Params>) -> Result<Channel, Failure> {
    // A parameter that is missing or makes no sense is the channel's fault: 400, and the hub says so.
    let url = params
        .url
        .map(|url| url.trim().to_string())
        .filter(|url| !url.is_empty())
        .ok_or_else(|| Failure::request("`url` is missing: the address of a web page"))?;
    // Whatever goes wrong upstream becomes a failure that names the address.
    let html = fetch(client().get(&url)).await?;
    // Finding nothing where there was always something is a failure, never an empty feed.
    let title = title_of(&html).map_err(|missing| {
        Failure::upstream("upstream-changed", format!("{url} is not a page this source can read: {missing}"))
    })?;
    let item = Item {
        id: format!("example:{url}:{title}"),
        url: Some(url.clone()),
        title: Some(title.clone()),
        // Text from upstream is escaped before it goes into HTML.
        content_html: format!("<p>The page is called <strong>{}</strong>.</p>", escape(&title)),
        // A title has no date of its own, so the update carries the time it was noticed. The hub files an
        // id once, which makes that the first time. Where upstream dates its things, use that date.
        date_published: Some(Timestamp::now().to_string()),
        ..Item::default()
    };
    Ok(Channel {
        title: format!("Title of {url}"),
        home: Some(url),
        items: vec![item],
        cursor: None,
        notices: Notices::default(),
    })
}

/// What stands between `<title>` and `</title>`, or what was missing.
fn title_of(html: &str) -> Result<String, String> {
    let lower = html.to_ascii_lowercase();
    let open = lower.find("<title").ok_or("it has no <title>")?;
    let start = open + lower[open..].find('>').ok_or("its <title> is never closed")? + 1;
    let end = start + lower[start..].find("</title").ok_or("its <title> has no end")?;
    let title = decode(&html[start..end]).split_whitespace().collect::<Vec<_>>().join(" ");
    if title.is_empty() { Err("its <title> is empty".into()) } else { Ok(title) }
}

#[cfg(test)]
mod tests {
    use super::title_of;

    #[test]
    fn reads_the_title_of_a_page() {
        let page = "<!doctype html><html><head><meta charset=\"utf-8\">\n<TITLE lang=\"en\">\n  Rust &amp; friends\n</TITLE></head><body></body></html>";
        assert_eq!(title_of(page).unwrap(), "Rust & friends");
    }

    #[test]
    fn says_what_is_missing() {
        assert_eq!(title_of("<html><body>no head</body></html>").unwrap_err(), "it has no <title>");
        assert_eq!(title_of("<title>  </title>").unwrap_err(), "its <title> is empty");
    }
}
