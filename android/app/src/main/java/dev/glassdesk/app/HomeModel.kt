package dev.glassdesk.app

import android.app.Application
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import java.util.concurrent.atomic.AtomicInteger
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.receiveAsFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import org.json.JSONArray
import org.json.JSONObject

data class Home(
    val tailscale: Tailscale = Tailscale.Checking,
    /** Asked to turn on, and not on yet. */
    val turningOn: Boolean = false,
    val signedIn: Boolean = false,
    /** Waiting for the passkey. */
    val signingIn: Boolean = false,
    /** In the browser, that is. */
    val inBrowser: Boolean = false,
    /** Closed without one: it may not be on this phone, or there's no account yet. */
    val offerBrowser: Boolean = false,
    /** The first look at everything is done. */
    val looked: Boolean = false,
    val computers: List<Computer> = emptyList(),
)

/** What the screen does once. */
sealed interface Event {
    /** For the passkey, with WebAuthn's request options. */
    class AskPasskey(val options: String, val answer: CompletableDeferred<Answer>) : Event
    data class OpenPage(val url: String) : Event
    data class Connect(val target: String, val name: String) : Event
    data class Say(val text: String) : Event
    /** Signed in there. */
    data object BackFromPage : Event
    data object OpenTailscale : Event
}

private const val REFRESH_MS = 15_000L
/** How long Tailscale gets to turn on by itself before it's opened. */
private const val TURN_ON_MS = 5_000L
/** How long the site takes an answer for. */
private const val PASSKEY_MS = 300_000L

class HomeModel(app: Application) : AndroidViewModel(app) {
    private val store = Store(app)
    private val state = MutableStateFlow(Home(signedIn = Native.signedIn()))
    val home: StateFlow<Home> = state
    private val out = Channel<Event>(Channel.BUFFERED)
    val events = out.receiveAsFlow()

    // Each kind of computer as last heard; the list is made of them all.
    private var tailnet = store.tailnet
    private var account = emptyList<AccountComputer>()
    private var saved = emptyList<SavedComputer>()
    private var nearby = emptyList<Nearby>()
    private val looking = AtomicInteger()
    private var signIn: Job? = null
    private var afterTailscale: Computer? = null

    /** While the list is on the screen. */
    suspend fun watch() = coroutineScope {
        launch { tailscale(getApplication()).collect(::onTailscale) }
        launch {
            nearby(getApplication()).collect {
                nearby = it
                show()
            }
        }
        while (isActive) {
            refresh()
            delay(REFRESH_MS)
        }
    }

    private fun onTailscale(now: Tailscale) {
        val before = state.value.tailscale
        state.update { it.copy(tailscale = now, turningOn = it.turningOn && now !is Tailscale.On) }
        show()
        if (now is Tailscale.On && before != now) {
            viewModelScope.launch {
                lookOnTailnet()
                // Tapped while Tailscale was off: on with it.
                afterTailscale?.let { wanted ->
                    afterTailscale = null
                    val computer = state.value.computers.firstOrNull { it.kept == wanted.kept }
                    if (computer?.ways?.isNotEmpty() == true) open(computer) else out.send(Event.Say("${wanted.name} isn't answering on your tailnet."))
                }
            }
        }
    }

    suspend fun refresh() = coroutineScope {
        looking.incrementAndGet()
        // Side by side, each shown as it comes in: a slow one holds nothing up.
        listOf(async { lookAtAccount() }, async { lookAtSaved() }, async { lookOnTailnet() }).awaitAll()
        if (looking.decrementAndGet() == 0) state.update { it.copy(looked = true) }
    }

    private suspend fun lookAtAccount() {
        val list = withContext(Dispatchers.IO) { runCatching { ok(Native.accountComputers()) as JSONArray? } }
        // The website not answering changes nothing here.
        val got = list.getOrElse { return }
        state.update { it.copy(signedIn = got != null) }
        account = got?.map { AccountComputer(it.getString("key"), it.getString("name"), it.getBoolean("online"), Native.nearbyId(it.getString("key"))) }.orEmpty()
        show()
    }

    private suspend fun lookAtSaved() {
        saved = withContext(Dispatchers.IO) { JSONArray(Native.saved()) }.map {
            SavedComputer(it.getString("id"), it.getString("name"), it.optString("os"), it.getString("dns"), if (it.isNull("at")) null else it.getString("at"))
        }
        show()
    }

    /**
     * Any Glass on the tailnet knows the others there, so one is enough: one opened before,
     * or one from the account, which Tailscale has under a name made from its own.
     */
    private suspend fun lookOnTailnet() {
        val on = state.value.tailscale as? Tailscale.On ?: return
        val guesses = on.domain?.let { d -> account.map { "${tailnetName(it.name)}.$d" } }.orEmpty()
        val ask = (tailnet.sortedByDescending { it.online }.map { it.dns } + guesses).distinct().take(12)
        if (ask.isEmpty()) return
        val answers = Channel<List<TailnetComputer>?>(ask.size)
        val asking = ask.map { dns ->
            viewModelScope.launch(Dispatchers.IO) {
                answers.send(runCatching {
                    (ok(Native.machines(dns)) as JSONArray).map { it }.filter { it.optBoolean("glass") }
                        .map { TailnetComputer(it.getString("dns").trimEnd('.'), it.getString("name"), it.optString("os"), it.optBoolean("online")) }
                        // It answered, even if its own Tailscale couldn't list anyone.
                        .ifEmpty { listOf(TailnetComputer(dns, dns.substringBefore('.'), "", true)) }
                }.getOrNull())
            }
        }
        var found: List<TailnetComputer>? = null
        for (i in ask.indices) {
            found = answers.receive()
            if (found != null) break
        }
        asking.forEach { it.cancel() }
        val here = found.orEmpty().associateBy { it.dns }
        // One that's off now stays in the list; so do names it was given here.
        tailnet = here.values + tailnet.filter { it.dns !in here }.map { it.copy(online = false) }
        store.tailnet = tailnet
        show()
    }

