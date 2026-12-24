//! What the Kotlin app calls (`android/app/src/main/java/dev/glassdesk/app/Native.kt`).
//! Anything with a shape goes over as JSON; sessions go by number, so one that's gone is
//! just not found.

use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use anyhow::Result;
use glass_proto::InputEvent;
use jni::JNIEnv;
use jni::objects::{JObject, JString};
use jni::sys::{jboolean, jfloat, jint, jlong, jstring};
use serde_json::{Value, json};
use tokio::runtime::Runtime;

use crate::viewer::{Session, Status, Target, keys, saved};
use crate::{device, signin};

static SESSIONS: Mutex<Option<HashMap<i64, Arc<Session>>>> = Mutex::new(None);
/// A sign-in waiting for the browser.
static SIGN_IN: Mutex<Option<Arc<signin::SignIn>>> = Mutex::new(None);

fn runtime() -> &'static Runtime {
    static RT: OnceLock<Runtime> = OnceLock::new();
    RT.get_or_init(|| tokio::runtime::Builder::new_multi_thread().worker_threads(2).thread_name("glass").enable_all().build().expect("threads"))
}

fn session(id: jlong) -> Option<Arc<Session>> {
    SESSIONS.lock().unwrap().as_ref()?.get(&id).cloned()
}

fn text(env: &mut JNIEnv, s: &JString) -> String {
    env.get_string(s).map(Into::into).unwrap_or_default()
}

fn give(env: &mut JNIEnv, v: Value) -> jstring {
    env.new_string(v.to_string()).map(|s| s.into_raw()).unwrap_or(std::ptr::null_mut())
}

/// `{"ok": …}` or `{"error": "why"}`.
fn answer(env: &mut JNIEnv, r: Result<Value>) -> jstring {
    let v = match r {
        Ok(v) => json!({ "ok": v }),
        Err(e) => {
            tracing::warn!("{e:#}");
            json!({ "error": format!("{e:#}") })
        }
    };
    give(env, v)
}

fn target_json(t: &Target) -> Value {
    json!({ "name": t.name, "dns": t.dns, "token": t.token, "link": t.link, "remote": t.remote, "at": t.at, "typed": t.typed })
}

fn target_from(v: &Value) -> Option<Target> {
    let s = |k: &str| v[k].as_str().filter(|s| !s.is_empty()).map(str::to_string);
    Some(Target {
        name: s("name")?,
        dns: s("dns")?,
        is_self: false,
        token: s("token"),
        link: s("link"),
        remote: serde_json::from_value(v["remote"].clone()).ok().flatten(),
        at: s("at").and_then(|a| a.parse().ok()),
        typed: s("typed"),
    })
}

#[unsafe(no_mangle)]
extern "system" fn Java_dev_glassdesk_app_Native_init(mut env: JNIEnv, _: JObject, context: JObject, dir: JString, name: JString, base: JString) {
    static ONCE: std::sync::Once = std::sync::Once::new();
    let device = device::Device { dir: text(&mut env, &dir).into(), name: text(&mut env, &name), base: text(&mut env, &base) };
    ONCE.call_once(|| {
        crate::logcat::start();
        let _ = rustls::crypto::ring::default_provider().install_default();
        device::set(device);
        if let (Ok(vm), Ok(context)) = (env.get_java_vm(), env.new_global_ref(&context)) {
            // SAFETY: the VM lives as long as the process, and so does the context: the
            // reference to it is never let go.
            unsafe { ndk_context::initialize_android_context(vm.get_java_vm_pointer().cast(), context.as_raw().cast()) };
            std::mem::forget(context);
        }
    });
}

#[unsafe(no_mangle)]
extern "system" fn Java_dev_glassdesk_app_Native_screenHz(_: JNIEnv, _: JObject, hz: jfloat) {
    device::set_screen_hz(hz);
}

// ---- Computers ----

/// A link, a name or an address, as the computer it leads to. Blocking: an address is asked
/// who's there.
#[unsafe(no_mangle)]
extern "system" fn Java_dev_glassdesk_app_Native_resolve(mut env: JNIEnv, _: JObject, what: JString) -> jstring {
    let what = text(&mut env, &what);
    let r = Target::from_url(&what).ok_or_else(|| anyhow::anyhow!("That doesn't look like a Glass link or an address.")).and_then(Target::settle).map(|t| target_json(&t));
    answer(&mut env, r)
}

/// The tailnet computers a Glass host (`https://mac.tailnet.ts.net`) knows of. Blocking.
#[unsafe(no_mangle)]
extern "system" fn Java_dev_glassdesk_app_Native_machines(mut env: JNIEnv, _: JObject, dns: JString) -> jstring {
    let dns = text(&mut env, &dns);
    let r = (|| -> Result<Value> {
        let base = crate::viewer::glass_at(&dns)?;
        let agent = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(8))).build().new_agent();
        let v: Value = agent.get(format!("{base}/machines.json")).call()?.body_mut().read_json()?;
        Ok(v["machines"].clone())
    })();
    answer(&mut env, r)
}

