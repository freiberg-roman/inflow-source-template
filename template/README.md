# inflow-source-example

An [inflow](https://github.com/freiberg-roman/inflow-source-template) source: the title of a web page, one
update whenever the page is called something else.

Rewrite this file for the source: what it follows, what one update is and what makes a new one.

| Channel | Parameters | |
| --- | --- | --- |
| `/page` | `url`: the page's address | Its title, as one update. |

## Run and check

```sh
cargo test
cargo run                                          # listens on port 7200
inflow-check 'http://127.0.0.1:7200/page?url=https://example.com/'
```

`inflow-check` is the test: it asks as the hub would and must end with `ok`. Get it with
`cargo install --locked --git https://github.com/freiberg-roman/inflow-source-template inflow-check`.

## Where it runs

**Beside a hub.** The hub's deployment builds this repository's `Dockerfile` and names the source in the hub's
`INFLOW_SOURCES` as `example=http://<service>:7200`. It then appears on the hub's Sources page.

**By itself.** `docker compose up -d` serves it on `127.0.0.1:7200`. Reachable from anywhere else, it belongs
behind HTTPS with `INFLOW_SOURCE_TOKEN` set in `.env`.

**Where the hub cannot reach it** (behind a VPN, on a laptop), with the bridge beside it:

```sh
mkdir -p data/bridge
# bridge.json lists what to carry. Then, with a pairing code from the hub's web app (Sources, Bridges):
docker compose --profile bridge run --rm bridge pair inflow-pair-1.…
docker compose --profile bridge up -d
docker compose --profile bridge run --rm bridge status
```

The channel then stands under Bridges in the hub's web app, to be added like any other.

## Settings

| Variable | |
| --- | --- |
| `INFLOW_LISTEN` | The address to listen on. Default `0.0.0.0:7200`. |
| `INFLOW_SOURCE_TOKEN` | If set, every request but `/healthz` must carry it as a bearer token. |
| `INFLOW_STATE_DIR` | Where a source with a buffer keeps it. This one keeps none. |
