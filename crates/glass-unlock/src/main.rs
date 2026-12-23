//! `glass-unlock`: the root side of unlocking with a passkey. Sets it up and takes it out
//! again, and is the helper that checks a ticket and opens the screen.

#[cfg(target_os = "macos")]
mod macos;

#[cfg(target_os = "macos")]
fn main() -> anyhow::Result<()> {
    macos::main()
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("glass-unlock is for Macs");
    std::process::exit(1);
}
