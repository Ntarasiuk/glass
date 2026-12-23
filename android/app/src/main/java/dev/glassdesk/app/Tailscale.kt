package dev.glassdesk.app

import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.ConnectivityManager
import android.net.LinkProperties
import android.net.Network
import android.net.NetworkCapabilities
import android.net.NetworkRequest
import androidx.core.net.toUri
import java.net.InetAddress
import kotlinx.coroutines.channels.awaitClose
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.callbackFlow
import kotlinx.coroutines.flow.distinctUntilChanged

/** Tailscale on this device. */
sealed interface Tailscale {
    /** Not known yet (a moment, at startup). */
    data object Checking : Tailscale
    data object NotInstalled : Tailscale
    data object Off : Tailscale
    /** [domain]: the tailnet's (`tail1234.ts.net`), when MagicDNS is on. */
    data class On(val domain: String?) : Tailscale
}

private const val PACKAGE = "com.tailscale.ipn"

/**
 * Whether Tailscale is on, as it changes. Tailscale is a VPN to Android, and which one a VPN
 * is shows in its addresses: no permission, and nothing asked of Tailscale itself.
 */
fun tailscale(context: Context): Flow<Tailscale> = callbackFlow {
    val connectivity = context.getSystemService(ConnectivityManager::class.java)
    val vpns = mutableMapOf<Network, LinkProperties>()
    fun installed() = tailscaleInstalled(context)
    fun tell() {
        val on = vpns.values.firstOrNull { l -> isTailscale(l.linkAddresses.map { it.address }, l.domains, l.dnsServers) }
        trySend(
            when {
                on != null -> Tailscale.On(tailnetDomain(on.domains))
                installed() -> Tailscale.Off
                else -> Tailscale.NotInstalled
            },
        )
    }
    val callback = object : ConnectivityManager.NetworkCallback() {
        override fun onLinkPropertiesChanged(network: Network, link: LinkProperties) {
            vpns[network] = link
            tell()
        }

        override fun onLost(network: Network) {
            vpns.remove(network)
            tell()
        }
    }
    val vpn = NetworkRequest.Builder()
        .addTransportType(NetworkCapabilities.TRANSPORT_VPN)
        .removeCapability(NetworkCapabilities.NET_CAPABILITY_NOT_VPN)
        // One without the internet (no exit node) is still a VPN.
        .removeCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)
        .removeCapability(NetworkCapabilities.NET_CAPABILITY_TRUSTED)
        .build()
    connectivity.registerNetworkCallback(vpn, callback, android.os.Handler(context.mainLooper))
    // With no VPN there's nothing to be called back about.
    val quiet = Runnable { tell() }
    val main = android.os.Handler(context.mainLooper)
    main.postDelayed(quiet, 300)
    awaitClose {
        main.removeCallbacks(quiet)
        connectivity.unregisterNetworkCallback(callback)
    }
}.distinctUntilChanged()

/** Addresses only Tailscale gives out (its own IPv6 range), or shared ones (100.64.0.0/10) with its DNS. */
fun isTailscale(addresses: List<InetAddress>, domains: String?, dns: List<InetAddress>): Boolean {
    val bytes = addresses.map { it.address.map(Byte::toInt) }
    if (bytes.any { b -> b.size == 16 && b.take(6).map { it and 0xff } == listOf(0xfd, 0x7a, 0x11, 0x5c, 0xa1, 0xe0) }) return true
    val shared = bytes.any { b -> b.size == 4 && b[0] == 100 && (b[1] and 0xc0) == 0x40 }
    return shared && (tailnetDomain(domains) != null || dns.any { it.hostAddress == "100.100.100.100" })
}

/** The tailnet's own domain among a network's search domains. */
fun tailnetDomain(domains: String?): String? =
    domains?.split(',', ' ')?.map { it.trim().trimEnd('.').lowercase() }?.firstOrNull { it.endsWith(".ts.net") }

fun tailscaleInstalled(context: Context): Boolean = try {
    context.packageManager.getPackageInfo(PACKAGE, 0)
    true
} catch (_: PackageManager.NameNotFoundException) {
    false
}

/**
 * Asks Tailscale to connect, the way it lets automation apps. It does so only when it's
 * signed in and was allowed to be a VPN before; otherwise [openTailscale] is the way.
 */
fun turnOnTailscale(context: Context) {
    context.sendBroadcast(Intent("com.tailscale.ipn.CONNECT_VPN").setComponent(ComponentName(PACKAGE, "$PACKAGE.IPNReceiver")))
}

/** Opens Tailscale, or its page in the store when it isn't installed. */
fun openTailscale(context: Context) {
    val app = context.packageManager.getLaunchIntentForPackage(PACKAGE)
    val store = Intent(Intent.ACTION_VIEW, "https://play.google.com/store/apps/details?id=$PACKAGE".toUri())
    runCatching { context.startActivity((app ?: store).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)) }
}
