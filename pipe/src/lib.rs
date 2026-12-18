//! The pipe between a bridge and a relay.
//!
//! A source that lives where the hub cannot reach (behind a VPN, on a laptop) publishes through a bridge:
//! a small program beside it that dials out to the relay beside the hub. Both ends hold a Curve25519 key
//! pair and know the other's public key from pairing, the way two Syncthing devices know each other's ids.
//! Every message is a NaCl box between those two keys: only the two of them can read it, and only the two of
//! them can have written it. TLS still carries it, but nothing rests on TLS: a proxy that opens TLS, or a
//! certificate authority that lies, sees and changes nothing.
//!
//! PROTOCOL.md, part 2, is the specification. This crate is its keys, its envelope and its messages.

use crypto_box::aead::Aead;
use crypto_box::{Nonce, PublicKey, SalsaBox, SecretKey};
use data_encoding::{BASE32_NOPAD, BASE64URL_NOPAD};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::path::Path;
use std::str::FromStr;

/// The version in a pairing code and in the paths of a relay's public side.
pub const VERSION: u32 = 1;
const CODE: &str = "inflow-pair-1.";

/// A public key: what a bridge or a relay is known by. Written as 52 base32 characters.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Key([u8; 32]);

impl fmt::Display for Key {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&BASE32_NOPAD.encode(&self.0).to_lowercase())
    }
}

impl fmt::Debug for Key {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "Key({self})")
    }
}

impl FromStr for Key {
    type Err = Error;

    fn from_str(text: &str) -> Result<Self, Error> {
        let bytes = BASE32_NOPAD
            .decode(text.trim().to_uppercase().as_bytes())
            .map_err(|_| Error::Malformed("a key is 52 base32 characters"))?;
        Ok(Key(bytes.try_into().map_err(|_| Error::Malformed("a key is 32 bytes"))?))
    }
}

impl Key {
    /// The first characters, in groups: enough for a person to tell two keys apart.
    pub fn short(&self) -> String {
        let text = self.to_string();
        format!("{}-{}-{}", &text[..4], &text[4..8], &text[8..12])
    }
}

#[derive(Debug, PartialEq)]
pub enum Error {
    /// Not the shape the protocol gives it.
    Malformed(&'static str),
    /// The box does not open: it was not sealed by the key it names for this key, or it was changed on the way.
    NotOpened,
    /// It opened, but it comes from someone other than the key that was expected.
    Stranger,
    Io(String),
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Malformed(what) => write!(formatter, "malformed: {what}"),
            Error::NotOpened => {
                formatter.write_str("the message does not open: it was not sealed by the key it names, for this key")
            }
            Error::Stranger => formatter.write_str("the message comes from a key other than the one paired with"),
            Error::Io(what) => formatter.write_str(what),
        }
    }
}

impl std::error::Error for Error {}

/// A sealed message on the wire: who sealed it, the nonce, and the box.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Envelope {
    pub from: String,
    pub nonce: String,
    pub sealed: String,
}

/// What travels inside an envelope. The kind is part of what is sealed: both directions use the same shared
/// key, so without it an answer could be handed back to its sender as if it were a request.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Message {
    /// Bridge to relay: register my key. `secret` is from the pairing code and works once.
    Pair { secret: String, host: String },
    /// Relay to bridge: your key is registered under this name.
    Paired { name: String },
    /// Bridge to relay: a channel's feed (a document of the channel protocol). `seq` rises with every push
    /// of a bridge; the relay refuses one it has seen.
    Push { seq: u64, channel: String, feed: serde_json::Value },
    /// Relay to bridge: the push with this `seq` is in the buffer.
    Ack { seq: u64, stored: usize },
    /// Relay to bridge: no, and why.
    Refused { reason: String },
}

/// A key pair, and so an end of the pipe.
pub struct Identity {
    secret: SecretKey,
}

#[derive(Serialize, Deserialize)]
struct Stored {
    secret: String,
}

fn random<const N: usize>() -> [u8; N] {
    let mut bytes = [0u8; N];
    getrandom::fill(&mut bytes).expect("the system has randomness");
    bytes
}

impl Identity {
    pub fn generate() -> Identity {
        Identity { secret: SecretKey::from_bytes(random::<32>()) }
    }

