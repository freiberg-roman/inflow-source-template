# inflow-source-template

Everything needed to write a **source** for [inflow](PROTOCOL.md), a feed reader that pulls updates at its
owner's pace instead of being pushed to.

A source is a small HTTP server that turns something (a video channel, a mailbox, a ranking, a chat) into
updates. It answers `GET` on a **channel** with a feed, and that is the whole interface. It knows nothing about
the hub that asks: not its address, not its schedule, not that it exists. So a source can be written in any
language, live in any repository, and serve any number of hubs.

```
upstream ──▶ source ◀──GET── hub                          where the hub can reach the source
upstream ──▶ source ◀──GET── bridge ══sealed══▶ relay ◀──GET── hub      where it cannot
```

## What is here

| | |
| --- | --- |
| [`PROTOCOL.md`](PROTOCOL.md) | The contract: how a source offers updates (part 1) and how a bridge carries them out of a closed network (part 2). |
| [`template/`](template) | A complete source to start from: one file of Rust, a Dockerfile, a compose file with the bridge beside it. |
| `new-source.sh` | Copies the template into a folder of its own under the source's name. |
| [`kit/`](kit) | `inflow-source`: what a source in Rust is built on. A server, the protocol's answers and failures, a fetcher, a buffer, a log. |
| [`protocol/`](protocol) | `inflow-protocol`: the feed's types and the one lenient reader the hub uses. |
| [`check/`](check) | `inflow-check`: asks a channel as the hub would and says whether it is one. The test a source is written against. |
| [`bridge/`](bridge), [`pipe/`](pipe) | `inflow-bridge`: runs beside a source the hub cannot reach and pushes its feed to the hub's relay, sealed end to end. |
| [`skills/`](skills) | Instructions for a coding agent: writing a new source, and repairing one from the hub's log. |

## A new source in five minutes

```sh
git clone https://github.com/freiberg-roman/inflow-source-template
cd inflow-source-template
./new-source.sh hackernews            # makes ../inflow-source-hackernews, a repository of its own
cd ../inflow-source-hackernews
cargo run &                           # the template as it comes: the title of a web page
cargo run --manifest-path ../inflow-source-template/Cargo.toml -p inflow-check -- \
  'http://127.0.0.1:7200/page?url=https://example.com/'
```

The last line ends with `ok: this is a channel the hub can pull.` From there, `src/main.rs` is yours: replace
what it reads, keep its shape. [`skills/inflow-new-source/SKILL.md`](skills/inflow-new-source/SKILL.md) is
the full guide, written for an agent and readable by a person.

## With a coding agent

The two skills in [`skills/`](skills) are what an agent needs: `inflow-new-source` goes from "I want to follow
this" to a source that runs, beside the hub, elsewhere, or behind a bridge; `inflow-fix-source` goes from an
entry of the hub's log to a repair. An agent started in a checkout of this repository finds them by itself
(`.claude/skills`). To have them in every repository on a machine, link them into the agent's own folder:

```sh
mkdir -p ~/.claude/skills && ln -s "$PWD"/skills/* ~/.claude/skills/
```

A hub hands the same two skills out (Settings, *CLI and agents*), and so does `inflow skill new-source`.

## How a source reaches a hub

| Where the source runs | How |
| --- | --- |
| Beside the hub | The hub's deployment builds the source's image and names it in `INFLOW_SOURCES`. The source then appears on the hub's Sources page with what its descriptor offers. |
| Anywhere the hub can reach | Over HTTPS, closed by a bearer token (`INFLOW_SOURCE_TOKEN`). The hub's owner adds a channel by its address. |
| Where the hub cannot reach: behind a VPN, on a laptop | With the bridge beside it: `docker compose --profile bridge up -d` in the source's folder, after pairing once with a code from the hub. |

## The one rule

A source may remember **upstream**: the count it reported last, the pages it has seen. It never remembers a
**hub**. What a channel is travels in the channel's address at every request, and which updates a hub has
received is the hub's to keep, as the cursor it hands back. A source that follows this can be published for
anyone's hub without holding anything about anyone.

## The tools, without the template

```sh
cargo install --locked --git https://github.com/freiberg-roman/inflow-source-template inflow-check
cargo install --locked --git https://github.com/freiberg-roman/inflow-source-template inflow-bridge
```

or as one image with both: `docker build -t inflow-bridge https://github.com/freiberg-roman/inflow-source-template.git`.

A source in Rust depends on the kit by a tag of this repository:

```toml
inflow-source = { git = "https://github.com/freiberg-roman/inflow-source-template", tag = "v0.1.0" }
```

## Developing this repository

```sh
cargo test --workspace
cargo fmt --all && cargo clippy --workspace
```

`template/` is not part of the workspace: it is a source of its own, depending on this repository the way any
source does, by its tag. A change to the kit that sources should get is released as a new tag.
