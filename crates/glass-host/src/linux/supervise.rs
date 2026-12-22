//! Runs the host on a Linux without systemd (MX Linux, Void, Artix, Devuan…): `glass supervise`,
//! which the desktop starts at login, starts the host and starts it again when it exits with an
//! error, until the session ends. One per user: a new one takes over, as a login has a new
//! session to show. SIGHUP restarts the host, SIGTERM stops both.

use std::fs::{File, TryLockError};
use std::io::{Read, Seek, Write};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use tokio::process::Child;
use tokio::signal::unix::{SignalKind, signal};

/// Longer than the host gets to quit ([`stop_host`]).
const HANDOVER: Duration = Duration::from_secs(15);

fn lock_path() -> PathBuf {
    super::log_dir().join("supervisor.lock")
}

/// The running supervisor: it holds the lock on the file its pid is in.
fn running() -> Option<i32> {
    let mut file = File::open(lock_path()).ok()?;
    if !matches!(file.try_lock_shared(), Err(TryLockError::WouldBlock)) {
        return None;
    }
    let mut pid = String::new();
    file.read_to_string(&mut pid).ok()?;
    pid.trim().parse().ok()
}

fn tell(pid: i32, signal: i32) {
    // SAFETY: no memory involved.
    unsafe { libc::kill(pid, signal) };
}

/// Starts a supervisor for `exe` in a session of its own, so it outlives the terminal.
pub fn start(exe: &Path) -> Result<()> {
    let mut cmd = Command::new(exe);
    cmd.arg("supervise").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    // SAFETY: setsid is async-signal-safe.
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    cmd.spawn().context("starting Glass")?;
    Ok(())
}

pub fn restart(exe: &Path) -> Result<()> {
    match running() {
        Some(pid) => {
            tell(pid, libc::SIGHUP);
            Ok(())
        }
        None => start(exe),
    }
}

/// Stops the supervisor and its host, and waits until they're gone.
pub fn stop() {
    let started = Instant::now();
    if let Some(pid) = running() {
        tell(pid, libc::SIGTERM);
        while running() == Some(pid) && started.elapsed() < HANDOVER {
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

/// Becomes the one supervisor, stopping the one there is.
async fn take_over() -> Result<File> {
    let path = lock_path();
    let mut file = File::options().read(true).write(true).create(true).truncate(false).open(&path)?;
    let started = Instant::now();
    let mut told = None;
    while file.try_lock().is_err() {
        anyhow::ensure!(started.elapsed() < HANDOVER, "another `glass supervise` won't stop");
        let pid = running();
        if pid.is_some() && pid != told {
            tell(pid.unwrap(), libc::SIGTERM);
            told = pid;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    file.set_len(0)?;
    file.rewind()?;
    write!(file, "{}", std::process::id())?;
    Ok(file)
}

/// Returns when the desktop session this runs in is over: its display server hung up.
/// `false` if there's none to watch.
fn wait_for_session_end() -> bool {
    let var = |name| std::env::var_os(name).filter(|v| !v.is_empty());
    if let Some(display) = var("WAYLAND_DISPLAY") {
        let path = PathBuf::from(var("XDG_RUNTIME_DIR").unwrap_or_default()).join(display);
        let Ok(mut socket) = UnixStream::connect(path) else { return false };
        let mut buf = [0; 256];
        while socket.read(&mut buf).is_ok_and(|n| n > 0) {}
        return true;
    }
    let Ok((conn, _)) = x11rb::connect(None) else { return false };
    while x11rb::connection::Connection::wait_for_event(&conn).is_ok() {}
    true
}

fn spawn_host(exe: &Path, log: &File) -> Result<Child> {
    Ok(tokio::process::Command::new(exe)
        .env("GLASS_SUPERVISED", "1")
        .stdin(Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log.try_clone()?)
        .spawn()?)
}

async fn stop_host(child: &mut Child) {
    if let Some(pid) = child.id() {
        tell(pid as i32, libc::SIGTERM);
    }
    if tokio::time::timeout(Duration::from_secs(5), child.wait()).await.is_err() {
        let _ = child.kill().await;
    }
}

/// How long to wait before starting the host again, after it failed this many times in a row.
fn back_off(failures: u32) -> Duration {
    Duration::from_secs((2 << failures.min(4)).min(30))
}

pub async fn run() -> Result<()> {
    std::fs::create_dir_all(super::log_dir())?;
    // Before the lock says who to signal.
    let mut restart = signal(SignalKind::hangup())?;
    let mut stop = signal(SignalKind::terminate())?;
    let _lock = take_over().await?;
    // Resolved once: an update replaces the file, and the path then leads to the new one.
    let exe = std::env::current_exe()?.canonicalize()?;
    let mut log = File::options().create(true).write(true).truncate(true).open(super::log_dir().join("supervisor.log"))?;

    let (over, mut session_over) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        if wait_for_session_end() {
            let _ = over.send(());
        } else {
            std::thread::park(); // keeps the channel open
        }
    });

    let mut failures = 0;
    loop {
        let started = Instant::now();
        let mut child = spawn_host(&exe, &log)?;
        tokio::select! {
            status = child.wait() => {
                let status = status?;
                if status.success() {
                    writeln!(log, "glass supervise: the host quit; stopping")?;
                    return Ok(());
                }
                failures = if started.elapsed() < Duration::from_secs(30) { failures + 1 } else { 0 };
                let wait = back_off(failures);
                writeln!(log, "glass supervise: the host exited ({status}); starting it again in {}s", wait.as_secs())?;
                tokio::select! {
                    _ = tokio::time::sleep(wait) => {}
                    _ = restart.recv() => {}
                    _ = stop.recv() => return Ok(()),
                    _ = &mut session_over => return Ok(()),
                }
            }
            _ = restart.recv() => {
                writeln!(log, "glass supervise: restarting the host")?;
                stop_host(&mut child).await;
                failures = 0;
            }
            _ = stop.recv() => {
                writeln!(log, "glass supervise: stopping")?;
                stop_host(&mut child).await;
                return Ok(());
            }
            _ = &mut session_over => {
                writeln!(log, "glass supervise: the desktop session ended; stopping")?;
                stop_host(&mut child).await;
                return Ok(());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failing_host_is_started_less_and_less_often() {
        assert_eq!(back_off(0), Duration::from_secs(2));
        assert_eq!(back_off(2), Duration::from_secs(8));
        assert_eq!(back_off(100), Duration::from_secs(30));
    }
}
