# glass-unlock

Opens a Mac's lock screen with a passkey (Face ID, a fingerprint or a PIN) from a viewer, [#339](https://github.com/Ntarasiuk/glass/issues/339). Glass never sees the Mac's password. Off until `glass unlock on`, the Glass app or a viewer sets it up, with an administrator's password.

## How it works

1. While someone who may type is viewing and the screen is locked, the host (`crates/glass-host/src/unlock.rs`) sends them a statement naming this Mac, the user, this locking of the screen and a nonce, good for two minutes. The passkey signs its hash (`web/unlock.js`).
2. The host leaves the signed ticket for a root helper, which launchd starts.
3. The helper checks it against passkeys pinned as root, uses up the nonce, and turns our entry in `system.login.screensaver` from `deny` to `allow`.
4. The host presses Return on the empty password field. macOS asks its rules and opens the screen.
5. The helper turns the rule back to `deny` at once, or after five seconds if nothing asked.

The library has every check, and the user's side (`open.rs`) the host calls. The `glass-unlock` program, shipped in `share/glass`, sets it up as root and is the helper.

## What we learned (macOS 26.6.2, SIP on)

- **An authorization plug-in isn't safe here.** If it crashes, the right password stops working. If its bundle is deleted but its rule stays, macOS runs a stand-in that says yes: any password opens the screen, or none.
- **macOS keeps your keys closed after a passkey unlock.** About ten seconds after locking, it closes the user's data-protection keys, and only the password opens them again. The desktop and login keychain work; keys and keychain items kept "when unlocked" don't, until you lock and unlock with the password. The viewer says so when it's set up and after each unlock, the app in its settings.
- A plug-in can't pass a password to the login window either: it uses only what was typed.
- It opens the lock screen only. After a restart, FileVault and the login window still need the password.

## Testing

- `cargo test -p glass-unlock` for the checks, `tests/e2e/unlock.spec.mjs` for the host and viewer with a pretend Mac.
- `vm/test.sh` for the real lock screen, and `vm/viewer.mjs` for the real host unlocked from Chrome, in a macOS VM you can throw away. Don't try it first on a Mac you need.

## Left to do

- Try it on real hardware, with a real phone, and on macOS 14 and 15.
- The Android app has no button yet.
- The Glass app's passkey is a file only its user can read, and the app asks for Touch ID or Windows Hello before using it. A program running as that user could use it without asking; a phone's passkey can't be used that way.
- What a passkey signs names the Mac by a random id, which the viewer can't show. A computer you view could pass on another Mac's request as its own, if it can already see and type on that Mac.
- An update of Glass doesn't update the helper: turning it off and on does.
- A passkey made on glassdesk.dev for unlocking isn't an account. If someone picks it at glassdesk.dev/computers, that page tells the password manager to forget it.