    /// Reads the key pair from a file, or makes one and writes it there, readable by its owner alone.
    pub fn load_or_create(path: &Path) -> Result<Identity, Error> {
        let io = |e: std::io::Error| Error::Io(format!("{}: {e}", path.display()));
        match std::fs::read(path) {
            Ok(bytes) => {
                let stored: Stored = serde_json::from_slice(&bytes)
                    .map_err(|_| Error::Io(format!("{} is not a key file", path.display())))?;
                let secret = BASE32_NOPAD
                    .decode(stored.secret.as_bytes())
                    .ok()
                    .and_then(|bytes| <[u8; 32]>::try_from(bytes).ok());
                Ok(Identity {
                    secret: SecretKey::from_bytes(
                        secret.ok_or_else(|| Error::Io(format!("{} is not a key file", path.display())))?,
                    ),
                })
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let identity = Identity::generate();
                if let Some(parent) = path.parent() {
                    std::fs::create_dir_all(parent).map_err(io)?;
                }
                let stored = Stored { secret: BASE32_NOPAD.encode(&identity.secret.to_bytes()) };
                write_private(path, &serde_json::to_vec(&stored).expect("a key serializes")).map_err(io)?;
                Ok(identity)
            }
            Err(error) => Err(io(error)),
        }
    }

    pub fn key(&self) -> Key {
        Key(self.secret.public_key().to_bytes())
    }

    /// Seals a message for one key. Nobody else can open it, and whoever opens it knows this key sealed it.
    pub fn seal(&self, to: &Key, message: &Message) -> Envelope {
        let nonce = random::<24>();
        let plain = serde_json::to_vec(message).expect("a message serializes");
        let sealed = SalsaBox::new(&PublicKey::from_bytes(to.0), &self.secret)
            .encrypt(Nonce::from_slice(&nonce), plain.as_slice())
            .expect("sealing cannot fail");
        Envelope {
            from: self.key().to_string(),
            nonce: BASE64URL_NOPAD.encode(&nonce),
            sealed: BASE64URL_NOPAD.encode(&sealed),
        }
    }

    /// Opens an envelope sealed for this key, and says who sealed it. With `expected`, anyone else is a
    /// stranger before a single byte is decrypted.
    pub fn open(&self, envelope: &Envelope, expected: Option<&Key>) -> Result<(Key, Message), Error> {
        let from: Key = envelope.from.parse()?;
        if expected.is_some_and(|expected| *expected != from) {
            return Err(Error::Stranger);
        }
        let nonce: [u8; 24] = BASE64URL_NOPAD
            .decode(envelope.nonce.as_bytes())
            .ok()
            .and_then(|bytes| bytes.try_into().ok())
            .ok_or(Error::Malformed("a nonce is 24 bytes"))?;
        let sealed =
            BASE64URL_NOPAD.decode(envelope.sealed.as_bytes()).map_err(|_| Error::Malformed("the box is base64url"))?;
        let plain = SalsaBox::new(&PublicKey::from_bytes(from.0), &self.secret)
            .decrypt(Nonce::from_slice(&nonce), sealed.as_slice())
            .map_err(|_| Error::NotOpened)?;
        let message = serde_json::from_slice(&plain)
            .map_err(|_| Error::Malformed("the box holds no message of this protocol"))?;
        Ok((from, message))
    }
}

/// Writes a file only its owner can read.
pub fn write_private(path: &Path, contents: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let temporary = path.with_extension("part");
    let mut file = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&temporary)?;
    file.write_all(contents)?;
    file.sync_all()?;
    std::fs::rename(&temporary, path)
}

/// What the owner carries from the hub to a bridge, once: where the relay is, which key is the relay's, and
/// the secret that lets one key register. Everything a bridge needs to know it talks to the right relay, and
/// everything the relay needs to know the owner sent it.
#[derive(Clone, Debug, PartialEq)]
pub struct PairingCode {
    pub url: String,
    pub key: Key,
    pub secret: String,
}

#[derive(Serialize, Deserialize)]
struct CodeBody {
    u: String,
    k: String,
    s: String,
}

impl PairingCode {
    /// A code with a fresh secret of 128 random bits.
    pub fn new(url: &str, key: Key) -> PairingCode {
        PairingCode {
            url: url.trim_end_matches('/').to_string(),
            key,
            secret: BASE32_NOPAD.encode(&random::<16>()).to_lowercase(),
        }
    }
}

impl fmt::Display for PairingCode {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let body = CodeBody { u: self.url.clone(), k: self.key.to_string(), s: self.secret.clone() };
        write!(formatter, "{CODE}{}", BASE64URL_NOPAD.encode(&serde_json::to_vec(&body).expect("a code serializes")))
    }
}

impl FromStr for PairingCode {
    type Err = Error;

