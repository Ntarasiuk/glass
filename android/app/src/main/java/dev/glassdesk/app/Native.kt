package dev.glassdesk.app

import android.content.Context
import android.view.Surface
import androidx.annotation.Keep
import org.json.JSONObject

/** The native half: `crates/glass-android/src/jni_api.rs`. Calls marked blocking go on [kotlinx.coroutines.Dispatchers.IO]. */
@Keep
object Native {
    init {
        System.loadLibrary("glass_android")
    }

    external fun init(context: Context, dir: String, name: String, base: String)
    external fun screenHz(hz: Float)

    /** A link, name or address as a computer to [open]. Blocking. */
    external fun resolve(what: String): String
    /** The tailnet computers the Glass at [dns] knows of. Blocking. */
    external fun machines(dns: String): String
    /** Whether Glass answers at a tailnet name. Blocking. */
    external fun isGlass(dns: String): Boolean
    /** Computers opened before by their address, and where each answers now. Blocking. */
    external fun saved(): String
    external fun forget(id: String, dns: String)
    external fun nearbyId(key: String): String

    /** The page to sign in at. Blocking, as is all of the account. */
    external fun signIn(): String
    external fun signInDone(): String
    /** What to have [askPasskey] ask to sign in, and signing in with its answer. */
    external fun passkeyOptions(): String
    external fun passkeySignIn(answer: String): String
    /** The same to open the computer a session waits for: `{cmd, options}`, then both back. */
    external fun openOptions(session: Long): String
    external fun openWith(session: Long, cmd: String, answer: String): String
    external fun signedIn(): Boolean
    external fun accountComputers(): String
    external fun signOut()

    external fun open(target: String, sound: Boolean): Long
    external fun close(session: Long)
    /** Waits for news of a session, half a second at most; null once it's closed. Blocking. */
    external fun next(session: Long): String?
    external fun confirmed(yes: Boolean)
    external fun surface(session: Long, surface: Surface?)
    external fun control(session: Long, message: String)
    external fun sound(session: Long, on: Boolean)
    external fun pointer(session: Long, kind: Int, button: Int, a: Float, b: Float)
    external fun key(session: Long, keycode: Int, down: Boolean)
    external fun type(session: Long, text: String, chord: Boolean)
}

/** The native side's answer to something that can fail. */
fun ok(answer: String): Any? {
    val v = JSONObject(answer)
    if (v.has("error")) throw GlassException(v.getString("error"))
    return if (v.isNull("ok")) null else v.get("ok")
}

/** Something to tell the person, as it is. */
class GlassException(message: String) : Exception(message)
