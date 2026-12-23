package dev.glassdesk.app

import java.net.InetAddress
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class NetworkTest {
    private fun ip(vararg a: String) = a.map(InetAddress::getByName)

    @Test fun tailscaleIsToldFromOtherVpns() {
        assertTrue(isTailscale(ip("100.101.1.2", "fd7a:115c:a1e0::1"), null, emptyList()))
        assertTrue(isTailscale(ip("100.101.1.2"), "tail1.ts.net", ip("100.100.100.100")))
        // Others (and phone networks) use 100.64.0.0/10 too.
        assertFalse(isTailscale(ip("100.101.1.2"), null, ip("1.1.1.1")))
        assertFalse(isTailscale(ip("10.8.0.2"), "corp.example.com", ip("10.8.0.1")))
    }

    @Test fun theTailnetsDomain() {
        assertEquals("tail1.ts.net", tailnetDomain("corp.example.com,tail1.ts.net"))
        assertNull(tailnetDomain(null))
    }

    @Test fun announcements() {
        val txt = mapOf("id" to "abcdefgh1234", "name" to "Ana's\u0007 Mac", "os" to "macos")
        val n = parseNearby(txt, 8080, ip("fe80::1", "192.168.1.5"))
        assertEquals(Nearby("abcdefgh1234", "Ana's Mac", "macos", "http://glass-abcdefgh1234.local:8080", "192.168.1.5"), n)
        assertEquals("https://mac.tail1.ts.net:443", parseNearby(txt + ("tls" to "mac.tail1.ts.net"), 443, ip("10.0.0.2"))!!.dns)
        // Somewhere out on the internet is no neighbour.
        assertNull(parseNearby(txt, 8080, ip("8.8.8.8")))
        assertNull(parseNearby(txt + ("id" to "../x"), 8080, ip("192.168.1.5")))
        assertNull(parseNearby(txt + ("tls" to "a/b"), 8080, ip("192.168.1.5")))
        assertNotNull(parseNearby(txt - "name", 8080, ip("192.168.1.5")))
    }
}
