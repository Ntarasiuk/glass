package dev.glassdesk.app

import org.json.JSONArray
import org.json.JSONObject

/** A way to a computer, as [Native.open] takes it. */
data class Way(val kind: Kind, val dns: String, val at: String? = null, val remote: Pair<String, String>? = null, val token: String? = null, val link: String? = null) {
    enum class Kind { Tailscale, Nearby, Saved, Account }

    fun target(name: String): String = JSONObject()
        .put("name", name).put("dns", dns).putOpt("at", at).putOpt("token", token).putOpt("link", link)
        .putOpt("remote", remote?.let { JSONArray(listOf(it.first, it.second)) })
        .toString()

    companion object {
        fun remote(base: String, key: String) = Way(Kind.Account, "remote:${key.take(12)}", remote = base to key)
    }
}

/** A computer in the list. */
data class Computer(
    val name: String,
    val os: String,
    /** Null: only trying would tell. */
    val online: Boolean?,
    /** Best first. Empty: no way there right now. */
    val ways: List<Way>,
    /** Where to find it, in a few words. */
    val where: String,
    /** It would open if Tailscale were on. */
    val needsTailscale: Boolean = false,
    /** Kept on this device: it can be forgotten. */
    val kept: List<Kept> = emptyList(),
)

/** What this device remembers a computer by. */
sealed interface Kept {
    data class Address(val id: String, val dns: String) : Kept
    data class Tailnet(val dns: String) : Kept
    data class Link(val key: String) : Kept
}

data class TailnetComputer(val dns: String, val name: String, val os: String, val online: Boolean)
data class AccountComputer(val key: String, val name: String, val online: Boolean, val nearbyId: String)
data class SavedComputer(val id: String, val name: String, val os: String, val dns: String, val at: String?)
/** One opened through a link from anywhere, by its public key. */
data class LinkedComputer(val key: String, val base: String, val name: String, val os: String)

/** Tailscale's name for a computer called this ("Ana's Mac mini" is `anas-mac-mini`). */
fun tailnetName(name: String): String =
    name.lowercase().replace(Regex("['’]"), "").replace(Regex("[^a-z0-9]+"), "-").trim('-')

/**
 * Every computer once, however many ways there are to it. The same one is known by its key
 * (the account, a link, this Wi-Fi), or by its name on a tailnet, where names are taken once
 * and its certificate proves it. A name heard on the Wi-Fi proves nothing, so it only ever
 * makes a row of its own.
 */
fun merge(
    base: String,
    tailscaleOn: Boolean,
    tailnet: List<TailnetComputer>,
    account: List<AccountComputer>,
    saved: List<SavedComputer>,
    nearby: List<Nearby>,
    linked: List<LinkedComputer>,
): List<Computer> {
    val accountLeft = account.toMutableList()
    val linkedLeft = linked.filter { l -> account.none { it.key == l.key } }.toMutableList()
    val nearbyLeft = nearby.toMutableList()
    val out = mutableListOf<Computer>()

    for (t in tailnet) {
        val label = t.dns.substringBefore('.')
        val onAccount = accountLeft.firstOrNull { tailnetName(it.name) == label }?.also(accountLeft::remove)
        val byLink = linkedLeft.firstOrNull { tailnetName(it.name) == label }?.also(linkedLeft::remove)
        val direct = tailscaleOn && t.online
        // Here under its tailnet name: its certificate has to be for that name, so it's no guess.
        val heard = nearbyLeft.firstOrNull { it.dns.startsWith("https://${t.dns}:") }?.also(nearbyLeft::remove)
        val ways = buildList {
            if (direct) add(Way(Way.Kind.Tailscale, t.dns))
            if (heard != null) add(Way(Way.Kind.Nearby, heard.dns, at = heard.at))
            if (onAccount?.online == true) add(Way.remote(base, onAccount.key))
            if (byLink != null) add(Way.remote(byLink.base, byLink.key))
        }
        nearbyLeft.removeAll { it.id == onAccount?.nearbyId }
        out += Computer(
            name = onAccount?.name ?: t.name,
            os = t.os,
            online = if (!tailscaleOn && ways.isEmpty()) null else ways.isNotEmpty(),
            ways = ways,
            where = when {
                direct -> "Tailscale"
                heard != null -> "This Wi-Fi"
                onAccount != null -> "Your account"
                else -> "Tailscale"
            },
            needsTailscale = !tailscaleOn && ways.isEmpty(),
            kept = listOfNotNull(Kept.Tailnet(t.dns), byLink?.let { Kept.Link(it.key) }),
        )
    }
    for (s in saved) {
        // Over HTTPS it's the tailnet's own name: that one's listed.
        if (tailnet.any { s.dns.contains("://${it.dns}:") || s.dns.endsWith("://${it.dns}") }) {
            nearbyLeft.removeAll { it.id == s.id }
            continue
        }
        val heard = nearbyLeft.firstOrNull { it.id == s.id }?.also(nearbyLeft::remove)
        val onAccount = accountLeft.firstOrNull { it.nearbyId == s.id }?.also(accountLeft::remove)
        val at = s.at ?: heard?.at
        val ways = buildList {
            if (at != null) add(Way(Way.Kind.Saved, s.dns, at = at))
            if (onAccount?.online == true) add(Way.remote(base, onAccount.key))
        }
        out += Computer(
            name = s.name, os = s.os, online = ways.isNotEmpty(), ways = ways,
            where = when {
                heard != null -> "This Wi-Fi"
                at != null -> at
                onAccount != null -> "Your account"
                else -> "Not answering from here"
            },
            kept = listOf(Kept.Address(s.id, s.dns)),
        )
    }
    for (a in accountLeft) {
        // On this Wi-Fi too: still opened by its key, which finds the short way there by itself.
        val heard = nearbyLeft.firstOrNull { it.id == a.nearbyId }?.also(nearbyLeft::remove)
        out += Computer(
            name = a.name, os = heard?.os.orEmpty(), online = a.online,
            ways = if (a.online) listOf(Way.remote(base, a.key)) else emptyList(), where = "Your account",
        )
    }
    for (l in linkedLeft) {
        out += Computer(l.name, l.os, online = null, ways = listOf(Way.remote(l.base, l.key)), where = "From a link", kept = listOf(Kept.Link(l.key)))
    }
    for (n in nearbyLeft) {
        out += Computer(n.name, n.os, online = true, ways = listOf(Way(Way.Kind.Nearby, n.dns, at = n.at)), where = "This Wi-Fi")
    }
    return out.sortedWith(compareBy({ it.online == false }, { it.name.lowercase() }))
}
