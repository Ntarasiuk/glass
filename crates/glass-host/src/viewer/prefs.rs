//! What the viewer remembers for each computer: whether ⌘ is Control there, and whether to
//! play its sound. Kept in `viewer.json` in the config folder.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct MachinePrefs {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub swap: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio: Option<bool>,
    /// How loud its sound plays here, 0..1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume: Option<f32>,
    /// The bar shows the stream's numbers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stats: Option<bool>,
    /// Streams at the computer's own size, not this window's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub full_size: Option<bool>,
    /// A smaller picture, for slow networks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub low_data: Option<bool>,
    /// The coding agent panel, as it was left.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chats: Option<ChatPrefs>,
    /// The toolbar is put away in a window ([`EVERY`] computer's).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bar_hidden: Option<bool>,
    /// Shortcuts added to the menu ([`EVERY`] computer's): their name and keycodes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shortcuts: Vec<(String, Vec<u16>)>,
    /// A guest pass a link was traded for (and when it runs out, unix seconds).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pass: Option<(String, u64)>,
    /// Its access token, typed here once (as a browser remembers it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
}

/// What's remembered whichever computer it is, kept under a name none has.
pub const EVERY: &str = "*";

/// The coding agent panel's choices: which agent, where and how it works, what was open.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ChatPrefs {
    pub open: bool,
    /// The open chat, and its title (numbers start over when Glass restarts there).
    pub chat: Option<(u64, String)>,
    pub cwd: Option<String>,
    pub provider: Option<String>,
    pub mode: Option<String>,
    pub model: Option<String>,
    pub codex_mode: Option<String>,
    pub codex_model: Option<String>,
    pub steps: Option<String>,
}

fn path() -> std::path::PathBuf {
    crate::config_dir().join("viewer.json")
}

/// A pass still good for this computer.
pub fn pass(dns: &str) -> Option<String> {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
    load(dns).pass.filter(|(_, exp)| *exp > now).map(|(p, _)| p)
}

fn load_all() -> HashMap<String, MachinePrefs> {
    std::fs::read(path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

pub fn load(dns: &str) -> MachinePrefs {
    load_all().remove(dns).unwrap_or_default()
}

pub fn update(dns: &str, f: impl FnOnce(&mut MachinePrefs)) {
    let mut all = load_all();
    f(all.entry(dns.to_string()).or_default());
    if let Ok(json) = serde_json::to_vec_pretty(&all) {
        let _ = std::fs::create_dir_all(crate::config_dir());
        let _ = write_private(&path(), &json);
    }
}

pub(super) fn write_private(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    opts.open(path)?.write_all(bytes)
}
