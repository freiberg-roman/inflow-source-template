// The bridge: runs beside a source that the hub cannot reach, and carries its feed out to the relay.
//
// It only ever dials out, so it works from behind a VPN, a NAT or a proxy. It is paired with one relay the
// way a Syncthing device is paired with another: each knows the other's key, and every message between them
// is sealed for exactly those two keys.

use clap::{Parser, Subcommand};
use inflow_pipe::{Envelope, Error as PipeError, Identity, Key, Message, PairingCode};
use inflow_protocol::{Extension, Feed, JSON_FEED, Level, Notice};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

/// Carries a source's feed from where the hub cannot reach to the relay beside the hub.
///
/// Pair once with a code from the hub (Sources, then Bridges). After that, either `push` a feed whenever
/// there is news, or let `run` pull local sources and push what they have. State lives in
/// ~/.config/inflow-bridge, or in --dir.
#[derive(Parser)]
#[command(name = "inflow-bridge", version)]
struct Cli {
    /// Where the bridge keeps its key, its pairing and its spool
    #[arg(long, global = true, env = "INFLOW_BRIDGE_DIR")]
    dir: Option<PathBuf>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// This bridge's key, the relay it is paired with, and what waits in the spool
    Status,
    /// Pair with a relay, using a pairing code from the hub
    Pair { code: String },
    /// Push one feed: a JSON Feed document from a file, or from stdin
    Push {
        /// The channel's name at the relay: lowercase letters, digits and hyphens
        channel: String,
        file: Option<PathBuf>,
    },
    /// Keep pulling the local sources named in the configuration and pushing what they have
    Run {
        /// Default: bridge.json in the bridge's directory
        #[arg(long)]
        config: Option<PathBuf>,
    },
    /// Forget the relay. Revoke the bridge in the hub as well
    Unpair,
}

#[derive(Serialize, Deserialize)]
struct Pairing {
    url: String,
    key: String,
    name: String,
}

#[derive(Serialize, Deserialize, Default)]
struct State {
    /// The last `seq` used. Each push takes the time in milliseconds, or one more than this if that is not
    /// more: it rises even when the clock does not, and a fresh installation still starts above the old one.
    seq: u64,
    cursors: BTreeMap<String, String>,
}

#[derive(Deserialize)]
struct Config {
    channels: Vec<Local>,
}

/// A source this bridge can reach, speaking the channel protocol.
#[derive(Deserialize)]
struct Local {
    /// The channel's name at the relay.
    name: String,
    url: String,
    /// How often to ask it: 30s, 5m, 2h.
    every: String,
    token: Option<String>,
}

enum Failed {
    /// The relay could not be reached: worth trying again.
    Unreachable(String),
    /// The relay, or this bridge, said no: trying again changes nothing.
    Refused(String),
}

struct Bridge {
    dir: PathBuf,
    identity: Identity,
    agent: ureq::Agent,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> Result<(), String> {
    let dir = match cli.dir {
        Some(dir) => dir,
        None => {
            let base = std::env::var_os("XDG_CONFIG_HOME")
                .map(PathBuf::from)
                .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")));
            base.ok_or("there is no home directory; say where to keep state with --dir")?.join("inflow-bridge")
        }
    };
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let identity = Identity::load_or_create(&dir.join("identity.json")).map_err(|e| e.to_string())?;
    let agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(60)))
        .user_agent(concat!("inflow-bridge/", env!("CARGO_PKG_VERSION")))
        .tls_config(ureq::tls::TlsConfig::builder().root_certs(ureq::tls::RootCerts::PlatformVerifier).build())
        .build()
        .new_agent();
    let bridge = Bridge { dir, identity, agent };
    match cli.command {
        Command::Status => bridge.status(),
        Command::Pair { code } => bridge.pair(&code),
        Command::Push { channel, file } => bridge.push(&channel, file.as_deref()),
        Command::Run { config } => bridge.run(config),
        Command::Unpair => {
            std::fs::remove_file(bridge.dir.join("relay.json"))
                .map_err(|e| format!("this bridge is not paired: {e}"))?;
            println!("Unpaired. The relay still knows this bridge's key until you revoke it in the hub.");
            Ok(())
        }
    }
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<Option<T>, String> {
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map(Some).map_err(|e| format!("{}: {e}", path.display())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("{}: {error}", path.display())),
    }
}

fn say(level: Level, message: &str) {
    println!(
        "{} {:5} bridge {message}",
        jiff::ZonedDateTime::now().strftime("%Y-%m-%dT%H:%M:%S%:z"),
        level.as_str().to_uppercase()
    );
}