    fn from_str(text: &str) -> Result<Self, Error> {
        let body =
            text.trim().strip_prefix(CODE).ok_or(Error::Malformed("a pairing code starts with inflow-pair-1."))?;
        let body = BASE64URL_NOPAD
            .decode(body.as_bytes())
            .map_err(|_| Error::Malformed("the pairing code is cut off or mistyped"))?;
        let body: CodeBody =
            serde_json::from_slice(&body).map_err(|_| Error::Malformed("the pairing code is cut off or mistyped"))?;
        if !(body.u.starts_with("https://") || body.u.starts_with("http://")) {
            return Err(Error::Malformed("the pairing code names no relay address"));
        }
        Ok(PairingCode { url: body.u, key: body.k.parse()?, secret: body.s })
    }
}

/// Whether two secrets are the same, in time that does not depend on where they differ.
pub fn same(a: &[u8], b: &[u8]) -> bool {
    use subtle::ConstantTimeEq;
    bool::from(a.ct_eq(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn push() -> Message {
        Message::Push { seq: 7, channel: "teams".into(), feed: serde_json::json!({ "items": [] }) }
    }

    #[test]
    fn the_two_ends_read_each_other() {
        let (bridge, relay) = (Identity::generate(), Identity::generate());
        let envelope = bridge.seal(&relay.key(), &push());
        let (from, message) = relay.open(&envelope, None).unwrap();
        assert_eq!(from, bridge.key());
        assert_eq!(message, push());
        let answer = relay.seal(&bridge.key(), &Message::Ack { seq: 7, stored: 0 });
        assert_eq!(bridge.open(&answer, Some(&relay.key())).unwrap().1, Message::Ack { seq: 7, stored: 0 });
    }

    #[test]
    fn nobody_else_reads_or_writes() {
        let (bridge, relay, other) = (Identity::generate(), Identity::generate(), Identity::generate());
        let envelope = bridge.seal(&relay.key(), &push());
        // Someone else cannot open it.
        assert_eq!(other.open(&envelope, None).unwrap_err(), Error::NotOpened);
        // Someone else cannot pass their own message off as the bridge's.
        let mut forged = other.seal(&relay.key(), &push());
        forged.from = bridge.key().to_string();
        assert_eq!(relay.open(&forged, None).unwrap_err(), Error::NotOpened);
        // A message changed on the way does not open.
        let mut changed = envelope.clone();
        let mut bytes = BASE64URL_NOPAD.decode(changed.sealed.as_bytes()).unwrap();
        bytes[20] ^= 1;
        changed.sealed = BASE64URL_NOPAD.encode(&bytes);
        assert_eq!(relay.open(&changed, None).unwrap_err(), Error::NotOpened);
        // A bridge that expects its relay does not listen to anyone else, even to a well-sealed message.
        let stranger = other.seal(&bridge.key(), &Message::Ack { seq: 7, stored: 0 });
        assert_eq!(bridge.open(&stranger, Some(&relay.key())).unwrap_err(), Error::Stranger);
    }

    #[test]
    fn an_answer_is_not_a_request() {
        // Both directions share one key, so an answer handed back to the relay opens. What it holds is still
        // an answer, and the relay acts on requests only.
        let (bridge, relay) = (Identity::generate(), Identity::generate());
        let mut answer = relay.seal(&bridge.key(), &Message::Ack { seq: 7, stored: 0 });
        answer.from = bridge.key().to_string();
        let (_, message) = relay.open(&answer, None).unwrap();
        assert!(matches!(message, Message::Ack { .. }));
    }

    #[test]
    fn pairing_codes_survive_the_clipboard() {
        let relay = Identity::generate();
        let code = PairingCode::new("https://flow.example.com/", relay.key());
        let text = format!("  {code}\n");
        assert_eq!(text.parse::<PairingCode>().unwrap(), code);
        assert_eq!(code.url, "https://flow.example.com");
        assert_eq!(code.secret.len(), 26);
        assert!("inflow-pair-1.AAAA".parse::<PairingCode>().is_err());
        assert!(text.trim()[..40].parse::<PairingCode>().is_err());
    }

    #[test]
    fn keys_are_written_and_read() {
        let key = Identity::generate().key();
        assert_eq!(key.to_string().len(), 52);
        assert_eq!(key.to_string().parse::<Key>().unwrap(), key);
        assert_eq!(key.to_string().to_uppercase().parse::<Key>().unwrap(), key);
        assert!("abc".parse::<Key>().is_err());
        let dir = std::env::temp_dir().join(format!("inflow-pipe-test-{}", std::process::id()));
        let path = dir.join("identity.json");
        let first = Identity::load_or_create(&path).unwrap();
        let second = Identity::load_or_create(&path).unwrap();
        assert_eq!(first.key(), second.key());
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        std::fs::remove_dir_all(&dir).ok();
    }
}
