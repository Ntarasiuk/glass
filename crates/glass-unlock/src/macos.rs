use std::ffi::c_void;
use std::io::Read;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use glass_unlock::authdb::{self, run};
use glass_unlock::open::{self, now, uid};
use glass_unlock::store::Store;
use glass_unlock::ticket::{self, Locked, Pin, Settings};
use glass_unlock::{DAEMON, HELPER, LABEL, OPEN_FOR, rule, session};
use serde_json::json;

const HELP: &str = "\
glass-unlock: opens this Mac's lock screen with a passkey. Glass runs it; see `glass unlock`.

As root:
  setup <passkeys>   let these passkeys unlock (base64url of JSON), installing the helper
  off <uid>          forget a user's passkeys, and everything else after the last one
  uninstall          take it all out again

As the user, for tests:
  status             what's set up, and whether the screen is locked
  ask                what a passkey must sign to unlock now
  answer             unlock with the statement and answer on stdin";

pub fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["setup", passkeys] => setup(passkeys),
        ["off", user] => off(user.parse().context("whose?")?),
        ["uninstall"] => uninstall(),
        ["status"] => status(),
        ["ask"] => ask(),
        ["answer"] => answer(),
        ["helper"] => helper(),
        _ => {
            println!("{HELP}");
            Ok(())
        }
    }
}

/// Root in full: macOS's password dialog may give a program root's rights but not its name,
/// and the tools this runs go by the name.
fn as_root() -> Result<()> {
    ensure!(unsafe { libc::geteuid() } == 0 && unsafe { libc::setuid(0) } == 0 && uid() == 0, "run this as root");
    Ok(())
}

// ---- Setting up ----

/// Installs the helper and our rule, or brings them up to date, and pins passkeys beside
/// those already there.
fn setup(passkeys: &str) -> Result<()> {
    as_root()?;
    let pins: Vec<Pin> = serde_json::from_slice(&ticket::unb64(passkeys)?).context("not a list of passkeys")?;
    ensure!(!pins.is_empty(), "no passkeys");
    pins.iter().try_for_each(Pin::check)?;
    // Worked out before anything changes, so a list we don't know stops us here.
    let before = authdb::read(rule::RIGHT)?;
    let after = rule::add(&before)?;

    let store = Store::default();
    let mut settings = store.settings().unwrap_or_default();
    if settings.host.is_empty() {
        let mut id = [0u8; 16];
        std::fs::File::open("/dev/urandom")?.read_exact(&mut id)?;
        settings.host = ticket::b64(&id);
    }
    settings.pins.retain(|old| !pins.iter().any(|p| p.uid == old.uid && p.cred == old.cred));
    settings.pins.extend(pins);
    for user in users(&settings) {
        store.create(user)?;
    }
    store.save_settings(&settings)?;
    if !rule::has_ours(&before) {
        std::fs::write(store.dir().join("rule-before.json"), serde_json::to_vec_pretty(&before)?)?;
    }

    let new = format!("{HELPER}.new");
    run(Command::new("/usr/bin/install").args(["-d", "-o", "root", "-g", "wheel", "-m", "1755"]).arg(Path::new(HELPER).parent().context("no folder")?), b"")?;
    run(Command::new("/usr/bin/install").args(["-o", "root", "-g", "wheel", "-m", "0755"]).arg(std::env::current_exe()?).arg(&new), b"")?;
    std::fs::rename(&new, HELPER)?;

    // Our rule exists, and says no, before the list mentions it.
    authdb::write(rule::NAME, &rule::ours(false))?;
    authdb::write(rule::RIGHT, &after)?;
    ensure!(authdb::listed()?, "macOS didn't keep the rule");
    start(&settings)?;
    println!("Passkeys can unlock this Mac.");
    Ok(())
}

fn users(s: &Settings) -> Vec<u32> {
    let mut users: Vec<u32> = s.pins.iter().map(|p| p.uid).collect();
    users.sort_unstable();
    users.dedup();
    users
}

/// Has launchd run the helper whenever one of the users' inboxes changes.
fn start(settings: &Settings) -> Result<()> {
    let store = Store::default();
    let daemon = json!({
        "Label": LABEL,
        "ProgramArguments": [HELPER, "helper"],
        "WatchPaths": users(settings).into_iter().map(|u| store.inbox(u)).collect::<Vec<_>>(),
        // At startup, and again if it ends badly: either way it starts by closing our rule.
        "RunAtLoad": true,
        "KeepAlive": {"SuccessfulExit": false},
        "ThrottleInterval": 1,
        "ProcessType": "Interactive",
    });
    let new = format!("{DAEMON}.new");
    std::fs::write(&new, authdb::to_plist(&daemon)?)?;
    std::fs::rename(&new, DAEMON)?;
    stop();
    // launchd may still be putting the last one away.
    let mut left = 20;
    while let Err(e) = run(Command::new("/bin/launchctl").args(["bootstrap", "system", DAEMON]), b"") {
        left -= 1;
        ensure!(left > 0, "starting the helper: {e}");
        std::thread::sleep(Duration::from_millis(100));
    }
    Ok(())
}

fn stop() {
    let _ = run(Command::new("/bin/launchctl").args(["bootout", &format!("system/{LABEL}")]), b"");
}

