//! Runs the host as a systemd user service tied to the graphical session. Desktops that
//! never start `graphical-session.target` (XFCE, most X11 window managers) get an XDG
//! autostart entry that starts the service at login instead. Without systemd, that entry runs
//! `glass supervise` ([`super::supervise`]), which does the service's job.

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result};

use super::supervise;

pub const UNIT: &str = "glass.service";

/// Where to look when it doesn't start, for messages.
pub fn log_hint() -> &'static str {
    if is_supervised() { " Check ~/.local/state/glass/supervisor.log." } else { " Check `journalctl --user -u glass`." }
}

/// Session variables the host needs to reach Wayland or the X server, the portal and
/// PipeWire.
const SESSION_ENV: &[&str] = &[
    "WAYLAND_DISPLAY",
    "XDG_CURRENT_DESKTOP",
    "XDG_SESSION_TYPE",
    "HYPRLAND_INSTANCE_SIGNATURE",
    "DISPLAY",
    "XAUTHORITY",
    "DBUS_SESSION_BUS_ADDRESS",
];

pub fn unit_path() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| crate::home().join(".config"))
        .join("systemd/user")
        .join(UNIT)
}

/// The login-time starter for sessions without `graphical-session.target`.
fn autostart_path() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| crate::home().join(".config"))
        .join("autostart/glass.desktop")
}

/// Whether systemd brings this desktop's graphical session up as a target; when it
/// doesn't, a unit wanted by that target would never start.
fn has_session_target() -> bool {
    systemctl(&["is-active", "--quiet", "graphical-session.target"]).is_ok()
}

/// Whether there's a systemd to run the service. Its user instance out of reach (over some SSH
/// logins, say) isn't a reason to do without: that fails, and says why.
fn has_systemd() -> bool {
    Path::new("/run/systemd/system").exists() || systemctl(&["show-environment"]).is_ok()
}

/// Set up to run without systemd.
fn is_supervised() -> bool {
    std::fs::read_to_string(autostart_path()).is_ok_and(|entry| entry.contains(" supervise\n"))
}

pub fn is_installed() -> bool {
    unit_path().exists() || is_supervised()
}

/// A path as an argument in a desktop entry's `Exec` line.
fn exec_quoted(path: &Path) -> String {
    let mut quoted = String::from("\"");
    for c in path.to_string_lossy().chars() {
        match c {
            // Escaped for the argument, and that backslash for the entry.
            '"' | '`' | '$' => quoted.extend(["\\\\", c.encode_utf8(&mut [0; 4])]),
            '\\' => quoted.push_str("\\\\\\\\"),
            '%' => quoted.push_str("%%"),
            c => quoted.push(c),
        }
    }
    quoted + "\""
}

fn install_supervised(exe: &Path, start_at_login: bool) -> Result<()> {
    // From when this computer ran systemd: started by both, there would be two.
    let _ = std::fs::remove_file(unit_path());
    let _ = std::fs::remove_file(unit_path().with_file_name("graphical-session.target.wants").join(UNIT));
    let entry = format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=Glass\n\
         Comment=Runs the Glass remote desktop host\n\
         Exec={} supervise\n\
         NoDisplay=true\n\
         Hidden={}\n\
         X-GNOME-Autostart-enabled=true\n",
        exec_quoted(exe),
        !start_at_login,
    );
    std::fs::create_dir_all(autostart_path().parent().unwrap())?;
    std::fs::write(autostart_path(), entry)?;
    // Takes over from the one running, if any.
    supervise::start(exe)
}

/// Quiet: what it prints ("Created symlink…") would land on setup's spinner, so it's only
/// in the error.
fn systemctl(args: &[&str]) -> Result<()> {
    let out = Command::new("systemctl")
        .arg("--user")
        .args(args)
        .output()
        .context("systemctl")?;
    anyhow::ensure!(
        out.status.success(),
        "systemctl --user {} failed: {}",
        args.join(" "),
        String::from_utf8_lossy(&out.stderr).trim()
    );
    Ok(())
}

/// Writes the unit for this binary and (re)starts it.
pub fn install(start_at_login: bool) -> Result<()> {
    let exe = std::env::current_exe()?.canonicalize()?;
    if !has_systemd() {
        return install_supervised(&exe, start_at_login);
    }
    supervise::stop();
    let unit = format!(
        "[Unit]\n\
         Description=Glass remote desktop host\n\
         After=graphical-session.target pipewire.service\n\
         PartOf=graphical-session.target\n\
         \n\
         [Service]\n\
         Environment=GLASS_SUPERVISED=1\n\
         ExecStart={exe}\n\
         Restart=on-failure\n\
         RestartSec=2\n\
         \n\
         [Install]\n\
         WantedBy=graphical-session.target\n",
        exe = exe.display(),
    );
    std::fs::create_dir_all(unit_path().parent().unwrap())?;
    std::fs::write(unit_path(), unit)?;

    // Most sessions (uwsm on Omarchy) already export these; importing is harmless if so.
    let present: Vec<&str> = SESSION_ENV
        .iter()
        .copied()
        .filter(|v| std::env::var_os(v).is_some())
        .collect();
    if !present.is_empty() {
        let mut args = vec!["import-environment"];
        args.extend(present);
        let _ = systemctl(&args);
    }
    systemctl(&["daemon-reload"])?;
    if start_at_login {
        systemctl(&["enable", UNIT])?;
    } else {
        let _ = systemctl(&["disable", UNIT]);
    }
    if start_at_login && !has_session_target() {
        // The desktop runs this at login: it hands the session's variables to systemd,
        // then starts the service.
        let entry = format!(
            "[Desktop Entry]\n\
             Type=Application\n\
             Name=Glass\n\
             Comment=Starts the Glass remote desktop host\n\
             Exec=sh -c \"systemctl --user import-environment {vars}; systemctl --user restart {UNIT}\"\n\
             NoDisplay=true\n\
             X-GNOME-Autostart-enabled=true\n",
            vars = SESSION_ENV.join(" "),
        );
        std::fs::create_dir_all(autostart_path().parent().unwrap())?;
        std::fs::write(autostart_path(), entry)?;
    } else {
        let _ = std::fs::remove_file(autostart_path());
    }
    restart()
}

pub fn restart() -> Result<()> {
    if is_supervised() {
        return supervise::restart(&std::env::current_exe()?.canonicalize()?);
    }
    systemctl(&["restart", UNIT])
}

pub fn uninstall() -> Result<()> {
    supervise::stop();
    let _ = systemctl(&["disable", "--now", UNIT]);
    if unit_path().exists() {
        std::fs::remove_file(unit_path())?;
    }
    let _ = std::fs::remove_file(autostart_path());
    let _ = systemctl(&["daemon-reload"]);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_survives_the_desktop_entry() {
        assert_eq!(exec_quoted(Path::new("/home/jo/.glass/bin/glass")), r#""/home/jo/.glass/bin/glass""#);
        assert_eq!(exec_quoted(Path::new("/a b/50%/$x")), r#""/a b/50%%/\\$x""#);
    }
}
