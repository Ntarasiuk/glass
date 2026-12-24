package dev.glassdesk.app.session

import android.content.ClipData
import android.content.ClipboardManager
import android.content.ContentValues
import android.content.Context
import android.content.Intent
import android.content.pm.ActivityInfo
import android.content.res.Configuration
import android.os.Build
import android.os.Bundle
import android.os.Environment
import android.os.SystemClock
import android.provider.MediaStore
import android.view.Surface
import android.view.WindowManager
import android.webkit.MimeTypeMap
import androidx.activity.addCallback
import androidx.activity.compose.setContent
import androidx.biometric.BiometricManager
import androidx.biometric.BiometricManager.Authenticators.BIOMETRIC_WEAK
import androidx.biometric.BiometricManager.Authenticators.DEVICE_CREDENTIAL
import androidx.biometric.BiometricPrompt
import androidx.core.content.ContextCompat
import androidx.core.view.ViewCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import androidx.fragment.app.FragmentActivity
import androidx.lifecycle.lifecycleScope
import dev.glassdesk.app.Answer
import dev.glassdesk.app.GlassException
import dev.glassdesk.app.GlassTheme
import dev.glassdesk.app.Native
import dev.glassdesk.app.Store
import dev.glassdesk.app.askPasskey
import dev.glassdesk.app.backTo
import dev.glassdesk.app.ok
import dev.glassdesk.app.openPage
import dev.glassdesk.app.ownOrigin
import java.io.File
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONObject

/** One computer, on the whole screen. */
class SessionActivity : FragmentActivity(), SessionView.Host {
    companion object {
        private const val TARGET = "target"
        private const val NAME = "name"
        /** A text field that gets the focus this long after a tap got it from the tap. */
        private const val TAP_MS = 3_000L
        private const val SAY_MS = 4_000L
        private const val LEAVE_MS = 2_500L

        /** [target] as [Native.open] takes it. */
        fun intent(context: Context, target: String, name: String): Intent =
            // One session at a time: another computer takes this one's place.
            Intent(context, SessionActivity::class.java).putExtra(TARGET, target).putExtra(NAME, name)
                .addFlags(Intent.FLAG_ACTIVITY_CLEAR_TOP or Intent.FLAG_ACTIVITY_SINGLE_TOP)
    }

    private lateinit var store: Store
    private lateinit var view: SessionView
    private val screen = SessionScreenState()
    private var session = 0L
    private var target = JSONObject()
    private var news: Job? = null
    private var said: Job? = null
    /** Waiting for the passkey. */
    private var asking: Job? = null
    /** It didn't do here (closed, or the computer didn't take it): the browser asks when this one is tried again. */
    private var askInBrowser = false
    /** It got as far as showing the computer. */
    private var wasLive = false
    /** The browser is over this, for a passkey. */
    private var pageOpen = false
    private var clipboard: String? = null
    /** The keyboard came up by itself, so it goes by itself. */
    private var autoKeyboard = false
    private var leaveAt = 0L

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        store = Store(this)
        view = SessionView(this, this)
        screen.trackpad = store.trackpad ?: (resources.configuration.smallestScreenWidthDp < 600)
        screen.sound = store.sound
        turn(store.landscape)
        screen.explain = !store.explained
        view.trackpad = screen.trackpad

