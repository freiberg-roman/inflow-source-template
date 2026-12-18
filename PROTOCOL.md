# The inflow protocols

Two small protocols hold the system together. Everything else is an implementation of one side of one of them.

1. **The channel protocol**: how a source offers updates and how the hub takes them. Every source speaks it; nothing else is required of a source.
2. **The pipe**: how a source that the hub cannot reach publishes anyway, through a bridge beside it and a relay beside the hub, without trusting anything in between.

The Rust types for part 1 are in `protocol/`, for part 2 in `pipe/`. `inflow-check <url>` (in `check/`) tests an address against part 1.

---

## Part 1: the channel protocol (version 1)

### The idea

A **source** is a program that turns something (a YouTube channel, a mailbox, a chat) into updates. It knows nothing about the hub: not its address, not its schedule, not that it exists.

A **channel** is one URL of a source. `GET` on it answers with a feed of updates. That is the whole interface.

The **hub** decides when to ask. A source never pushes to the hub. A source that learns of things as they happen (messages, notifications) keeps them in a buffer until it is asked; a source that polls upstream may do so when it is asked, or on its own clock. Both are the source's business.

A source may remember upstream: the count it reported last, the pages it has seen, the messages that wait to be collected. It remembers nothing of a hub. What a channel is (its parameters) travels in the channel's URL at every request, and which updates a hub has received is the hub's to keep, as the cursor it hands back. So one source serves any number of hubs, and a hub can be moved or rebuilt without any source noticing.

### The request

```
GET <channel url>[?after=<cursor>]
Accept: application/feed+json
Authorization: Bearer <token>        (only if the channel was registered with one)
```

`after` is appended by the hub if, and only if, the source's last answer carried a cursor (see below).

### The answer

`200` with `Content-Type: application/feed+json` and a [JSON Feed 1.1](https://www.jsonfeed.org/version/1.1/) document:

```json
{
  "version": "https://jsonfeed.org/version/1.1",
  "title": "Two Minute Papers",
  "home_page_url": "https://www.youtube.com/@TwoMinutePapers",
  "items": [
    {
      "id": "yt:video:rQktQuQajV0",
      "url": "https://www.youtube.com/watch?v=rQktQuQajV0",
      "title": "A video",
      "content_html": "<div class=\"inflow-embed\"><iframe src=\"https://www.youtube-nocookie.com/embed/rQktQuQajV0\"></iframe></div><p>The description.</p>",
      "summary": "The description.",
      "date_published": "2026-12-03T09:52:11Z",
      "authors": [{ "name": "Two Minute Papers" }]
    }
  ],
  "_inflow": {
    "version": 1,
    "source": "youtube",
    "source_version": "0.1.0",
    "cursor": "2026-12-03T09:52:11Z",
    "notices": [
      { "level": "warn", "code": "live-streams-missing", "message": "…" }
    ]
  }
}
```

#### Items

| Field | | |
| --- | --- | --- |
| `id` | required | Identifies the update within the channel, **the same every time the same thing is served**. The hub files an id once and never again. Derive it from upstream's own identifier. |
| `content_html` | expected | The update itself, as an HTML fragment: what the reader gets instead of visiting the site. A video is the player's `<iframe>`, an article its text, a message its paragraphs. |
| `title` | expected | An item needs a title or content; one with neither is skipped. |
| `url` | optional | Where the original is. Relative links in `content_html` are resolved against it. |
| `summary` | optional | Plain text for the feed row. Without it the hub takes the beginning of the content. |
| `date_published` | optional | RFC 3339. Without it the update is filed under the day it was pulled. |
| `authors` | optional | `[{ "name": … }]`. |

The hub sanitizes `content_html` before it stores it: scripts, styles, forms and event handlers are removed, and an `<iframe>` survives only if it points at a player the hub knows (YouTube, Vimeo), in which case the hub rebuilds it. A source cannot widen this, and should not try.

The order of items does not matter. A source may return everything it has every time; the hub knows what it has seen. On a channel's very first pull the hub files the newest twenty and puts only the newest three in the inbox, so that registering a channel does not flood the feed.

#### The `_inflow` extension

Optional, and worth having.

| Field | |
| --- | --- |
| `version` | `1`. |
| `source`, `source_version` | The source's name and version. The hub logs when the version changes, which dates every change of behaviour in the log. |
| `cursor` | An opaque string. If present, the hub stores it and sends it back as `?after=` on the next pull. It is a hint that saves work: a source that buffers events returns only what came after and knows what has been collected; a source that polls may use it to skip expensive steps for what was already delivered. A source may always return more than was asked for: the hub drops what it has seen. If the hub sends a cursor the source does not recognize (its buffer was lost), the source returns everything and says so in a notice. |
| `notices` | What the source wants its owner to know: `{ "level": "info" \| "warn" \| "error", "code": "short-stable-word", "message": "what happened and what it means", "at": "RFC 3339, optional" }`. The hub logs each as `source:<code>` and marks the channel `warn` or `error` until a pull comes back clean. |

Notices are how a source stays trustworthy: whatever it worked around, fell back from, or dropped, it says.

### Failure

When a source cannot give a truthful answer it must not give an empty one. It answers with a status that is not 2xx and:

```json
{ "error": { "code": "upstream-unreadable", "message": "https://example.com/ did not answer with an RSS or Atom feed: no root element" } }
```

Use `400` when the channel's URL is wrong (a missing or senseless parameter), `502` when upstream failed or changed, `401` when the token is missing or wrong. The hub logs the failure with the code and message, marks the channel `error`, and tries again after 15, 30 and 60 minutes (within the channel's days and hours), then at the channel's own pace.

