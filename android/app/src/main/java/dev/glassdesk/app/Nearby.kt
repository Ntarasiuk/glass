package dev.glassdesk.app

import android.content.Context
import android.net.nsd.NsdManager
import android.net.nsd.NsdServiceInfo
import android.os.Build
import android.os.Handler
import androidx.core.os.postDelayed
import java.net.Inet4Address
import java.net.InetAddress
import kotlinx.coroutines.channels.awaitClose
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.callbackFlow

/** A Glass computer heard on this Wi-Fi (`crates/glass-host/src/nearby.rs`). */
data class Nearby(val id: String, val name: String, val os: String, val dns: String, val at: String)

/** A computer that says goodbye is often back in a moment: its row waits this long to go. */
private const val GONE_MS = 10_000L

/** The Glass computers announcing themselves on this network, as they come and go. */
fun nearby(context: Context): Flow<List<Nearby>> = callbackFlow {
    val nsd = context.getSystemService(NsdManager::class.java)
    val main = Handler(context.mainLooper)
    val found = mutableMapOf<String, Nearby>()
    // Android resolves one service at a time.
    val waiting = ArrayDeque<NsdServiceInfo>()
    var resolving = false

    // What was seen before looking again (back in the app) gets as long to turn up.
    fun tell() = trySend(found.values.distinctBy { it.id }.sortedBy { it.name.lowercase() })

    fun resolveNext() {
        if (resolving) return
        val service = waiting.removeFirstOrNull() ?: return
        resolving = true
        @Suppress("DEPRECATION") // Its replacement is Android 14's.
        nsd.resolveService(service, object : NsdManager.ResolveListener {
            override fun onServiceResolved(info: NsdServiceInfo) {
                main.post {
                    resolving = false
                    val txt = info.attributes.mapValues { (_, v) -> v?.toString(Charsets.UTF_8).orEmpty() }
                    parseNearby(txt, info.port, addresses(info))?.let {
                        main.removeCallbacksAndMessages(info.serviceName)
                        found[info.serviceName] = it
                        tell()
                    }
                    resolveNext()
                }
            }

            override fun onResolveFailed(info: NsdServiceInfo, error: Int) {
                main.post {
                    resolving = false
                    resolveNext()
                }
            }
        })
    }

    val listener = object : NsdManager.DiscoveryListener {
        override fun onServiceFound(info: NsdServiceInfo) {
            main.post {
                waiting += info
                resolveNext()
            }
        }

        override fun onServiceLost(info: NsdServiceInfo) {
            main.postDelayed(GONE_MS, info.serviceName) { if (found.remove(info.serviceName) != null) tell() }
        }

        override fun onDiscoveryStarted(type: String) {}
        override fun onDiscoveryStopped(type: String) {}
        override fun onStartDiscoveryFailed(type: String, error: Int) {}
        override fun onStopDiscoveryFailed(type: String, error: Int) {}
    }
    main.postDelayed(GONE_MS) { tell() }
    runCatching { nsd.discoverServices("_glass._tcp", NsdManager.PROTOCOL_DNS_SD, listener) }
    awaitClose {
        main.removeCallbacksAndMessages(null)
        runCatching { nsd.stopServiceDiscovery(listener) }
    }
}

private fun addresses(info: NsdServiceInfo): List<InetAddress> =
    if (Build.VERSION.SDK_INT >= 34) info.hostAddresses else @Suppress("DEPRECATION") listOfNotNull(info.host)

/** What an announcement says, as somewhere to connect; null when it's malformed. The same rules as `nearby::parse`. */
fun parseNearby(txt: Map<String, String>, port: Int, addresses: List<InetAddress>): Nearby? {
    val id = txt["id"].orEmpty()
    val tls = txt["tls"].orEmpty()
    if (!Regex("[A-Za-z0-9_-]{8,32}").matches(id) || !Regex("[A-Za-z0-9.-]{0,253}").matches(tls) || port !in 1..65535) return null
    // Home and office addresses only.
    val at = addresses.firstOrNull { it is Inet4Address && it.isSiteLocalAddress } ?: return null
    val name = txt["name"].orEmpty().filterNot(Char::isISOControl).take(64).trim()
    return Nearby(
        id = id,
        name = name.ifEmpty { "Glass computer" },
        os = txt["os"].orEmpty().filter(Char::isLetterOrDigit).take(16),
        // By a name that stays when its address changes: what it's remembered by.
        dns = if (tls.isEmpty()) "http://glass-$id.local:$port" else "https://$tls:$port",
        at = at.hostAddress!!,
    )
}