/// Whether Glass answers at a tailnet name. Blocking, briefly.
#[unsafe(no_mangle)]
extern "system" fn Java_dev_glassdesk_app_Native_isGlass(mut env: JNIEnv, _: JObject, dns: JString) -> jboolean {
    let dns = text(&mut env, &dns);
    crate::viewer::glass_at(&dns).is_ok() as jboolean
}

/// Computers opened before by an address, with where each answers right now. Blocking.
#[unsafe(no_mangle)]
extern "system" fn Java_dev_glassdesk_app_Native_saved(mut env: JNIEnv, _: JObject) -> jstring {
    let all = saved::all();
    // Each may take a while to not answer: asked all at once.
    let list: Vec<Value> = std::thread::scope(|s| {
        let asked: Vec<_> = all.iter().map(|c| s.spawn(move || crate::viewer::reach(c))).collect();
        all.iter()
            .zip(asked)
            .map(|(c, at)| json!({ "id": c.id, "name": c.name, "os": c.os, "dns": c.url, "at": at.join().ok().flatten(), "last": c.last }))
            .collect()
    });
    give(&mut env, list.into())
}

/// Forgets a computer opened by an address, and the way in it gave this device.
#[unsafe(no_mangle)]
extern "system" fn Java_dev_glassdesk_app_Native_forget(mut env: JNIEnv, _: JObject, id: JString, dns: JString) {
    let (id, dns) = (text(&mut env, &id), text(&mut env, &dns));
    saved::forget(&id);
    crate::viewer::prefs::update(&dns, |m| (m.pass, m.token) = (None, None));
}

/// The id a computer on the account announces itself by on its own network.
#[unsafe(no_mangle)]
extern "system" fn Java_dev_glassdesk_app_Native_nearbyId(mut env: JNIEnv, _: JObject, key: JString) -> jstring {
    let id = crate::wire::nearby_id(&text(&mut env, &key));
    env.new_string(id).map(|s| s.into_raw()).unwrap_or(std::ptr::null_mut())
}

// ---- The account ----

/// Starts signing in: the page to open, where the passkey is. Blocking.
#[unsafe(no_mangle)]
extern "system" fn Java_dev_glassdesk_app_Native_signIn(mut env: JNIEnv, _: JObject) -> jstring {
    let r = signin::sign_in().map(|s| {
        let url = s.url.clone();
        *SIGN_IN.lock().unwrap() = Some(Arc::new(s));
        json!({ "url": url })
    });
    answer(&mut env, r)
}

/// Whether the browser has said yes. Blocking.
#[unsafe(no_mangle)]
extern "system" fn Java_dev_glassdesk_app_Native_signInDone(mut env: JNIEnv, _: JObject) -> jstring {
    let waiting = SIGN_IN.lock().unwrap().clone();
    let r = match waiting {
        Some(s) => s.poll().map(Value::from),
        None => Err(anyhow::anyhow!("Press Sign in again.")),
    };
    if !matches!(r, Ok(Value::Bool(false))) {
        *SIGN_IN.lock().unwrap() = None;
    }
    answer(&mut env, r)
}

/// What to ask the passkey to sign in, without a browser. Blocking.
#[unsafe(no_mangle)]
extern "system" fn Java_dev_glassdesk_app_Native_passkeyOptions(mut env: JNIEnv, _: JObject) -> jstring {
    let r = signin::passkey_options();
    answer(&mut env, r)
}

/// Signs in with what the passkey answered. Blocking.
#[unsafe(no_mangle)]
extern "system" fn Java_dev_glassdesk_app_Native_passkeySignIn(mut env: JNIEnv, _: JObject, passkey: JString) -> jstring {
    let passkey = text(&mut env, &passkey);
    let r = serde_json::from_str(&passkey).map_err(Into::into).and_then(|a| signin::with_passkey(&a)).map(|()| Value::Null);
    answer(&mut env, r)
}

/// What to ask the passkey to open the computer a session is waiting for: `{cmd, options}`.
#[unsafe(no_mangle)]
extern "system" fn Java_dev_glassdesk_app_Native_openOptions(mut env: JNIEnv, _: JObject, id: jlong) -> jstring {
    let r = session(id)
        .and_then(|s| s.viewer.passkey_open())
        .ok_or_else(|| anyhow::anyhow!("It isn't waiting for a passkey."))
        .and_then(|(host, hash)| signin::open_command(&host, &hash))
        .map(|(cmd, options)| json!({ "cmd": cmd, "options": options }));
    answer(&mut env, r)
}