impl Bridge {
    fn pairing(&self) -> Result<(Pairing, Key), String> {
        let pairing: Pairing = read_json(&self.dir.join("relay.json"))?.ok_or("this bridge is not paired: get a pairing code in the hub (Sources, then Bridges) and run `inflow-bridge pair <code>`")?;
        let key = pairing.key.parse().map_err(|e: PipeError| format!("relay.json: {e}"))?;
        Ok((pairing, key))
    }

    fn state(&self) -> Result<State, String> {
        Ok(read_json(&self.dir.join("state.json"))?.unwrap_or_default())
    }

    fn save_state(&self, state: &State) -> Result<(), String> {
        inflow_pipe::write_private(&self.dir.join("state.json"), &serde_json::to_vec(state).expect("state serializes"))
            .map_err(|e| format!("state.json: {e}"))
    }

    fn spool(&self) -> Vec<PathBuf> {
        let mut waiting: Vec<PathBuf> = std::fs::read_dir(self.dir.join("spool"))
            .map(|entries| {
                entries
                    .flatten()
                    .map(|entry| entry.path())
                    .filter(|path| path.extension().is_some_and(|e| e == "json"))
                    .collect()
            })
            .unwrap_or_default();
        waiting.sort();
        waiting
    }

    fn status(&self) -> Result<(), String> {
        println!("This bridge:  {}  ({})", self.identity.key(), self.identity.key().short());
        match self.pairing() {
            Ok((pairing, key)) => {
                println!("Paired with:  {} as {:?}  (relay {})", pairing.url, pairing.name, key.short())
            }
            Err(_) => println!("Paired with:  nothing yet. Get a pairing code in the hub (Sources, then Bridges)."),
        }
        println!("In the spool: {} pushes waiting for the relay", self.spool().len());
        println!("State in:     {}", self.dir.display());
        Ok(())
    }

    /// Sends one sealed message and opens the sealed answer. An answer that does not come from the relay's
    /// key is no answer.
    fn ask(&self, url: &str, relay: &Key, message: &Message) -> Result<Message, Failed> {
        let envelope = self.identity.seal(relay, message);
        let mut response = self
            .agent
            .post(url)
            .send_json(&envelope)
            .map_err(|e| Failed::Unreachable(format!("{url} did not answer: {e}")))?;
        let status = response.status().as_u16();
        let body: Value = response.body_mut().read_json().map_err(|e| {
            Failed::Unreachable(format!("{url} answered HTTP {status} with something that is not the relay's: {e}"))
        })?;
        match serde_json::from_value::<Envelope>(body.clone()) {
            Ok(answer) => match self.identity.open(&answer, Some(relay)) {
                Ok((_, message)) => Ok(message),
                Err(error) => Err(Failed::Refused(format!(
                    "the answer from {url} is not from the relay this bridge is paired with: {error}"
                ))),
            },
            // The relay answers a key it does not know in the clear: it has nobody to seal for.
            Err(_) => {
                let reason = body["error"]["message"].as_str().unwrap_or("no reason given");
                let said = format!("{url} answered HTTP {status}: {reason}");
                Err(if status >= 500 { Failed::Unreachable(said) } else { Failed::Refused(said) })
            }
        }
    }

    fn pair(&self, code: &str) -> Result<(), String> {
        let code: PairingCode = code.parse().map_err(|e: PipeError| e.to_string())?;
        let host = std::fs::read_to_string("/etc/hostname")
            .map(|name| name.trim().to_string())
            .unwrap_or_else(|_| "unknown host".into());
        let answer = self.ask(
            &format!("{}/relay/v1/pair", code.url),
            &code.key,
            &Message::Pair { secret: code.secret.clone(), host },
        );
        let name = match answer {
            Ok(Message::Paired { name }) => name,
            Ok(Message::Refused { reason }) => return Err(format!("the relay refused: {reason}")),
            Ok(_) => return Err("the relay answered with something other than a pairing".into()),
            Err(Failed::Unreachable(why) | Failed::Refused(why)) => return Err(why),
        };
        let pairing = Pairing { url: code.url.clone(), key: code.key.to_string(), name: name.clone() };
        inflow_pipe::write_private(
            &self.dir.join("relay.json"),
            &serde_json::to_vec_pretty(&pairing).expect("a pairing serializes"),
        )
        .map_err(|e| format!("relay.json: {e}"))?;
        println!("Paired with {} as {name:?}.", code.url);
        println!("This bridge is {}; the hub shows the same under Sources, Bridges.", self.identity.key().short());
        Ok(())
    }

