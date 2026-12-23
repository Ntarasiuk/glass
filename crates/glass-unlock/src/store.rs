//! Files. The settings and the record of used tickets belong to root, so nothing running as
//! the user can pin a passkey or use a ticket twice. The inbox belongs to the user, so
//! everything read from it is untrusted until [`crate::ticket::check`] says otherwise.

use std::fs::{DirBuilder, File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use anyhow::{Context, Result, bail, ensure};

use crate::ticket::{Settings, Ticket};

/// Everything we keep. The parent is root's, so nobody else can swap this folder.
pub const DIR: &str = "/Library/Application Support/Glass Unlock";
const SETTINGS_MAX: u64 = 64 << 10;
const TICKET_MAX: u64 = 16 << 10;
/// Used tickets are forgotten after this; each expired long before.
const USED_KEPT: Duration = Duration::from_secs(24 * 3600);

pub struct Store {
    dir: PathBuf,
    /// Who the trusted files must belong to: root, except in tests.
    owner: u32,
}

impl Default for Store {
    fn default() -> Self {
        Self { dir: DIR.into(), owner: 0 }
    }
}

impl Store {
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn settings_path(&self) -> PathBuf {
        self.dir.join("settings.json")
    }

    pub fn inbox(&self, uid: u32) -> PathBuf {
        self.dir.join("inbox").join(uid.to_string())
    }

    fn ticket_path(&self, uid: u32) -> PathBuf {
        self.inbox(uid).join("ticket.json")
    }

    /// The pinned passkeys. Refused if anyone but root could have written them.
    pub fn settings(&self) -> Result<Settings> {
        let dir = std::fs::symlink_metadata(&self.dir)?;
        ensure!(dir.is_dir() && dir.uid() == self.owner && dir.mode() & 0o022 == 0, "the settings folder isn't only root's to change");
        let bytes = read_file(&self.settings_path(), self.owner, SETTINGS_MAX)?;
        serde_json::from_slice(&bytes).context("bad settings")
    }

    pub fn save_settings(&self, s: &Settings) -> Result<()> {
        write_file(&self.settings_path(), &serde_json::to_vec_pretty(s)?, 0o644)
    }

    /// Makes the folders (as root), the inbox being `uid`'s.
    pub fn create(&self, uid: u32) -> Result<()> {
        for (dir, mode) in [(self.dir.clone(), 0o755), (self.dir.join("used"), 0o700), (self.dir.join("inbox"), 0o755), (self.inbox(uid), 0o700)] {
            match DirBuilder::new().mode(mode).create(&dir) {
                Err(e) if e.kind() != ErrorKind::AlreadyExists => return Err(e).with_context(|| dir.display().to_string()),
                _ => {}
            }
            ensure!(std::fs::symlink_metadata(&dir)?.is_dir(), "{} isn't a folder", dir.display());
        }
        std::os::unix::fs::chown(self.inbox(uid), Some(uid), None)?;
        Ok(())
    }

    /// The ticket waiting for `uid`, if there is one.
    pub fn ticket(&self, uid: u32) -> Result<Option<Ticket>> {
        let path = self.ticket_path(uid);
        if let Err(e) = std::fs::symlink_metadata(&path)
            && e.kind() == ErrorKind::NotFound
        {
            return Ok(None);
        }
        let bytes = read_file(&path, uid, TICKET_MAX)?;
        serde_json::from_slice(&bytes).context("bad ticket").map(Some)
    }

    /// Leaves a ticket for the helper (as the user).
    pub fn put_ticket(&self, uid: u32, t: &Ticket) -> Result<()> {
        write_file(&self.ticket_path(uid), &serde_json::to_vec(t)?, 0o600)
    }

    /// Removes the waiting ticket, used or refused.
    pub fn drop_ticket(&self, uid: u32) {
        let _ = std::fs::remove_file(self.ticket_path(uid));
    }

    /// Records `nonce` as used; an error if it already was, or can't be recorded. The file's
    /// name is the record, so there's nothing to parse and two at once can't both win.
    pub fn use_nonce(&self, nonce: &str) -> Result<()> {
        ensure!(!nonce.is_empty() && nonce.len() <= 64 && nonce.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'), "bad nonce");
        let used = self.dir.join("used");
        let old = |f: &std::fs::DirEntry| f.metadata().and_then(|m| m.modified()).is_ok_and(|t| SystemTime::now().duration_since(t).is_ok_and(|age| age > USED_KEPT));
        for f in std::fs::read_dir(&used)?.flatten().filter(old) {
            let _ = std::fs::remove_file(f.path());
        }
        match OpenOptions::new().write(true).create_new(true).mode(0o600).open(used.join(format!("n{nonce}"))) {
            Ok(f) => Ok(f.sync_all()?),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => bail!("already used"),
            Err(e) => Err(e).context("can't record the ticket as used"),
        }
    }
}

/// Reads a small plain file that belongs to `owner` and that nobody else can write. Never
/// follows a link in the last place, or waits on a pipe.
fn read_file(path: &Path, owner: u32, max: u64) -> Result<Vec<u8>> {
    let f = OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path)?;
    let m = f.metadata()?;
    ensure!(m.is_file() && m.nlink() == 1, "not a plain file");
    ensure!(m.uid() == owner && m.mode() & 0o022 == 0, "someone else could have written it");
    let mut bytes = Vec::new();
    f.take(max + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= max, "too big");
    Ok(bytes)
}

/// Writes a file whole or not at all.
fn write_file(path: &Path, bytes: &[u8], mode: u32) -> Result<()> {
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    let _ = std::fs::remove_file(&tmp);
    let mut f: File = OpenOptions::new().write(true).create_new(true).mode(mode).open(&tmp).with_context(|| tmp.display().to_string())?;
    f.write_all(bytes)?;
    f.sync_all()?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::{PermissionsExt, symlink};

    use super::*;

    fn me() -> u32 {
        unsafe { libc::getuid() }
    }

    fn scratch(name: &str) -> Store {
        let dir = std::env::temp_dir().join(format!("glass-unlock-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let s = Store { dir, owner: me() };
        s.create(me()).unwrap();
        s
    }

    fn ticket() -> Ticket {
        Ticket { statement: "s".into(), id: "i".into(), client_data: "c".into(), authenticator_data: "a".into(), signature: "g".into() }
    }

    #[test]
    fn a_ticket_waits_until_dropped() {
        let s = scratch("waits");
        assert!(s.ticket(me()).unwrap().is_none());
        s.put_ticket(me(), &ticket()).unwrap();
        assert_eq!(s.ticket(me()).unwrap().unwrap().statement, "s");
        s.drop_ticket(me());
        assert!(s.ticket(me()).unwrap().is_none());
    }

    #[test]
    fn a_nonce_is_used_once() {
        let s = scratch("once");
        s.use_nonce("abc_-1").unwrap();
        assert_eq!(s.use_nonce("abc_-1").unwrap_err().to_string(), "already used");
        s.use_nonce("abd").unwrap();
        for bad in ["", "../x", "a/b", "a.b"] {
            assert!(s.use_nonce(bad).is_err());
        }
        // Nowhere to record it: refused, not let through.
        std::fs::remove_dir_all(s.dir.join("used")).unwrap();
        assert!(s.use_nonce("abe").is_err());
    }

    #[test]
    fn links_pipes_and_big_files_in_the_inbox_are_refused() {
        let s = scratch("odd");
        let path = s.ticket_path(me());
        let real = s.dir.join("real.json");
        std::fs::write(&real, serde_json::to_vec(&ticket()).unwrap()).unwrap();
        symlink(&real, &path).unwrap();
        assert!(s.ticket(me()).is_err());
        s.drop_ticket(me());
        assert!(real.exists());
        std::fs::hard_link(&real, &path).unwrap();
        assert!(s.ticket(me()).is_err());
        s.drop_ticket(me());
        // Opening a pipe nobody writes to would wait forever.
        let c = std::ffi::CString::new(path.to_str().unwrap()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
        assert!(s.ticket(me()).is_err());
        s.drop_ticket(me());
        std::fs::write(&path, vec![b' '; TICKET_MAX as usize + 1]).unwrap();
        assert!(s.ticket(me()).is_err());
    }

    #[test]
    fn settings_others_could_change_are_refused() {
        let s = scratch("settings");
        s.save_settings(&Settings { host: "h".into(), pins: vec![] }).unwrap();
        assert_eq!(s.settings().unwrap().host, "h");
        let chmod = |p: &Path, mode| std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode)).unwrap();
        chmod(&s.settings_path(), 0o664);
        assert!(s.settings().is_err());
        chmod(&s.settings_path(), 0o644);
        chmod(&s.dir, 0o777);
        assert!(s.settings().is_err());
        chmod(&s.dir, 0o755);
        // Someone else's file.
        assert!(Store { dir: s.dir.clone(), owner: me() + 1 }.settings().is_err());
    }
}