/// Opens it with what the passkey answered. Blocking.
#[unsafe(no_mangle)]
extern "system" fn Java_dev_glassdesk_app_Native_openWith(mut env: JNIEnv, _: JObject, id: jlong, cmd: JString, passkey: JString) -> jstring {
    let (cmd, passkey) = (text(&mut env, &cmd), text(&mut env, &passkey));
    let r = (|| {
        let (host, _) = session(id).and_then(|s| s.viewer.passkey_open()).ok_or_else(|| anyhow::anyhow!("It isn't waiting for a passkey."))?;
        signin::open_computer(&host, &cmd, &serde_json::from_str(&passkey)?)?;
        Ok(Value::Null)
    })();
    answer(&mut env, r)
}

#[unsafe(no_mangle)]
extern "system" fn Java_dev_glassdesk_app_Native_signedIn(_: JNIEnv, _: JObject) -> jboolean {
    signin::signed_in() as jboolean
}

/// The account's computers, or null when not signed in. Blocking.
#[unsafe(no_mangle)]
extern "system" fn Java_dev_glassdesk_app_Native_accountComputers(mut env: JNIEnv, _: JObject) -> jstring {
    let r = signin::computers().map(|list| match list {
        Some(list) => list.iter().map(|c| json!({ "id": c.id, "key": c.key, "name": c.name, "online": c.online })).collect(),
        None => Value::Null,
    });
    answer(&mut env, r)
}

/// Blocking.
#[unsafe(no_mangle)]
extern "system" fn Java_dev_glassdesk_app_Native_signOut(_: JNIEnv, _: JObject) {
    signin::sign_out();
}

// ---- A session ----

/// Connects to a computer (as `resolve` gives it). Returns the session's number, 0 if that
/// isn't a computer.
#[unsafe(no_mangle)]
extern "system" fn Java_dev_glassdesk_app_Native_open(mut env: JNIEnv, _: JObject, target: JString, sound: jboolean) -> jlong {
    static NEXT: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(1);
    let Some(target) = serde_json::from_str(&text(&mut env, &target)).ok().as_ref().and_then(target_from) else { return 0 };
    let session = Session::start(runtime().handle(), target);
    session.viewer.audio_on.store(sound != 0, Ordering::Relaxed);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    SESSIONS.lock().unwrap().get_or_insert_default().insert(id, Arc::new(session));
    id
}

#[unsafe(no_mangle)]
extern "system" fn Java_dev_glassdesk_app_Native_close(_: JNIEnv, _: JObject, id: jlong) {
    let gone = SESSIONS.lock().unwrap().as_mut().and_then(|all| all.remove(&id));
    if let Some(s) = gone {
        s.viewer.screen.set_window(None);
        // Whoever waits for news of it lets go of it too, which ends the connection.
        s.viewer.wake();
    }
}

/// Waits for news of a session (a second at most) and says how it is; null once it's closed.
#[unsafe(no_mangle)]
extern "system" fn Java_dev_glassdesk_app_Native_next(mut env: JNIEnv, _: JObject, id: jlong) -> jstring {
    let Some(s) = session(id) else { return std::ptr::null_mut() };
    let _ = runtime().block_on(async { tokio::time::timeout(Duration::from_millis(500), s.viewer.changed()).await });
    if session(id).is_none() {
        return std::ptr::null_mut();
    }
    let v = &s.viewer;
    let (status, msg) = match v.status() {
        Status::Connecting(m) => ("connecting", m),
        Status::Live => ("live", String::new()),
        Status::Refused(m) => ("refused", m),
    };
    let live = v.live.lock().unwrap().clone();
    let welcome = v.welcome().unwrap_or_default();
    // The rest are for things this app doesn't do.
    let inbox: Vec<Value> = v.take_inbox().into_iter().filter(|m| matches!(m["t"].as_str(), Some("clipboard" | "textFocus" | "notice" | "chat" | "error" | "_file" | "_error"))).collect();
    let news = json!({
        "status": status,
        "msg": msg,
        "needsToken": v.needs_token.load(Ordering::Relaxed),
        "passkey": v.passkey_url.lock().unwrap().take().map(|url| json!({ "url": url, "origins": v.passkey_origins() })),
        "confirm": device::take_ask(),
        "os": welcome["host_os"],
        "computer": welcome["computer"],
        "input": welcome["perms"]["input"] != false,
        "width": live.width,
        "height": live.height,
        "pointsWidth": v.streams().first().map(|s| s.points_width),
        "picture": v.screen.drawn.load(Ordering::Relaxed),
        "stats": { "fps": live.fps.round(), "ms": live.latency_ms.round(), "rtt": live.rtt_ms.round(), "mbps": live.mbps },
        "display": v.streams().first().map(|s| s.display),
        "displays": v.displays().iter().map(|d| json!({ "id": d["id"], "name": d["name"], "width": d["width"], "height": d["height"] })).collect::<Vec<_>>(),
        "inbox": inbox,
    });
    give(&mut env, news)
}