    /// Delivers one feed and returns how many of its items were new to the relay.
    fn deliver(&self, channel: &str, feed: &Value) -> Result<usize, Failed> {
        let (pairing, relay) = self.pairing().map_err(Failed::Refused)?;
        let mut state = self.state().map_err(Failed::Refused)?;
        let seq = (jiff::Timestamp::now().as_millisecond() as u64).max(state.seq + 1);
        state.seq = seq;
        // Written before sending: a push that is cut off half way must not leave its number to the next one.
        self.save_state(&state).map_err(Failed::Refused)?;
        let message = Message::Push { seq, channel: channel.to_string(), feed: feed.clone() };
        match self.ask(&format!("{}/relay/v1/push", pairing.url), &relay, &message)? {
            // The number ties the answer to this push: an old "taken" replayed at us proves nothing.
            Message::Ack { seq: taken, stored } if taken == seq => Ok(stored),
            Message::Refused { reason } => Err(Failed::Refused(format!("the relay refused: {reason}"))),
            _ => Err(Failed::Refused("the relay's answer does not belong to this push".into())),
        }
    }

    /// Sends what earlier pushes left behind, oldest first, and stops at the first that still cannot go.
    fn flush(&self) -> Result<(), Failed> {
        #[derive(Deserialize)]
        struct Waiting {
            channel: String,
            feed: Value,
        }
        for path in self.spool() {
            let waiting: Waiting = match read_json(&path) {
                Ok(Some(waiting)) => waiting,
                _ => continue,
            };
            match self.deliver(&waiting.channel, &waiting.feed) {
                Ok(stored) => {
                    say(Level::Info, &format!("{}: {stored} new items delivered from the spool", waiting.channel))
                }
                Err(Failed::Refused(why)) => {
                    say(Level::Error, &format!("{}: dropped from the spool: {why}", waiting.channel))
                }
                Err(unreachable) => return Err(unreachable),
            }
            std::fs::remove_file(&path).ok();
        }
        Ok(())
    }

    fn push(&self, channel: &str, file: Option<&Path>) -> Result<(), String> {
        let mut text = String::new();
        match file {
            Some(path) => text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?,
            None => drop(std::io::stdin().read_to_string(&mut text).map_err(|e| format!("stdin: {e}"))?),
        }
        // Read here as the hub will read it: a mistake is cheapest to find where the feed is made.
        let reading =
            inflow_protocol::read(&text).map_err(|e| format!("this is not a feed of the channel protocol: {e}"))?;
        for issue in &reading.issues {
            eprintln!("warning: {issue}");
        }
        let feed: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        let sent = self.flush().and_then(|()| self.deliver(channel, &feed));
        match sent {
            Ok(stored) => {
                println!("Pushed to {channel}: {} items, {stored} new to the relay.", reading.feed.items.len());
                Ok(())
            }
            Err(Failed::Refused(why)) => Err(why),
            Err(Failed::Unreachable(why)) => {
                let spool = self.dir.join("spool");
                std::fs::create_dir_all(&spool).map_err(|e| format!("{}: {e}", spool.display()))?;
                let name = format!("{:020}-{channel}.json", jiff::Timestamp::now().as_millisecond());
                inflow_pipe::write_private(
                    &spool.join(name),
                    &serde_json::to_vec(&serde_json::json!({ "channel": channel, "feed": feed }))
                        .expect("a feed serializes"),
                )
                .map_err(|e| format!("spool: {e}"))?;
                Err(format!("{why}\nThe feed is kept in the spool; the next push or run delivers it."))
            }
        }
    }

    fn run(&self, config: Option<PathBuf>) -> Result<(), String> {
        let path = config.unwrap_or_else(|| self.dir.join("bridge.json"));
        let config: Config = read_json(&path)?.ok_or_else(|| {
            format!("{} does not exist. It lists the local sources to carry, e.g.\n{{\"channels\": [{{\"name\": \"teams\", \"url\": \"http://127.0.0.1:7200/feed\", \"every\": \"5m\"}}]}}", path.display())
        })?;
        let mut channels = Vec::new();
        for local in config.channels {
            let every = interval(&local.every)?;
            channels.push((local, every, Instant::now(), None::<Instant>));
        }
        if channels.is_empty() {
            return Err(format!("{} names no channels", path.display()));
        }
        self.pairing()?;
        say(Level::Info, &format!("carrying {} channels to the relay", channels.len()));
        loop {
            if !self.spool().is_empty() {
                if let Err(Failed::Unreachable(why)) = self.flush() {
                    say(Level::Warn, &format!("the spool waits: {why}"));
                }
            }
            for (local, every, due, failing_since) in &mut channels {
                if Instant::now() < *due {
                    continue;
                }
                *due = Instant::now() + *every;
                self.carry(local, failing_since);
            }
            std::thread::sleep(Duration::from_secs(1));
        }
    }