An empty `items` array with `200` means exactly one thing: there is nothing new.

### The descriptor (optional)

A source may describe itself at its root, so the hub can list it with what it offers instead of asking for a URL:

```
GET /
```

```json
{
  "inflow": 1,
  "source": "youtube",
  "version": "0.1.0",
  "description": "The videos of a YouTube channel, each with its player embedded.",
  "channels": [
    {
      "path": "/channel",
      "title": "YouTube channel",
      "params": [
        { "name": "url", "label": "Channel address or @handle", "example": "https://www.youtube.com/@TwoMinutePapers", "required": true, "flag": false },
        { "name": "live", "label": "Include live streams", "required": false, "flag": true }
      ]
    }
  ]
}
```

A channel's URL is the source's base, the `path`, and the parameters as a query string. A `flag` is sent as `1`; a flag whose `example` is `"1"` is on by default and sent as `0` when turned off. A template without `params` is a channel as it stands: a source written for one website has one such template and nothing else, and the relay lists its bridges' channels this way. The hub offers a form for the templates that take parameters and lists the others as they are, to be added without one.

### What the hub promises in return

- It asks no more often than the channel's schedule says, plus when its owner asks by hand. A pull by hand restarts the interval.
- It never pulls one channel twice at the same time.
- It stores every update as one HTML file, `sources/<source>/<day>-<channel>-<title>-<8 hex>.html`, and never rewrites it.
- It logs every pull, every notice, every deviation from this document, and every failure, with the channel's name.

### Deviations the hub tolerates, and logs

The reader is lenient so that a small mistake in a source costs a log line and not the feed: numeric ids, `author` instead of `authors`, `content_text` instead of `content_html`, unreadable dates (dropped), duplicate ids (the second is dropped). Each is logged as `protocol` with the item it concerns, and shown by `inflow-check` as a warning.

---

## Part 2: the pipe (version 1)

### The problem

Some sources live where the hub cannot reach: behind a company VPN, on a laptop that sleeps, in a network that opens TLS at its edge. Such a source still speaks part 1, but to nobody. Something has to carry its feed out, and the hub's owner has to be sure that what arrives is what was sent, by the machine they paired, and nothing else. A stranger must not be able to add an item to a channel; a proxy in the middle must not be able to read or change one.

### The parts

```
[ source ] ←GET— [ bridge ] ——sealed push——→ [ relay ] ←GET— [ hub ]
   behind the VPN, dials out only              beside the hub
```

- The **bridge** (`inflow-bridge`) runs beside the source. It pulls the source with part 1, or is handed a feed, and pushes it out. It only ever makes outgoing HTTPS requests.
- The **relay** (`inflow-relay`) runs beside the hub. It takes pushes, buffers them per channel, and serves each buffer to the hub as an ordinary channel of part 1. To the hub, the relay is one more source; pacing, logging and filing are unchanged.

### Keys

Each bridge and each relay has a Curve25519 key pair, made on first start and kept in a file only its owner can read. A public key is written as 52 lowercase base32 characters; its first twelve, in groups of four (`ooza-fhwc-bmbe`), are what a person compares.

There is no certificate authority and no key server. The two ends learn each other's key once, at pairing, and pin it. This is the Syncthing model: an identity is a key, and trust is the owner having introduced two keys to each other.

### The envelope

Every message between bridge and relay is a NaCl box (`crypto_box`: X25519, XSalsa20, Poly1305) from one key to the other:

```json
{ "from": "<sender's public key>", "nonce": "<24 random bytes, base64url>", "sealed": "<the box, base64url>" }
```

The box holds a JSON message with a `kind`. Because a box can only be opened with the recipient's secret key and only be made with the sender's, it gives both things at once: nobody else can read it, and nobody else can have written it. The transport is HTTPS, but nothing rests on it. A proxy that terminates TLS sees envelopes.

