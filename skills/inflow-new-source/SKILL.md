---
name: inflow-new-source
description: Write a new inflow source, which the user also calls a node or a connector: a small server that turns a website, a service or an API into updates the hub pulls. Use when the user asks to add something to inflow that no existing source covers ("add an entry for this site", "a node for …", "a connector for …", "I want to follow … in inflow"), or wants a source on another machine that reaches the hub by its address or through a bridge. Not for a source that is broken (inflow-fix-source) and not for reading the feed (inflow).
---

# Writing a new inflow source

A source turns something on the internet into updates. It is a small HTTP server: the hub sends `GET` to one of its addresses, a **channel**, when that channel's schedule says so, and the source answers with a feed. A source knows nothing about the hub: not its address, not its schedule, not that it exists. The user calls a source a *node* or a *connector*; the code, the web app and this text say *source*.

Every source is a repository of its own, started from the template in `https://github.com/freiberg-roman/inflow-source-template`. That repository also holds the protocol (`PROTOCOL.md`), the kit a source in Rust is built on (`kit/`), the bridge (`bridge/`) and the test a source is written against (`check/`).

You are done when the source answers truthfully or fails loudly, `inflow-check` ends with `ok`, it runs where the hub can get its updates, and it is on the user's Sources page or one step of theirs away from it.

## First: is a new source needed

Most "add this site" requests need no code, only a channel of a source the hub already has. Look at the hub's Sources page, or ask the user what is listed there.

| What the user names | What it is |
| --- | --- |
| A site with an RSS or Atom feed | A channel of a source for feeds, if the hub has one. Look in the page for `<link rel="alternate" type="application/rss+xml">` (or `atom+xml`), and for a feed of the one section or tag the user cares about (`…/tag/<tag>/feed/`). |
| Another thing of a kind a source there already follows (one more video channel, one more repository) | A channel of that source. |
| A page without a feed, a ranking, an API, a chat, a mailbox | A new source. Go on. |

A channel of an existing source is added in the web app: Sources, *Add channel* beside the source.

## Decide three things

Ask the user only for what the request leaves open. Otherwise decide, and say what you decided.

**1. What one update is, and what makes a new one.** An article, a video, a release: one update each. Something that is a state and not a stream (a ranking, a count, a price, a status) has no updates of its own: the source remembers the state it reported last and makes an update when it changed in a way the user cares about. Write that rule down as a number or a condition ("the ten changed: another model, another order, or a score moved by half a point"). Inflow exists to hold noise back, so an update nobody would open is a defect, not a bonus.

**2. Whether it takes parameters.** If the same code can follow many things of one kind (any repository, any board, any user), the thing is a parameter, any number of channels are registered with the source, and the Sources page shows *Add channel* beside its name, with one field for each parameter. If it is written for one website, it has one channel without parameters: no form, and the channel is listed as *not added* until it is added once.

**3. Where it runs.**

| Where | When | How its updates reach the hub | How it is registered |
| --- | --- | --- | --- |
| Beside the hub, as one more service of the hub's deployment | The default for the hub's owner. | The hub pulls it over the private network of the containers. | It is named in the hub's `INFLOW_SOURCES` and appears on the Sources page by itself. |
| Elsewhere, where the hub can reach it | It needs what the hub's machine lacks (a credential that must stay where it is, another runtime, a place in a network), or it is published for other people's hubs. | The hub pulls its address over HTTPS, with a bearer token if it is closed. | By its address: Sources, *Add by address*. |
| Elsewhere, where the hub cannot reach it | What it reads is visible only from there: behind a VPN, on a laptop. | `inflow-bridge` beside it pushes its feed out, sealed end to end. | Sources, *Bridges*: the user pairs the bridge once, then adds the channel listed there. |

## The contract

A source in Rust gets this from the kit. Any other source implements it; this is all of it that matters, and part 1 of `PROTOCOL.md` is the full text.

```
GET <channel address>[?after=<cursor>]
Authorization: Bearer <token>          only if the channel was registered with one
```