fn off(user: u32) -> Result<()> {
    as_root()?;
    let store = Store::default();
    let Ok(mut settings) = store.settings() else { return uninstall() };
    settings.pins.retain(|p| p.uid != user);
    if settings.pins.is_empty() {
        return uninstall();
    }
    store.save_settings(&settings)?;
    start(&settings)?;
    let inbox = store.inbox(user);
    gone(&inbox.display().to_string(), std::fs::remove_dir_all(&inbox))?;
    println!("Passkeys no longer unlock this Mac for user {user}.");
    Ok(())
}

fn uninstall() -> Result<()> {
    as_root()?;
    stop();
    // The other way round: out of the list first.
    let right = authdb::read(rule::RIGHT)?;
    if rule::has_ours(&right) {
        authdb::write(rule::RIGHT, &rule::remove(&right)?)?;
    }
    if authdb::read(rule::NAME).is_ok() {
        authdb::remove(rule::NAME)?;
    }
    for file in [DAEMON, HELPER] {
        gone(file, std::fs::remove_file(file))?;
    }
    let dir = Store::default().dir().to_owned();
    gone(&dir.display().to_string(), std::fs::remove_dir_all(&dir))?;
    println!("Passkeys no longer unlock this Mac.");
    Ok(())
}

fn gone(what: &str, r: std::io::Result<()>) -> Result<()> {
    match r {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e).with_context(|| what.to_string()),
        _ => Ok(()),
    }
}

// ---- The helper: root, started by launchd when a ticket arrives ----

fn helper() -> Result<()> {
    as_root()?;
    // Whatever stopped the last one, the first thing is a no.
    close();
    match take_ticket() {
        Ok(Some((locked, cred))) => {
            log(&format!("opening for user {}, passkey {cred}", locked.uid));
            let opened = authdb::write(rule::NAME, &rule::ours(true));
            let end = Instant::now() + OPEN_FOR;
            // Until it opens, or it's no longer the same locked screen.
            while opened.is_ok() && Instant::now() < end && session::locked().is_ok_and(|l| l == Some(locked)) {
                std::thread::sleep(Duration::from_millis(20));
            }
            close();
            opened
        }
        Ok(None) => Ok(()),
        // The outermost reason only: the causes can quote the ticket.
        Err(e) => {
            log(&format!("refused a ticket: {e}"));
            Ok(())
        }
    }
}

/// Has our rule say no, however long that takes.
fn close() {
    while !authdb::is_open().is_ok_and(|open| !open) {
        if let Err(e) = authdb::write(rule::NAME, &rule::ours(false)) {
            log(&format!("can't close our rule yet: {e:#}"));
            std::thread::sleep(Duration::from_millis(200));
        }
    }
}

/// The locked screen a good ticket opens, and the passkey that signed it. The ticket is used
/// up either way.
fn take_ticket() -> Result<Option<(Locked, String)>> {
    let store = Store::default();
    // With nothing locked there's nothing to open: a ticket left now fits no later lock.
    let Some(locked) = session::locked()? else { return Ok(None) };
    let waiting = store.ticket(locked.uid);
    if matches!(waiting, Ok(None)) {
        return Ok(None);
    }
    store.drop_ticket(locked.uid);
    let ticket = waiting?.context("no ticket")?;
    let statement = ticket::check(&ticket, &store.settings()?, locked, now()?)?;
    store.use_nonce(&statement.nonce)?;
    Ok(Some((locked, ticket.id)))
}

/// To the system log: log show --predicate 'eventMessage CONTAINS "glass-unlock"'
fn log(line: &str) {
    let line = std::ffi::CString::new(format!("glass-unlock: {line}").replace('\0', "")).unwrap_or_default();
    unsafe { libc::syslog(libc::LOG_AUTH | libc::LOG_NOTICE, c"%s".as_ptr(), line.as_ptr()) };
}

// ---- As the user, for tests: the Glass host does these for a viewer ----

fn status() -> Result<()> {
    let out = json!({
        "helper": Path::new(HELPER).exists() && Path::new(DAEMON).exists(),
        "listed": authdb::listed().unwrap_or(false),
        "open": authdb::is_open().ok(),
        "passkeys": open::settings().ok().flatten().map_or(0, |s| s.pins.iter().filter(|p| p.uid == uid()).count()),
        "locked": session::locked()?.map(|l| json!({"uid": l.uid, "since": l.since})),
    });
    println!("{out:#}");
    Ok(())
}

fn ask() -> Result<()> {
    let ask = open::ask()?.context("not set up, or the screen isn't locked")?;
    println!("{}", serde_json::to_string(&ask)?);
    Ok(())
}

fn answer() -> Result<()> {
    let ticket = serde_json::from_reader(std::io::stdin()).context("not an answer")?;
    open::open(&ticket, press_return)?;
    println!("unlocked");
    Ok(())
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGPreflightPostEventAccess() -> bool;
    fn CGEventCreateKeyboardEvent(source: *const c_void, key: u16, down: bool) -> *mut c_void;
    fn CGEventPost(tap: u32, event: *mut c_void);
    fn CFRelease(object: *mut c_void);
}

/// Presses Return on the lock screen.
fn press_return() -> Result<()> {
    const RETURN: u16 = 36;
    ensure!(unsafe { CGPreflightPostEventAccess() }, "this can't press keys here (Accessibility permission): press Return on the lock screen");
    for down in [true, false] {
        unsafe {
            let e = CGEventCreateKeyboardEvent(std::ptr::null(), RETURN, down);
            ensure!(!e.is_null(), "couldn't make a key press");
            CGEventPost(0, e);
            CFRelease(e);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Ok(())
}
