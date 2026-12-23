//! macOS's authorization rules, through its own `security` tool.

use std::io::Write;
use std::process::{Command, Stdio};

use anyhow::{Context, Result, ensure};
use serde_json::Value;

use crate::rule;

/// Runs a system tool, giving it `input` and returning what it prints.
pub fn run(cmd: &mut Command, input: &[u8]) -> Result<Vec<u8>> {
    let mut child = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    child.stdin.take().context("no stdin")?.write_all(input)?;
    let out = child.wait_with_output()?;
    ensure!(out.status.success(), "{:?} failed: {}", cmd.get_program(), String::from_utf8_lossy(&out.stderr).trim());
    Ok(out.stdout)
}

pub fn to_plist(v: &Value) -> Result<Vec<u8>> {
    run(Command::new("/usr/bin/plutil").args(["-convert", "xml1", "-o", "-", "-"]), &serde_json::to_vec(v)?)
}

pub fn read(name: &str) -> Result<Value> {
    let plist = run(Command::new("/usr/bin/security").args(["authorizationdb", "read", name]), b"")?;
    let json = run(Command::new("/usr/bin/plutil").args(["-convert", "json", "-o", "-", "-"]), &plist)?;
    Ok(serde_json::from_slice(&json)?)
}

/// As root.
pub fn write(name: &str, right: &Value) -> Result<()> {
    let plist = to_plist(right)?;
    run(Command::new("/usr/bin/security").args(["authorizationdb", "write", name]), &plist).with_context(|| format!("writing {name}"))?;
    Ok(())
}

/// As root.
pub fn remove(name: &str) -> Result<()> {
    run(Command::new("/usr/bin/security").args(["authorizationdb", "remove", name]), b"").map(drop)
}

/// Does our rule say yes just now?
pub fn is_open() -> Result<bool> {
    Ok(rule::is_open(&read(rule::NAME)?))
}

/// Is our rule in the lock screen's list? Another app that saves the list and puts it back
/// can drop it.
pub fn listed() -> Result<bool> {
    Ok(rule::has_ours(&read(rule::RIGHT)?))
}
