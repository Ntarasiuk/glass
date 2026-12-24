package dev.glassdesk.app

import android.content.Intent
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.viewModels
import androidx.compose.material3.SnackbarHostState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.lifecycleScope
import androidx.lifecycle.repeatOnLifecycle
import com.journeyapps.barcodescanner.ScanContract
import com.journeyapps.barcodescanner.ScanOptions
import dev.glassdesk.app.session.SessionActivity
import kotlinx.coroutines.launch

class MainActivity : ComponentActivity() {
    private val model: HomeModel by viewModels()
    private val snackbar = SnackbarHostState()
    private val scanner = registerForActivityResult(ScanContract()) { r -> r.contents?.let(::openLink) }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        // Opened from a link before, Android starts another of these from the icon: back to
        // what was on the screen instead.
        if (!isTaskRoot && intent.hasCategory(Intent.CATEGORY_LAUNCHER)) return finish()
        enableEdgeToEdge()
        setContent {
            val home by model.home.collectAsStateWithLifecycle()
            val actions = remember {
                HomeActions(
                    open = model::open,
                    forget = model::forget,
                    openLink = model::openLink,
                    refresh = model::refresh,
                    signIn = model::signIn,
                    signInBrowser = model::signInBrowser,
                    signOut = model::signOut,
                    turnOnTailscale = model::turnOnTailscale,
                    scan = ::scan,
                )
            }
            GlassTheme { HomeScreen(home, snackbar, actions) }
        }
        // Even behind the browser, where the passkey is: that's how it comes back from there.
        lifecycleScope.launch { model.events.collect(::on) }
        lifecycleScope.launch { repeatOnLifecycle(Lifecycle.State.STARTED) { model.watch() } }
        if (savedInstanceState == null) openFrom(intent)
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        openFrom(intent)
    }

    override fun onStart() {
        super.onStart()
        model.reload()
    }

    private fun openFrom(intent: Intent) {
        if (intent.action == Intent.ACTION_VIEW) intent.dataString?.let(::openLink)
    }

    private fun openLink(link: String) {
        lifecycleScope.launch { model.openLink(link) }
    }

    private fun scan() = scanner.launch(
        ScanOptions().setDesiredBarcodeFormats(ScanOptions.QR_CODE).setPrompt("Point it at the QR code Glass shows on your computer").setBeepEnabled(false).setOrientationLocked(false),
    )

    private fun on(event: Event) {
        when (event) {
            is Event.AskPasskey -> lifecycleScope.launch {
                try {
                    event.answer.complete(askPasskey(this@MainActivity, event.options))
                } finally {
                    // This screen went away under it.
                    event.answer.complete(Answer.Cancelled)
                }
            }
            is Event.OpenPage -> openPage(this, event.url)
            is Event.Connect -> startActivity(SessionActivity.intent(this, event.target, event.name))
            is Event.Say -> lifecycleScope.launch {
                snackbar.currentSnackbarData?.dismiss()
                snackbar.showSnackbar(event.text)
            }
            Event.BackFromPage -> backTo(this)
            Event.OpenTailscale -> openTailscale(this)
        }
    }
}