`200` with a [JSON Feed 1.1](https://www.jsonfeed.org/version/1.1/) document:

```json
{
  "version": "https://jsonfeed.org/version/1.1",
  "title": "The channel's name",
  "home_page_url": "https://example.com/",
  "items": [
    {
      "id": "example:post:4711",
      "url": "https://example.com/posts/4711",
      "title": "A title",
      "content_html": "<p>The update itself, whole.</p>",
      "summary": "One or two plain sentences for the list.",
      "date_published": "2026-12-06T09:00:00Z",
      "authors": [{ "name": "Someone" }]
    }
  ],
  "_inflow": {
    "version": 1,
    "source": "example",
    "source_version": "0.1.0",
    "cursor": "opaque, handed back as ?after= at the next pull; leave it out if you have none",
    "notices": [{ "level": "warn", "code": "short-stable-word", "message": "what happened and what the reader gets instead" }]
  }
}
```

When the source cannot answer truthfully, a status that is not 2xx and `{ "error": { "code": "upstream-changed", "message": "…" } }`: `400` when the channel's address is wrong, `502` when upstream failed or changed, `401` for a missing or wrong token.

`GET /` answers with a descriptor, from which a hub that was told about the source lists what it offers and builds the form for a new channel:

```json
{ "inflow": 1, "source": "example", "version": "0.1.0", "description": "One sentence.",
  "channels": [{ "path": "/board", "title": "A board", "params": [
    { "name": "board", "label": "Board", "example": "rust", "required": true, "flag": false } ] }] }
```

A template with an empty `params` is the one channel of a source written for one website. What the user types into the form becomes the channel's address (`<source>/board?board=rust`), which the hub stores and asks at the channel's pace. Nothing about the channel is stored in the source.

## The rules a source lives by

The user wants to trust the feed without checking it against the site. Each rule is there for that.

- **It remembers upstream, never a hub.** A source may keep what it needs to tell new from old (the count it reported last, the pages it has seen), in a file for each channel, named by the channel's parameters. It keeps nothing about who asks: no hub's address, no list of registered channels, no account. Which updates a hub has received is the hub's to remember, as the cursor it hands back. That is what lets one source serve any number of hubs.
- **Ids that never change.** The hub files an `id` once and never again. Take it from upstream's own identifier, never from a position, the time of the request or a title that can be edited: an id that changes brings the same update again at every pull. For a change of state, make the id when the change is noticed and keep it in the buffer, so that asking twice gives the same item.
- **The whole update.** `content_html` is what the user reads instead of visiting the site: the article's text, the table, the message. The hub removes scripts, styles, forms and event handlers, keeps tables, links and images (images load from their own `https` addresses), and frames only YouTube and Vimeo players. Escape every text that comes from upstream before it goes into HTML.
- **Fail loudly, never quietly.** An empty feed means exactly "nothing new". If upstream cannot be read, answer with a failure. When reading a page that was not made to be read by programs, check that what you found is plausible (a table of a hundred rows that now has three is not a table that shrank) and fail with `upstream-changed`, saying what was expected and what came. The failure reaches the user's log and marks the channel; a quiet nothing reaches nobody.
- **Say what you worked around.** Whatever the source fell back from or left out goes into a notice with a stable code. The hub logs it at every pull and marks the channel until a pull comes back clean.
- **A first reading that shows the channel works.** A source that reports changes of a state makes one update at its first reading that says what the state is, and only changes from then on. A source that passes a stream along may return all it has: at a channel's first pull the hub files the newest twenty and puts three in the inbox. Do not reach back further than a year.
- **A light guest.** The hub decides when; one pull is as few requests upstream as it takes. Prefer a feed or a documented API to reading pages. If the site wants a sign-in, or keeps programs out, stop and tell the user: do not work around it.
- **Secrets stay in the source's environment.** An API key is an environment variable of the source's service, set in a `.env` that is never committed. It is never part of a channel's address, which the hub stores and prints in its log, and never in the repository.
- **Messages for whoever repairs it next.** A failure or notice names the address, what was expected and what came instead. Its `code` is short and stays the same, because the log is searched for it.
- **A version of its own**, raised whenever what the source emits changes. The hub logs the change, and that line dates it in the log.
- **Tests beside the code**: the parsing against a saved excerpt of what upstream really sends, and the decision "is this a new update" as a function of the state before and the state now, with nothing fetched.

## Start from the template

```sh
git clone https://github.com/freiberg-roman/inflow-source-template
cd inflow-source-template
./new-source.sh <name> [<folder>] [<port>]      # default folder ../inflow-source-<name>, default port 7200
```

The name is the source's heading on the Sources page and the folder its files go to in the hub: lowercase letters, digits and hyphens, at most 32 characters. Ask the user which port is free where the source will run if it is to stand beside others.

The new folder is a repository with everything a source needs:

| File | What it is |
| --- | --- |
| `src/main.rs` | The source: one file. As it comes it follows the title of a web page; replace what it reads and keep its shape. |
| `Cargo.toml`, `Cargo.lock` | Its package, `inflow-source-<name>`, with a version of its own. It depends on the kit by a tag of the template's repository. |
| `Dockerfile` | The source as an image: one binary, run as nobody. |
| `compose.yml`, `bridge.json` | The source by itself, and with a bridge beside it. |
| `README.md` | What the source follows and how it runs: rewrite it for the source. |

What the kit gives (`inflow_source`): `serve(descriptor, port, routes)` serves the descriptor at `/`, `/healthz`, a log line for every request, and the token check when `INFLOW_SOURCE_TOKEN` is set. A handler returns `Result<Channel, Failure>`. `Failure::request(message)` is the 400, `Failure::upstream(code, message)` the 502. `Notices` collects `info`, `warn` and `error`. `fetch(client().get(url))` fetches like a browser and turns everything that can go wrong into a failure that names the address. `readable(page, address)` is the article of a page without what stands around it. `protocol::escape`, `decode` and `text_of` go between text and HTML. A channel that takes parameters, or a cursor, reads them with `Query<Params>`, where `after` is the cursor the hub hands back.

### A source with memory

`Buffer<Memory>` is a file for each channel in `INFLOW_STATE_DIR`: `open(dir, channel)`, `memory()` and `memory_mut()` for what the source remembers, `push(item)`, `after(cursor)` for what a pull gets and the cursor to hand out, `save()`. The pattern is always the same: one request at a time, read upstream, compare with what was remembered, push an item if it changed, remember, save, answer from the buffer.

```rust
/// What was reported last.
#[derive(Serialize, Deserialize, Default)]
struct Memory {
    seen: Option<u64>,
}

/// One request at a time reads and writes the buffer.
static BUFFER: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

async fn count(Query(params): Query<Params>) -> Result<Channel, Failure> {
    let now = read_upstream().await?;                      // fails loudly if upstream is not what it was

    let state = PathBuf::from(std::env::var("INFLOW_STATE_DIR").unwrap_or_else(|_| "state".into()));
    let unreadable = |e: std::io::Error| {
        Failure::new(StatusCode::INTERNAL_SERVER_ERROR, "state-unreadable", format!("the buffer in {} cannot be used: {e}", state.display()))
    };
    let _one_at_a_time = BUFFER.lock().await;
    // One buffer for each channel: name it by the channel's parameters, never by who asks.
    let mut buffer: Buffer<Memory> = Buffer::open(&state, "count").map_err(unreadable)?;
    if buffer.memory().seen != Some(now) {
        // The id is made here, once, and stays in the buffer: asking twice gives the same item.
        buffer.push(update(buffer.memory().seen, now));
        buffer.memory_mut().seen = Some(now);
        buffer.save().map_err(unreadable)?;
    }

    let mut notices = Notices::default();
    let (items, cursor, reset) = buffer.after(params.after.as_deref());
    if reset {
        notices.warn("buffer-reset", "the hub's cursor is ahead of this buffer, which must have been deleted: everything in it is sent again");
    }
    Ok(Channel { title: "…".into(), home: None, items, cursor: Some(cursor), notices })
}
```

It needs `serde`, `serde_json` and `tokio` with `sync` among the source's dependencies, and `StatusCode` from `axum::http`. The folder in `INFLOW_STATE_DIR` must be writable by the user the source runs as; in `compose.yml` the lines for it are there, commented out.

### Prove it without the hub

```sh
cargo test
cargo fmt && cargo clippy
INFLOW_STATE_DIR=$(mktemp -d) cargo run &
inflow-check 'http://127.0.0.1:<port><path>?<params>'
```

`inflow-check` asks the address as the hub does, reads the answer with the hub's reader, and asks again with the cursor. Get it with `cargo install --locked --git https://github.com/freiberg-roman/inflow-source-template inflow-check`, or run it from a checkout of the template's repository: `cargo run -p inflow-check -- '<address>'`. It must end with `ok: this is a channel the hub can pull.` A `warning` is logged by the hub at every pull, so clear those too. Then:

- Read one item's `content_html` as the user will, and ask whether it replaces the visit to the site.
- Ask a source with memory twice. The second answer must not hold a new item.
- Make it fail once, with an address or a parameter that leads nowhere, and read the message as someone who has never seen the code.

## Beside the hub

The hub's deployment builds the source from its repository and runs it as one more service on the network the hub's other sources are on. Where that deployment is and how it takes a new repository (a git submodule, a path) is the user's: read its README, or ask. Putting a source there changes the user's live site: do it when the user asked for the source to be live. Otherwise stop here and say what is left.

What the deployment needs, in its compose file:

```yaml
  inflow-source-<name>:
    build:
      context: <where the source's repository is checked out>
    image: inflow-source-<name>:latest
    restart: unless-stopped
    # Only for a source with a buffer: a folder for it, and the user who owns that folder.
    # user: "1000:1000"
    # volumes:
    #   - ./data/inflow/<name>:/data
    init: true
    read_only: true
    cap_drop: [ALL]
    security_opt: ["no-new-privileges:true"]
    tmpfs: [/tmp]
    networks: [<the network the hub's sources are on>]
```

and `<name>=http://inflow-source-<name>:<port>` at the end of the hub's `INFLOW_SOURCES`, after which the hub is started again. No port is published: only the hub reaches the source.

The source then has its heading on the Sources page, with *Add channel* or with its one channel as *not added*. Adding the channel there, with its schedule, is the user's step. Do not write to the hub's index to register it.

## Hosted elsewhere, where the hub can reach it

Any language and any host: what counts is the contract above, and `inflow-check <address> --token <token>` is the test that it is met.

**Closed to everyone but its hubs.** What a channel serves is what the user reads, so outside the hub's machine a source answers only over HTTPS, and only to a bearer token unless it is meant for everybody. With the kit, set `INFLOW_SOURCE_TOKEN` and everything but `/healthz` asks for it. Elsewhere, compare the `Authorization` header with `Bearer <token>` and answer `401` with a failure body. Make the token from 32 random bytes (`head -c 32 /dev/urandom | base64 | tr -d '/+='`), put it in the service's environment, and hand it to the user in a file only they can read, never in a commit, a log or an address. Plain HTTP is for the hub's own machine or a private network, where no token crosses anything that is not the user's.

**Registered by its address.** In the web app: Sources, *Add by address*, the channel's address and the token, *Check*, then a name, the heading it stands under (*Filed under*; use the source's name) and a schedule. A source written for one website is complete with that: one heading, one channel. A source with parameters gets one such registration for each channel, its parameters in the address. The form and the *Add channel* button come from the descriptor, and a hub asks only the sources named in its own `INFLOW_SOURCES` for one, without a token.

