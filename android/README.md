# Glass for Android

Kotlin and Compose on top; underneath, the same native viewer as the Mac and Windows apps
(`crates/glass-host/src/viewer`), compiled into a library by `crates/glass-android`. Video goes
from the network to MediaCodec to the screen without passing through Kotlin. Android 9 or newer.

```sh
cargo install cargo-ndk
rustup target add aarch64-linux-android x86_64-linux-android
./gradlew installDebug                                # on a connected phone
./gradlew installDebug -Pglass.abis=arm64-v8a         # quicker: one processor type
./gradlew testDebugUnitTest lint
```

Needs JDK 17 and the Android SDK (`ANDROID_HOME`) with NDK 27.1.12297006.

**Try it against a fake computer:** `glass --test --http-port 21777 --wt-port 21778`, then in the
emulator add the address `10.0.2.2:21777`.

**Your own accounts server** (`glass config relay`): build with `-Pglass.base=https://…`.

**Release:** `./gradlew assembleRelease` (or `bundleRelease`) with `GLASS_ANDROID_KEYSTORE`,
`GLASS_ANDROID_KEYSTORE_PASSWORD` and `GLASS_ANDROID_KEY_ALIAS` set. For `glassdesk.dev/app` links to
open in the app, and for it to ask for passkeys itself, the site has to serve
`/.well-known/assetlinks.json` with that key's fingerprint (`site/src/android.js`; computers have the
same one, in `ANDROID_ORIGINS`). Any other build uses passkeys in the browser.

| Where | What |
|---|---|
| `Tailscale.kt` | Whether Tailscale is on (by its VPN's addresses), turning it on |
| `Computers.kt` | One list out of the tailnet, the account, this Wi-Fi and links |
| `HomeModel.kt`, `HomeScreen.kt` | The first screen, signing in |
| `Passkey.kt` | Asking for a passkey in the app |
| `Browser.kt` | The browser tab for when that can't be, and staying alive behind it |
| `session/` | A computer's screen: gestures, keys, clipboard |
| `Native.kt` ↔ `crates/glass-android/src/jni_api.rs` | The border between the two |