    private fun show() {
        val list = merge(BuildConfig.BASE, state.value.tailscale is Tailscale.On, tailnet, account, saved, nearby, store.linked)
        state.update { it.copy(computers = list) }
    }

    /** Back on the screen after a session: what it was let in to is remembered now. */
    fun reload() {
        val known = tailnet.associateBy { it.dns }
        tailnet = store.tailnet.map { it.copy(online = known[it.dns]?.online ?: (state.value.tailscale is Tailscale.On)) }
        show()
    }

    // ---- Opening ----

    fun open(computer: Computer) {
        val way = computer.ways.firstOrNull()
        when {
            way != null -> out.trySend(Event.Connect(way.target(computer.name), computer.name))
            computer.needsTailscale -> {
                afterTailscale = computer
                turnOnTailscale()
            }
            else -> out.trySend(Event.Say("${computer.name} is off or asleep, or not connected to the internet."))
        }
    }

    /** A link, or a name or address someone typed. */
    suspend fun openLink(what: String): Boolean {
        val domain = (state.value.tailscale as? Tailscale.On)?.domain
        return try {
            val target = withContext(Dispatchers.IO) {
                // A bare name: on the tailnet first, where it has a certificate.
                val bare = Regex("[A-Za-z0-9-]+").matches(what.trim())
                val name = if (bare && domain != null) "${what.trim().lowercase()}.$domain".takeIf(Native::isGlass) else null
                ok(Native.resolve(name ?: what)) as JSONObject
            }
            out.send(Event.Connect(target.toString(), target.getString("name")))
            true
        } catch (e: GlassException) {
            out.send(Event.Say(e.message!!))
            false
        }
    }

    fun forget(computer: Computer) {
        viewModelScope.launch {
            withContext(Dispatchers.IO) { computer.kept.forEach(store::forget) }
            tailnet = tailnet.filter { t -> computer.kept.none { it == Kept.Tailnet(t.dns) } }
            lookAtSaved()
        }
    }

    // ---- Tailscale ----

    fun turnOnTailscale() {
        if (state.value.tailscale is Tailscale.NotInstalled) {
            out.trySend(Event.OpenTailscale)
            return
        }
        if (state.value.turningOn) return
        state.update { it.copy(turningOn = true) }
        turnOnTailscale(getApplication())
        viewModelScope.launch {
            delay(TURN_ON_MS)
            // Not signed in there, or never allowed to be a VPN: Tailscale has to ask that itself.
            if (state.value.turningOn) {
                state.update { it.copy(turningOn = false) }
                out.send(Event.OpenTailscale)
            }
        }
    }

    // ---- The account ----

    fun signIn() = signIn(state.value.inBrowser)

    fun signInBrowser() = signIn(true)

    private fun signIn(browser: Boolean) {
        // The passkey's sheet is on its way.
        if (state.value.signingIn && !state.value.inBrowser) return
        signIn?.cancel()
        signIn = viewModelScope.launch {
            state.update { it.copy(signingIn = true) }
            try {
                when (val answer = if (browser) Answer.UseBrowser else passkey()) {
                    Answer.Cancelled -> return@launch state.update { it.copy(offerBrowser = true) }
                    is Answer.Signed -> withContext(Dispatchers.IO) { ok(Native.passkeySignIn(answer.json)) }
                    Answer.UseBrowser -> inBrowser()
                }
                state.update { it.copy(signedIn = true, offerBrowser = false) }
                lookAtAccount()
                lookOnTailnet()
            } catch (e: GlassException) {
                // That passkey may be for an account that's gone: the website can say so, and make another.
                if (!browser) state.update { it.copy(offerBrowser = true) }
                out.send(Event.Say(e.message!!))
            } finally {
                // Unless it was started over since.
                if (signIn == coroutineContext[Job]) state.update { it.copy(signingIn = false, inBrowser = false) }
            }
        }
    }

    /** The passkey's answer, asked for here. */
    private suspend fun passkey(): Answer {
        val options = try {
            withContext(Dispatchers.IO) { ok(Native.passkeyOptions()) }
        } catch (_: GlassException) {
            // A site from before apps could ask.
            return Answer.UseBrowser
        }
        val answer = CompletableDeferred<Answer>()
        out.send(Event.AskPasskey(options.toString(), answer))
        return withTimeoutOrNull(PASSKEY_MS) { answer.await() } ?: Answer.Cancelled
    }

    /** Signs in on the website, which also makes new accounts. */
    private suspend fun inBrowser() {
        val started = withContext(Dispatchers.IO) { ok(Native.signIn()) as JSONObject }
        state.update { it.copy(inBrowser = true) }
        out.send(Event.OpenPage(started.getString("url")))
        while (withContext(Dispatchers.IO) { ok(Native.signInDone()) } != true) delay(1000)
        out.send(Event.BackFromPage)
    }

    fun signOut() {
        viewModelScope.launch {
            account = emptyList()
            state.update { it.copy(signedIn = false) }
            show()
            withTimeoutOrNull(10_000) { withContext(Dispatchers.IO) { Native.signOut() } }
        }
    }
}

private inline fun <T> JSONArray.map(read: (JSONObject) -> T): List<T> = List(length()) { read(getJSONObject(it)) }
