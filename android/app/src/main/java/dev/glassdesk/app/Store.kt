package dev.glassdesk.app

import android.content.Context
import androidx.core.content.edit
import org.json.JSONArray
import org.json.JSONObject

/** What the app remembers between visits. (Passes and tokens are the native side's, in its own files.) */
class Store(context: Context) {
    private val prefs = context.getSharedPreferences("glass", Context.MODE_PRIVATE)

    var tailnet: List<TailnetComputer>
        get() = list("tailnet") { TailnetComputer(it.getString("dns"), it.getString("name"), it.optString("os"), false) }
        set(v) = put("tailnet", v.map { JSONObject().put("dns", it.dns).put("name", it.name).put("os", it.os) })

    var linked: List<LinkedComputer>
        get() = list("linked") { LinkedComputer(it.getString("key"), it.getString("base"), it.getString("name"), it.optString("os")) }
        set(v) = put("linked", v.map { JSONObject().put("key", it.key).put("base", it.base).put("name", it.name).put("os", it.os) })

    /** One finger moves the pointer like a laptop's trackpad; null: never chosen. */
    var trackpad: Boolean?
        get() = if (prefs.contains("trackpad")) prefs.getBoolean("trackpad", true) else null
        set(v) = prefs.edit { if (v == null) remove("trackpad") else putBoolean("trackpad", v) }

    var sound: Boolean
        get() = prefs.getBoolean("sound", true)
        set(v) = prefs.edit { putBoolean("sound", v) }

    /** Sessions stay sideways, however the phone is held. */
    var landscape: Boolean
        get() = prefs.getBoolean("landscape", false)
        set(v) = prefs.edit { putBoolean("landscape", v) }

    /** The gestures were explained once. */
    var explained: Boolean
        get() = prefs.getBoolean("explained", false)
        set(v) = prefs.edit { putBoolean("explained", v) }

    /** A computer let this device in: listed from now on. ([Way.Kind.Saved] ones the native side keeps.) */
    fun opened(target: JSONObject, name: String, os: String) {
        val remote = target.optJSONArray("remote")
        val dns = target.optString("dns")
        if (remote != null) {
            val it = LinkedComputer(remote.getString(1), remote.getString(0), name, os)
            linked = linked.filter { l -> l.key != it.key } + it
        } else if (target.isNull("at")) {
            val host = dns.substringAfter("://").substringBefore('/').substringBefore(':')
            if (host.endsWith(".ts.net")) tailnet = tailnet.filter { it.dns != host } + TailnetComputer(host, name, os, false)
        }
    }

    fun forget(kept: Kept) = when (kept) {
        is Kept.Address -> Native.forget(kept.id, kept.dns)
        is Kept.Tailnet -> {
            tailnet = tailnet.filter { it.dns != kept.dns }
            Native.forget("", kept.dns)
        }
        is Kept.Link -> {
            linked = linked.filter { it.key != kept.key }
            Native.forget("", "remote:${kept.key.take(12)}")
        }
    }

    private fun <T> list(key: String, read: (JSONObject) -> T): List<T> = runCatching {
        val a = JSONArray(prefs.getString(key, "[]"))
        List(a.length()) { read(a.getJSONObject(it)) }
    }.getOrDefault(emptyList())

    private fun put(key: String, items: List<JSONObject>) = prefs.edit { putString(key, JSONArray(items).toString()) }
}
