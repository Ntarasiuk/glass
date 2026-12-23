//! Unlocks a Mac's lock screen with a passkey (issue #339).
//!
//! Glass never sees the Mac's password. macOS asks a list of rules whether the lock screen may
//! open (`system.login.screensaver`); ours is in it, and says no. When the user's Glass leaves
//! a ticket signed, with Face ID, a fingerprint or a PIN, by a passkey the owner pinned as
//! root, a small root helper checks it and has our rule say yes until the screen opens, five
//! seconds at most. The password prompt works as always, before, during and after.
//!
//! - [`ticket`]: what a passkey signs, and every check on it. No I/O.
//! - [`store`]: the root-owned settings, the inbox a ticket is left in, and the record of
//!   tickets already used.
//! - [`rule`]: our rule, and adding it to macOS's list without touching other apps' rules.
//! - `session`: whether the screen is locked, for whom and since when, as the kernel has it.
//! - `open`: the user's side, which the Glass host runs for a viewer.
//! - The `glass-unlock` program is the root side: setting up, and the helper.
//!
//! Why not an authorization plug-in, the documented way in? It was tried first, on macOS
//! 26.6, and fails badly both ways. If the plug-in crashes, the right password no longer
//! opens the screen. If its bundle is deleted and its rule isn't, macOS runs a stand-in that
//! says yes, and any password opens the screen, or none. Here nothing of ours runs inside
//! macOS's sign-in.

#[cfg(target_os = "macos")]
pub mod authdb;
#[cfg(target_os = "macos")]
pub mod open;
pub mod rule;
#[cfg(target_os = "macos")]
pub mod session;
#[cfg(unix)]
pub mod store;
pub mod ticket;

pub const LABEL: &str = "dev.glassdesk.unlock";
pub const HELPER: &str = "/Library/PrivilegedHelperTools/dev.glassdesk.unlock";
pub const DAEMON: &str = "/Library/LaunchDaemons/dev.glassdesk.unlock.plist";
/// How long our rule may say yes, waiting for the lock screen to ask.
pub const OPEN_FOR: std::time::Duration = std::time::Duration::from_secs(5);
