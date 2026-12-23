package dev.glassdesk.app

import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.os.Handler
import android.os.Looper
import androidx.activity.ComponentActivity
import androidx.browser.customtabs.CustomTabsClient
import androidx.browser.customtabs.CustomTabsIntent
import androidx.browser.customtabs.CustomTabsServiceConnection
import androidx.browser.customtabs.CustomTabsSession
import androidx.core.net.toUri

/** How long the browser gets to answer before the page is opened without its help. */
private const val BROWSER_MS = 1_500L

private var browser: CustomTabsServiceConnection? = null

/**
 * Opens a page where passkeys work, over the app: the browser's own tab.
 *
 * The app waits for the answer behind it, which takes the network, and Android takes that
 * from an app off the screen within seconds. The browser holds on to [KeepAliveService] while
 * the tab is open, but only for an app it has a session with: so that comes first.
 */
fun openPage(activity: ComponentActivity, url: String) {
    letGo(activity)
    val app = activity.applicationContext
    val main = Handler(Looper.getMainLooper())
    var opened = false
    fun open(session: CustomTabsSession?) {
        if (opened) return
        opened = true
        val tab = CustomTabsIntent.Builder(session).setShowTitle(true).setShareState(CustomTabsIntent.SHARE_STATE_OFF).build()
        tab.intent.putExtra("android.support.customtabs.extra.KEEP_ALIVE", Intent(app, KeepAliveService::class.java))
        runCatching { tab.launchUrl(activity, url.toUri()) }
            // No browser with tabs of its own: whatever opens pages.
            .recoverCatching { activity.startActivity(Intent(Intent.ACTION_VIEW, url.toUri())) }
    }
    val connection = object : CustomTabsServiceConnection() {
        override fun onCustomTabsServiceConnected(name: ComponentName, client: CustomTabsClient) {
            client.warmup(0)
            open(client.newSession(null))
        }

        override fun onServiceDisconnected(name: ComponentName) {}
    }
    val which = CustomTabsClient.getPackageName(app, null)
    if (which == null || !CustomTabsClient.bindCustomTabsService(app, which, connection)) return open(null)
    browser = connection
    main.postDelayed({ open(null) }, BROWSER_MS)
}

/** Back to this screen, closing the browser's tab over it. */
fun backTo(activity: ComponentActivity) {
    letGo(activity)
    activity.startActivity(Intent(activity, activity.javaClass).addFlags(Intent.FLAG_ACTIVITY_CLEAR_TOP or Intent.FLAG_ACTIVITY_SINGLE_TOP))
}

private fun letGo(context: Context) {
    browser?.let { runCatching { context.applicationContext.unbindService(it) } }
    browser = null
}