    /// One round for one local source: ask it, and push what it has. A source that cannot be asked is news
    /// too: the owner hears of it through the hub's log rather than by missing its updates.
    fn carry(&self, local: &Local, failing_since: &mut Option<Instant>) {
        let cursor = self.state().ok().and_then(|state| state.cursors.get(&local.name).cloned());
        match self.ask_source(local, cursor.as_deref()) {
            Ok((feed, reading_cursor, worth)) => {
                *failing_since = None;
                if !worth {
                    return;
                }
                match self.deliver(&local.name, &feed) {
                    Ok(stored) => {
                        say(Level::Info, &format!("{}: pushed, {stored} new to the relay", local.name));
                        // Only now does the source's cursor move: what was not delivered is asked for again.
                        if let (Some(cursor), Ok(mut state)) = (reading_cursor, self.state()) {
                            state.cursors.insert(local.name.clone(), cursor);
                            self.save_state(&state).ok();
                        }
                    }
                    Err(Failed::Unreachable(why)) => {
                        say(Level::Warn, &format!("{}: not delivered, will ask the source again: {why}", local.name))
                    }
                    Err(Failed::Refused(why)) => say(Level::Error, &format!("{}: {why}", local.name)),
                }
            }
            Err(why) => {
                say(Level::Error, &format!("{}: {why}", local.name));
                // Told once when it starts, then once an hour for as long as it lasts.
                let tell = failing_since.is_none_or(|since| since.elapsed() >= Duration::from_secs(3600));
                if tell {
                    *failing_since = Some(Instant::now());
                    let notice = Notice::new(
                        Level::Error,
                        "source-unreachable",
                        format!("the bridge cannot get the feed from its local source: {why}"),
                    );
                    let feed = Feed {
                        version: JSON_FEED.into(),
                        title: String::new(),
                        home_page_url: None,
                        description: None,
                        items: Vec::new(),
                        inflow: Some(Extension {
                            version: inflow_protocol::VERSION,
                            source: None,
                            source_version: None,
                            cursor: None,
                            notices: vec![notice],
                        }),
                    };
                    if let Err(Failed::Unreachable(why) | Failed::Refused(why)) =
                        self.deliver(&local.name, &serde_json::to_value(feed).expect("a feed serializes"))
                    {
                        say(Level::Warn, &format!("{}: and the relay could not be told: {why}", local.name));
                    }
                }
            }
        }
    }

    /// The feed of a local source, its cursor, and whether there is anything in it worth a push.
    fn ask_source(&self, local: &Local, cursor: Option<&str>) -> Result<(Value, Option<String>, bool), String> {
        let mut request = self.agent.get(&local.url).header("Accept", "application/feed+json, application/json");
        if let Some(cursor) = cursor {
            request = request.query(inflow_protocol::AFTER, cursor);
        }
        if let Some(token) = &local.token {
            request = request.header("Authorization", &format!("Bearer {token}"));
        }
        let mut response = request.call().map_err(|e| format!("{} did not answer: {e}", local.url))?;
        let status = response.status().as_u16();
        let text = response
            .body_mut()
            .with_config()
            .limit(16 * 1024 * 1024)
            .read_to_string()
            .map_err(|e| format!("{} broke off: {e}", local.url))?;
        if !(200..300).contains(&status) {
            let reason = serde_json::from_str::<inflow_protocol::Failure>(&text)
                .map(|failure| format!("{}: {}", failure.error.code, failure.error.message))
                .unwrap_or_else(|_| text.chars().take(200).collect());
            return Err(format!("{} answered HTTP {status}: {reason}", local.url));
        }
        let reading = inflow_protocol::read(&text)
            .map_err(|e| format!("{} does not follow the channel protocol: {e}", local.url))?;
        let extension = reading.feed.inflow.unwrap_or_default();
        let worth = !reading.feed.items.is_empty() || !extension.notices.is_empty() || !reading.issues.is_empty();
        Ok((serde_json::from_str(&text).map_err(|e| e.to_string())?, extension.cursor, worth))
    }
}

/// `30s`, `5m`, `2h`.
fn interval(text: &str) -> Result<Duration, String> {
    let problem = || format!("{text:?} is not an interval; use e.g. 30s, 5m, 2h");
    let text = text.trim();
    let unit = text.chars().last().ok_or_else(problem)?;
    let count: u64 = text[..text.len() - unit.len_utf8()].parse().map_err(|_| problem())?;
    let seconds = match unit {
        's' => count,
        'm' => count * 60,
        'h' => count * 3600,
        _ => return Err(problem()),
    };
    if seconds < 5 {
        return Err(format!("{text:?} is too often; the least is 5s"));
    }
    Ok(Duration::from_secs(seconds))
}