#[unsafe(no_mangle)]
extern "system" fn Java_dev_glassdesk_app_Native_confirmed(_: JNIEnv, _: JObject, yes: jboolean) {
    device::answer(yes != 0);
}

/// Where to draw, or null: once this returns, nothing draws on the Surface before it.
#[unsafe(no_mangle)]
extern "system" fn Java_dev_glassdesk_app_Native_surface(env: JNIEnv, _: JObject, id: jlong, surface: JObject) {
    let Some(s) = session(id) else { return };
    let window = if surface.is_null() {
        None
    } else {
        // SAFETY: a live JNI environment and a Surface, as the app declares it.
        unsafe { ndk::native_window::NativeWindow::from_surface(env.get_raw(), surface.as_raw()) }
    };
    let shown = window.is_some();
    // Nothing is sent that couldn't be shown; turned on again, it starts with a whole picture.
    if !shown {
        s.control(json!({ "t": "video", "on": false }));
    }
    s.viewer.screen.set_window(window);
    if shown {
        s.control(json!({ "t": "video", "on": true }));
    }
}

/// A control message, as JSON.
#[unsafe(no_mangle)]
extern "system" fn Java_dev_glassdesk_app_Native_control(mut env: JNIEnv, _: JObject, id: jlong, msg: JString) {
    let msg = text(&mut env, &msg);
    if let (Some(s), Ok(v)) = (session(id), serde_json::from_str::<Value>(&msg)) {
        s.control(v);
    }
}

#[unsafe(no_mangle)]
extern "system" fn Java_dev_glassdesk_app_Native_sound(_: JNIEnv, _: JObject, id: jlong, on: jboolean) {
    if let Some(s) = session(id) {
        s.audio(on != 0);
    }
}

/// The pointer: 0 moves it to `a`,`b` (0..1 of the picture), 1 and 2 press and let go of
/// `button`, 3 scrolls by `a`,`b`, 4 moves it by `a`,`b`.
#[unsafe(no_mangle)]
extern "system" fn Java_dev_glassdesk_app_Native_pointer(_: JNIEnv, _: JObject, id: jlong, kind: jint, button: jint, a: jfloat, b: jfloat) {
    let Some(s) = session(id) else { return };
    let button = button as u8;
    s.input(match kind {
        0 => InputEvent::MouseMove { x: a.clamp(0.0, 1.0), y: b.clamp(0.0, 1.0), stream: 0 },
        1 => InputEvent::MouseDown { button },
        2 => InputEvent::MouseUp { button },
        3 => InputEvent::Scroll { dx: a, dy: b },
        4 => InputEvent::MouseMoveBy { dx: a, dy: b },
        _ => return,
    });
}

/// A key (macOS virtual keycode, as on the wire).
#[unsafe(no_mangle)]
extern "system" fn Java_dev_glassdesk_app_Native_key(_: JNIEnv, _: JObject, id: jlong, keycode: jint, down: jboolean) {
    let (Some(s), Ok(keycode)) = (session(id), u16::try_from(keycode)) else { return };
    s.input(if down != 0 { InputEvent::KeyDown { keycode } } else { InputEvent::KeyUp { keycode } });
}

/// Types text. On a Mac as it is, whatever its keyboard: keys would go through its layout,
/// or be composed into something else by its input method (Pinyin, say). With keys held
/// (`chord`) and on other computers, key by key where every character has one.
#[unsafe(no_mangle)]
extern "system" fn Java_dev_glassdesk_app_Native_type(mut env: JNIEnv, _: JObject, id: jlong, what: JString, chord: jboolean) {
    let what = text(&mut env, &what);
    let Some(s) = session(id) else { return };
    let mac = s.viewer.welcome().is_some_and(|w| w["host_os"] == "macos");
    // Return and Tab do things rather than write.
    if mac && chord == 0 && !what.contains(['\n', '\t']) {
        return s.text(&what);
    }
    let Some(typed) = what.chars().map(keys::for_char).collect::<Option<Vec<_>>>() else {
        return s.text(&what);
    };
    for (keycode, shift) in typed {
        if shift {
            s.input(InputEvent::KeyDown { keycode: keys::SHIFT });
        }
        s.input(InputEvent::KeyDown { keycode });
        s.input(InputEvent::KeyUp { keycode });
        if shift {
            s.input(InputEvent::KeyUp { keycode: keys::SHIFT });
        }
    }
}
