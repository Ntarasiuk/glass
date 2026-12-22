//! Finding and starting the agents' programs. The service starts with a bare PATH; the
//! person's terminal has theirs, and the agent's own commands should see the same.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::OnceLock;

use tokio::process::Command;

/// The programs looked for on the login shell's PATH.
#[cfg(unix)]
const NAMES: [&str; 2] = ["claude", "codex"];

struct LoginEnv {
    path: Option<String>,
    programs: HashMap<&'static str, PathBuf>,
}

fn login_env() -> &'static LoginEnv {
    static ENV: OnceLock<LoginEnv> = OnceLock::new();
    ENV.get_or_init(|| {
        #[cfg(not(unix))]
        return LoginEnv { path: None, programs: HashMap::new() };
        #[cfg(unix)]
        {
            // Markers around what we want: profiles may print things of their own.
            let mut script = String::from(r#"printf '\n<glass-path>%s</glass-path>\n' "$PATH""#);
            for n in NAMES {
                script.push_str(&format!(r#"; printf '<glass-{n}>%s</glass-{n}>\n' "$(command -v {n})""#));
            }
            let out = std::process::Command::new(crate::terminal::shell_path())
                .args(["-l", "-c", &script])
                .current_dir(crate::home())
                .stdin(Stdio::null())
                .stderr(Stdio::null())
                .output();
            let text = out.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
            read_login(&text)
        }
    })
}

#[cfg(unix)]
fn read_login(text: &str) -> LoginEnv {
    let between = |tag: &str| {
        let (a, b) = (format!("<glass-{tag}>"), format!("</glass-{tag}>"));
        let s = text.rfind(&a)? + a.len();
        let e = text[s..].find(&b)? + s;
        Some(text[s..e].trim().to_owned()).filter(|v| !v.is_empty())
    };
    let programs =
        NAMES.iter().filter_map(|n| Some((*n, between(n).map(PathBuf::from).filter(|p| p.is_absolute() && p.exists())?))).collect();
    LoginEnv { path: between("path"), programs }
}

/// The program `name` to run, if it's installed. `path_env`: for tests, a stand-in for it.
/// `candidates`: where its installers put it, for when the login shell doesn't say.
pub(super) fn find(name: &str, path_env: &str, candidates: Vec<PathBuf>) -> Option<PathBuf> {
    if let Some(p) = std::env::var_os(path_env) {
        return Some(PathBuf::from(p)).filter(|p| p.is_file());
    }
    login_env().programs.get(name).cloned().or_else(|| candidates.into_iter().find(|p| p.is_file()))
}

/// `exe` with the person's environment, in `cwd`, its input and output ours.
pub(super) fn command(exe: &Path, cwd: &Path) -> Command {
    let mut c = Command::new(exe);
    c.current_dir(cwd).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    if let Some(path) = &login_env().path {
        c.env("PATH", path);
    }
    #[cfg(unix)]
    c.process_group(0);
    c
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn reads_past_what_a_profile_prints() {
        let e = read_login("Welcome!\n\n<glass-path>/a:/b</glass-path>\n<glass-claude></glass-claude>\n<glass-codex>/bin/sh</glass-codex>\n");
        assert_eq!(e.path.as_deref(), Some("/a:/b"));
        assert!(!e.programs.contains_key("claude"));
        assert_eq!(e.programs["codex"], PathBuf::from("/bin/sh"));
    }
}