## Hosted where the hub cannot reach it

The source is the same, and listens on its own machine only (`INFLOW_LISTEN=127.0.0.1:<port>` with the kit; `compose.yml` publishes the port on `127.0.0.1` alone). `inflow-bridge` beside it carries its feed to the relay beside the hub, every message sealed between two keys that were introduced to each other once. It only ever dials out, over HTTPS. Part 2 of `PROTOCOL.md` says what that protects against.

With the source's `compose.yml`:

1. `bridge.json` names what to carry: `{"channels": [{"name": "<name>", "url": "http://source:<port><path>?<params>", "every": "5m"}]}`. A name is lowercase letters, digits and hyphens, and is what the channel is called at the hub; `every` is `30s`, `5m`, `2h`; `"token"` is there if the source asks for one. `source` is the source's service in the compose file.
2. `mkdir -p data/bridge`: where the bridge keeps its key, its pairing and what waits to be sent. It must belong to the user the bridge runs as (`BRIDGE_UID` and `BRIDGE_GID` in `.env` if that is not 1000).
3. Pairing takes the user: a pairing code is made only in the hub's web app, by a signed-in browser (Sources, *Bridges*), works once and for fifteen minutes. Ask for one when everything else is ready, then `docker compose --profile bridge run --rm bridge pair inflow-pair-1.…`.
4. `docker compose --profile bridge up -d` keeps carrying. `docker compose --profile bridge run --rm bridge status` shows the pairing and what waits in the spool.

Without Docker, the bridge is a program like any other: `cargo install --locked --git https://github.com/freiberg-roman/inflow-source-template inflow-bridge`, then `inflow-bridge pair <code>`, `~/.config/inflow-bridge/bridge.json` with the source's address on `127.0.0.1`, and `inflow-bridge run` under whatever keeps a service running on that machine. Prefer this where the machine's network opens TLS with an authority of its own: the bridge trusts what the machine trusts, and an image knows nothing of that authority until its certificate is added to it.

The channel then stands under Bridges in the web app, where the user adds and paces it like any other.

Something that is no server at all, a job that runs now and then, can write a feed document and hand it over with `inflow-bridge push <channel> feed.json`. A job that stops running says nothing, and no pull can notice: use this only where a missed update costs little.

## When it is done

Tell the user:

- what one update is and what makes a new one, with the number if there is one;
- where the source's repository is, where the source runs, and what was added to a deployment;
- what you saw: the tests, the last line of `inflow-check`, one update read through, and whatever you could not check;
- the step that is theirs: adding the channel on the Sources page, the token and where it lies, or the pairing code.

When something in it breaks later, `inflow-fix-source` is the way from the log line to the repair.