        window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        WindowCompat.setDecorFitsSystemWindows(window, false)
        WindowInsetsControllerCompat(window, view).apply {
            systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
            hide(WindowInsetsCompat.Type.systemBars())
        }
        ViewCompat.setOnApplyWindowInsetsListener(view) { _, insets ->
            val ime = insets.getInsets(WindowInsetsCompat.Type.ime()).bottom
            screen.keyboard = ime > 0
            if (ime == 0) autoKeyboard = false
            view.covered(if (ime > 0) ime + (KEY_ROW_DP * resources.displayMetrics.density).toInt() else 0)
            insets
        }
        onBackPressedDispatcher.addCallback(this) {
            val now = SystemClock.uptimeMillis()
            if (screen.status != "live" || now - leaveAt < LEAVE_MS) {
                finish()
            } else {
                leaveAt = now
                say("Go back again to disconnect")
            }
        }
        setContent { GlassTheme(dark = true) { SessionScreen(screen, view, actions) } }
        connect(intent)
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        // Without one it's only coming back from the browser.
        if (intent.hasExtra(TARGET)) {
            setIntent(intent)
            connect(intent)
        }
    }

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        // Folded or unfolded.
        if ((newConfig.smallestScreenWidthDp < 600) != screen.canTurn) turn(screen.landscape)
    }

    override fun onStart() {
        super.onStart()
        if (session != 0L) Native.sound(session, screen.sound)
    }

    override fun onStop() {
        super.onStop()
        // Nothing is heard from a computer that isn't on the screen.
        if (session != 0L) Native.sound(session, false)
    }

    override fun onDestroy() {
        end()
        super.onDestroy()
    }

    // ---- The session ----

    private fun connect(intent: Intent) {
        target = JSONObject(intent.getStringExtra(TARGET) ?: return finish())
        screen.name = intent.getStringExtra(NAME).orEmpty()
        askInBrowser = false
        start()
    }

    private fun start() {
        end()
        wasLive = false
        screen.begin()
        @Suppress("DEPRECATION")
        val display = if (Build.VERSION.SDK_INT >= 30) display else windowManager.defaultDisplay
        display?.let { Native.screenHz(it.refreshRate) }
        val id = Native.open(target.toString(), screen.sound)
        if (id == 0L) return finish()
        session = id
        view.surface?.let { Native.surface(id, it) }
        news = lifecycleScope.launch {
            while (true) {
                val next = withContext(Dispatchers.IO) { Native.next(id) } ?: break
                on(JSONObject(next))
            }
        }
    }

    private fun end() {
        news?.cancel()
        asking?.cancel()
        if (session != 0L) Native.close(session)
        session = 0
    }

    private fun on(n: JSONObject) {
        val status = n.getString("status")
        val back = status == "live" && screen.status != "live"
        screen.status = status
        screen.message = n.optString("msg")
        screen.needsToken = status == "refused" && n.optBoolean("needsToken")
        if (!n.isNull("os")) screen.mac = n.getString("os") == "macos"
        if (!n.isNull("os")) screen.windows = n.getString("os") == "windows"
        screen.canInput = n.optBoolean("input", true)
        val stats = n.getJSONObject("stats")
        screen.picture = n.optBoolean("picture")
        screen.latency = if (status == "live") stats.optInt("rtt") else 0
        screen.fps = stats.optInt("fps")
        if (!n.isNull("pointsWidth")) view.pointsWidth = n.getDouble("pointsWidth").toFloat()
        view.video(n.optInt("width"), n.optInt("height"))
        n.getJSONArray("displays").let { a ->
            screen.displays = List(a.length()) { i ->
                val d = a.getJSONObject(i)
                Display(d.get("id").toString(), if (d.isNull("name")) "Display ${i + 1}" else d.getString("name"), "${d.optInt("width")} × ${d.optInt("height")}")
            }
        }
        screen.display = n.opt("display")?.toString().orEmpty()

        // Let in, or it stopped waiting: nothing left to say yes to.
        if (status == "live" || status == "refused") asking?.cancel()
        if (!n.isNull("passkey") && status == "connecting") {
            val p = n.getJSONObject("passkey")
            val takes = p.getJSONArray("origins")
            // The computer takes this app's word for the passkey, or only the website's.
            val here = !askInBrowser && (0 until takes.length()).any { takes.getString(it) == ownOrigin(this) }
            if (here) openWithPasskey(session, p.getString("url")) else page(p.getString("url"))
        }
        if (!n.isNull("confirm")) confirm(n.getString("confirm"))
        // Each connection is asked anew.
        if (back) Native.control(session, """{"t":"watchTextFocus","on":true}""")
        if (status == "live" && !wasLive) live(n.optString("computer"), if (n.isNull("os")) "" else n.getString("os"))
        val inbox = n.getJSONArray("inbox")
        for (i in 0 until inbox.length()) got(inbox.getJSONObject(i))
    }

    private fun page(url: String) {
        pageOpen = true
        openPage(this, url)
    }

    /** The passkey says yes to opening this computer, and it lets this device in by itself. */
    private fun openWithPasskey(id: Long, url: String) {
        asking?.cancel()
        asking = lifecycleScope.launch {
            try {
                val o = withContext(Dispatchers.IO) { ok(Native.openOptions(id)) as JSONObject }
                when (val answer = askPasskey(this@SessionActivity, o.getJSONObject("options").toString())) {
                    is Answer.Signed -> withContext(Dispatchers.IO) { ok(Native.openWith(id, o.getString("cmd"), answer.json)) }
                    Answer.UseBrowser -> page(url)
                    Answer.Cancelled -> notHere("It opens with your passkey, or its access token.")
                }
            } catch (e: GlassException) {
                notHere(e.message!!)
            }
        }
    }

    /** No passkey from this app: the computer's access token still gets in, and the browser may. */
    private fun notHere(why: String) {
        end()
        askInBrowser = true
        screen.status = "refused"
        screen.message = why
        screen.needsToken = true
        screen.offerBrowser = true
    }

    private fun live(computer: String, os: String) {
        wasLive = true
        if (computer.isNotEmpty() && computer != "null") screen.name = computer
        store.opened(target, screen.name, os)
        // Up since the token was typed.
        view.keyboard(false)
        if (pageOpen) {
            pageOpen = false
            backTo(this)
        }
    }

    /** That it's them: this device's own lock, for a computer that asks for it. */
    private fun confirm(why: String) {
        val how = BIOMETRIC_WEAK or DEVICE_CREDENTIAL
        if (BiometricManager.from(this).canAuthenticate(how) != BiometricManager.BIOMETRIC_SUCCESS) {
            Native.confirmed(false)
            say("Set a screen lock on this device first: ${screen.name} asks for it.")
            return
        }
        val prompt = BiometricPrompt(this, ContextCompat.getMainExecutor(this), object : BiometricPrompt.AuthenticationCallback() {
            override fun onAuthenticationSucceeded(result: BiometricPrompt.AuthenticationResult) = Native.confirmed(true)
            override fun onAuthenticationError(code: Int, message: CharSequence) = Native.confirmed(false)
        })
        prompt.authenticate(BiometricPrompt.PromptInfo.Builder().setTitle(screen.name).setSubtitle(why).setAllowedAuthenticators(how).build())
    }

    private fun got(m: JSONObject) {
        when (m.getString("t")) {
            "clipboard" -> {
                val text = m.optString("text")
                // What was pasted from here comes back as news.
                if (text.isNotEmpty() && text != clipboard) {
                    clipboard = text
                    clipboards.setPrimaryClip(ClipData.newPlainText(screen.name, text))
                }
            }
            "textFocus" -> textFocus(m.optBoolean("on"))
            "notice", "error", "_error" -> say(m.optString("msg"))
            "chat" -> say("${m.optString("from")}: ${m.optString("text")}")
            "_file" -> received(File(m.getString("path")), m.getString("name"))
        }
    }

    private fun say(text: String) {
        said?.cancel()
        said = lifecycleScope.launch {
            screen.say = text
            delay(SAY_MS)
            screen.say = null
        }
    }

    /** A file from the computer goes where this device keeps downloads. */
    private fun received(file: File, name: String) {
        lifecycleScope.launch {
            val saved = withContext(Dispatchers.IO) { runCatching { toDownloads(file, name) } }
            say(if (saved.isSuccess) "Saved $name to Downloads" else "Couldn't save $name")
        }
    }

    private fun toDownloads(file: File, name: String) {
        if (Build.VERSION.SDK_INT < 29) {
            val to = File(getExternalFilesDir(Environment.DIRECTORY_DOWNLOADS), file.name)
            file.copyTo(to, overwrite = true)
        } else {
            val about = ContentValues().apply {
                put(MediaStore.Downloads.DISPLAY_NAME, name)
                put(MediaStore.Downloads.MIME_TYPE, MimeTypeMap.getSingleton().getMimeTypeFromExtension(name.substringAfterLast('.', "").lowercase()) ?: "application/octet-stream")
                put(MediaStore.Downloads.IS_PENDING, 1)
            }
            val uri = contentResolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, about)!!
            try {
                contentResolver.openOutputStream(uri)!!.use { out -> file.inputStream().use { it.copyTo(out) } }
            } catch (e: Exception) {
                contentResolver.delete(uri, null, null)
                throw e
            }
            contentResolver.update(uri, ContentValues().apply { put(MediaStore.Downloads.IS_PENDING, 0) }, null, null)
        }
        file.delete()
    }

    // ---- What's on the screen ----

    /** Kept sideways (either way up) even with the phone's own rotation off, or as the phone does. */
    private fun turn(landscape: Boolean) {
        screen.landscape = landscape
        // Android itself decides on tablets and unfolded phones, and there's room there anyway.
        screen.canTurn = resources.configuration.smallestScreenWidthDp < 600
        requestedOrientation = if (landscape && screen.canTurn) ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE else ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED
    }

    private val clipboards by lazy { getSystemService(ClipboardManager::class.java) }

    /** A text field over there got or lost the keyboard. */
    private fun textFocus(on: Boolean) {
        if (resources.configuration.keyboard != Configuration.KEYBOARD_NOKEYS && !screen.keyboard) return
        if (on && !screen.keyboard && SystemClock.uptimeMillis() - view.tappedAt < TAP_MS) {
            autoKeyboard = true
            view.keyboard(true)
        } else if (!on && autoKeyboard) {
            view.keyboard(false)
        }
    }

    private val actions = SessionActions(
        keyboard = { show ->
            autoKeyboard = false
            view.keyboard(show)
        },
        tap = { view.tap(it) },
        trackpad = { on ->
            screen.trackpad = on
            view.trackpad = on
            store.trackpad = on
            say(if (on) "Your finger moves the pointer, like on a laptop's trackpad" else "Tap things where they are")
        },
        landscape = { on ->
            store.landscape = on
            turn(on)
        },
        sound = { on ->
            screen.sound = on
            store.sound = on
            Native.sound(session, on)
        },
        display = { id -> Native.control(session, JSONObject().put("t", "selectDisplay").put("id", id.toLongOrNull() ?: id).toString()) },
        paste = ::paste,
        explained = {
            screen.explain = false
            store.explained = true
        },
        retry = ::start,
        token = { token ->
            target.put("token", token)
            start()
        },
        leave = ::finish,
    )

    private fun paste() {
        val clip = clipboards.primaryClip?.takeIf { it.itemCount > 0 }?.getItemAt(0)?.coerceToText(this)?.toString()
        if (clip.isNullOrEmpty()) return say("Nothing to paste: copy some text first")
        clipboard = clip
        Native.control(session, JSONObject().put("t", "clipboard").put("text", clip).put("paste", true).toString())
    }

    // ---- From the picture ----

    override fun surface(surface: Surface?) {
        if (session != 0L) Native.surface(session, surface)
    }

    override fun pointer(kind: Int, button: Int, a: Float, b: Float) = Native.pointer(session, kind, button, a, b)
    override fun key(keycode: Int, down: Boolean) = Native.key(session, keycode, down)
    override fun type(text: String, chord: Boolean) = Native.type(session, text, chord)

    override fun shownAt(width: Int, height: Int) =
        Native.control(session, """{"t":"viewport","streams":[[$width,$height]]}""")

    override fun takeHeld(): List<Int> = screen.held.also { if (it.isNotEmpty()) screen.held = emptyList() }
}
