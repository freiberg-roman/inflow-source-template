//! A buffer on disk for a source that collects updates on its own time: a poller, a webhook, a chat bridge.
//! Items wait here under a rising sequence number until a hub asks for what came after its cursor.

use crate::protocol::Item;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// How many items a buffer holds before the oldest fall out. A hub that stays away longer loses them.
const CAPACITY: usize = 500;

pub struct Buffer<M> {
    path: PathBuf,
    state: State<M>,
}

#[derive(Serialize, Deserialize)]
struct State<M> {
    next: u64,
    items: Vec<(u64, Item)>,
    /// Whatever the source has to remember between requests.
    memory: M,
}

impl<M: Serialize + DeserializeOwned + Default> Buffer<M> {
    /// Opens the buffer for one channel, or starts an empty one. A file that cannot be read is an error:
    /// starting over silently would repeat or lose updates.
    pub fn open(dir: &Path, channel: &str) -> std::io::Result<Self> {
        std::fs::create_dir_all(dir)?;
        let name: String =
            channel.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '.' { c } else { '_' }).collect();
        let path = dir.join(format!("{name}.json"));
        let state = match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| {
                std::io::Error::new(std::io::ErrorKind::InvalidData, format!("{}: {e}", path.display()))
            })?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                State { next: 1, items: Vec::new(), memory: M::default() }
            }
            Err(error) => return Err(error),
        };
        Ok(Buffer { path, state })
    }

    pub fn memory(&self) -> &M {
        &self.state.memory
    }

    pub fn memory_mut(&mut self) -> &mut M {
        &mut self.state.memory
    }

    pub fn push(&mut self, item: Item) {
        self.state.items.push((self.state.next, item));
        self.state.next += 1;
        let excess = self.state.items.len().saturating_sub(CAPACITY);
        self.state.items.drain(..excess);
    }

    /// The items after a hub's cursor and the cursor to hand it. `reset` is true when the cursor is from a
    /// buffer that no longer exists, in which case everything is sent again and the hub drops what it has.
    pub fn after(&self, cursor: Option<&str>) -> (Vec<Item>, String, bool) {
        let last = self.state.next - 1;
        let after = cursor.and_then(|cursor| cursor.parse::<u64>().ok()).unwrap_or(0);
        let reset = after > last;
        let from = if reset { 0 } else { after };
        let items = self.state.items.iter().filter(|(seq, _)| *seq > from).map(|(_, item)| item.clone()).collect();
        (items, last.to_string(), reset)
    }

    /// Writes the buffer beside itself and renames it into place, so a crash leaves the old one whole.
    pub fn save(&self) -> std::io::Result<()> {
        let temporary = self.path.with_extension("json.tmp");
        std::fs::write(&temporary, serde_json::to_vec(&self.state)?)?;
        std::fs::rename(&temporary, &self.path)
    }
}
