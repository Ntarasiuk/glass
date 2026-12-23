//! The Android app's native half: the Glass app's own viewer (`crates/glass-host/src/viewer`,
//! compiled from there, so both speak the protocol the same way) with Android's decoder,
//! sound and screen, behind a small JNI interface (`jni_api`) for the Kotlin app in `android/`.

pub mod sps;

#[cfg(target_os = "android")]
mod decode;
#[cfg(target_os = "android")]
mod device;
#[cfg(target_os = "android")]
mod jni_api;
#[cfg(target_os = "android")]
mod logcat;

// Shared with the host, from its own files. They reach each other as `crate::…`; the few
// other things they ask of the host are below.
#[cfg(target_os = "android")]
#[path = "../../glass-host/src/viewer/mod.rs"]
#[allow(dead_code, unused_imports, unused_assignments, unused_mut)]
mod viewer;
#[cfg(target_os = "android")]
#[path = "../../glass-host/src/wire.rs"]
#[allow(dead_code)]
mod wire;
#[cfg(target_os = "android")]
#[path = "../../glass-host/src/account/signin.rs"]
#[allow(dead_code)]
mod signin;

#[cfg(target_os = "android")]
pub(crate) use device::config_dir;

/// Only a host has its own token.
#[cfg(target_os = "android")]
pub(crate) fn default_token_file() -> std::path::PathBuf {
    config_dir().join("token")
}

#[cfg(target_os = "android")]
mod remote {
    pub use crate::device::base;
    pub use crate::wire::{b64url, b64url_decode, direct_payload, id_for, signed_payload, verify};
}

#[cfg(target_os = "android")]
mod control {
    pub use crate::wire::{STREAM_CLIPBOARD, STREAM_FILE, STREAM_INPUT, STREAM_LOSSLESS};

    pub fn getrandom(buf: &mut [u8]) -> anyhow::Result<()> {
        ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), buf).map_err(|_| anyhow::anyhow!("random"))
    }
}

#[cfg(target_os = "android")]
mod actions {
    pub use crate::wire::grant_hash;
}

#[cfg(target_os = "android")]
mod nearby {
    pub use crate::wire::private;
}

#[cfg(target_os = "android")]
mod clip {
    pub const MAX_IMAGE: usize = 8 << 20;
}

#[cfg(target_os = "android")]
mod support {
    pub use crate::device::computer_name;
}