The `kind` is inside the box. Both directions use the same shared key, so without it an answer could be played back to its sender as a request; with it, a `paired` or an `ack` is never mistaken for a `push`.

### Pairing

The owner, signed in to the hub's web app, asks for a pairing code and gives the bridge a name. The relay answers with

```
inflow-pair-1.<base64url of {"u": "<relay's public address>", "k": "<relay's public key>", "s": "<secret>"}>
```

The secret is 128 random bits. The relay keeps only its SHA-256, the name, and an expiry fifteen minutes on. The owner carries the code to the bridge's machine (`inflow-bridge pair <code>`), by whatever means they trust: this is the one step that needs a trusted path, and it is theirs.

```
bridge → relay   POST <u>/relay/v1/pair     box{ "kind": "pair", "secret": s, "host": "<hostname>" }
relay  → bridge                             box{ "kind": "paired", "name": "<the name the owner chose>" }
```

The bridge seals to the key `k` from the code. Only the true relay can open that, so the secret never reaches an impostor, even one that answers at `u`. The relay checks the secret against the stored hash in constant time, registers the sender's key under the name, and deletes the pairing: a code works once. The bridge accepts the answer only if it opens under `k`.

After this each end holds the other's key. The code is worthless.

### Pushing

```
bridge → relay   POST <u>/relay/v1/push     box{ "kind": "push", "seq": n, "channel": "teams", "feed": { a part-1 feed } }
relay  → bridge                             box{ "kind": "ack", "seq": n, "stored": 2 }
                                       or   box{ "kind": "refused", "reason": "…" }
```

The relay looks the `from` key up among its paired bridges before it does anything else; an unknown key is refused in the clear, since there is nobody to seal an answer for. Then it opens the box, which proves the push comes from that bridge.

`channel` is a name the bridge chooses, of lowercase letters, digits and hyphens. The feed must be a valid part-1 feed; its items go into the buffer of `<bridge key>/<channel>`, skipping ids the buffer has seen. Notices in the feed are kept and handed to the hub with the next pull, so a source's warnings cross the pipe intact.

The bridge treats a push as delivered only when it gets an `ack` that opens under the relay's key and carries the `seq` it sent. Until then nothing counts as sent: a feed that was handed to the bridge stays in its spool and goes out with the next push, and a source the bridge pulls itself is asked again from the same cursor.

### Replay

`seq` rises with every push of a bridge (the bridge uses the time in milliseconds, or the last value plus one, whichever is greater, and stores it before sending). The relay remembers the highest `seq` it accepted from each bridge and refuses anything at or below it. A recorded push played again is refused; so is a delayed one arriving out of order, which the bridge then sends again under a new `seq`. Item ids make that repetition harmless.

The `seq` in the `ack` ties the answer to the request: an old `ack` played at a bridge proves nothing about a new push.

### Revocation

The owner revokes a bridge in the web app. The relay forgets its key; from then on its pushes are refused like a stranger's. What it delivered before stays. A revoked bridge's channel tells the hub so with a `bridge-revoked` notice at every pull.

A bridge that is lost or stolen is revoked the same way. Its key cannot be used to read anything: the relay only ever accepts from bridges, it never sends them data.

### The hub's side

The relay's second port speaks part 1 and a small admin interface, both behind a bearer token that only the hub has, on a network only the hub is on:

| | |
| --- | --- |
| `GET /` | The descriptor: one channel template per `<bridge>/<channel>` that has been pushed to. |
| `GET /channel/<bridge key>/<channel>[?after=]` | The buffer as a part-1 feed, with a cursor. |
| `GET /admin/bridges` | The paired bridges, their names, keys, last push and channels. |
| `POST /admin/pairings` `{"name"}` | A new pairing code. The hub offers this only to a signed-in browser session, never to a device token. |
| `DELETE /admin/bridges/<key>` | Revocation. |

### What this does and does not protect

| Threat | |
| --- | --- |
| A stranger pushes items into a channel | Refused: the key is not paired. |
| A stranger pairs a bridge | Needs a pairing code, which takes a signed-in session on the hub to make, works once, and dies in fifteen minutes. |
| Someone reads or alters pushes on the way (a TLS-inspecting proxy, a compromised CA, a hostile network) | Cannot: the content is sealed end to end between the two pinned keys. |
| Someone answers in the relay's place | Cannot open anything, and cannot make an answer the bridge accepts. |
| A recorded push is played again | Refused by `seq`. |
| The pairing code is seen by someone else before it is used | They can pair **their** bridge in place of yours; yours then fails to pair, which is the signal. Revoke the name and make a new code. The hub logs every code made and every pairing. |
| The bridge's machine is compromised | Its key can push whatever it likes to its own channels until revoked. Nothing limits a compromised source; the hub's sanitizing still applies to what it sends. |
| The relay's machine is compromised | It is the hub's machine. |
