package dev.glassdesk.app

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class ComputersTest {
    private val base = "https://glassdesk.dev"

    private fun merged(
        on: Boolean = true,
        tailnet: List<TailnetComputer> = emptyList(),
        account: List<AccountComputer> = emptyList(),
        saved: List<SavedComputer> = emptyList(),
        nearby: List<Nearby> = emptyList(),
        linked: List<LinkedComputer> = emptyList(),
    ) = merge(base, on, tailnet, account, saved, nearby, linked)

    private val mini = TailnetComputer("mac-mini.tail1.ts.net", "mac-mini", "macos", true)
    private val miniAccount = AccountComputer("key-key-key-key", "Mac mini", true, "abc")

    @Test fun namesAsTailscaleMakesThem() {
        assertEquals("anas-mac-mini", tailnetName("Ana's Mac mini"))
        assertEquals("anas-mac-mini", tailnetName("Ana’s Mac mini"))
        assertEquals("desktop-7", tailnetName(" DESKTOP_7 "))
    }

    @Test fun oneComputerFoundTwoWaysIsOneRow() {
        val c = merged(tailnet = listOf(mini), account = listOf(miniAccount)).single()
        assertEquals("Mac mini", c.name)
        assertEquals(listOf(Way.Kind.Tailscale, Way.Kind.Account), c.ways.map { it.kind })
        assertEquals("Tailscale", c.where)
    }

    @Test fun withTailscaleOffItGoesThroughTheAccount() {
        val c = merged(on = false, tailnet = listOf(mini), account = listOf(miniAccount)).single()
        assertEquals(listOf(Way.Kind.Account), c.ways.map { it.kind })
        assertFalse(c.needsTailscale)
    }

    @Test fun withTailscaleOffAndNoOtherWayItAsksForIt() {
        val c = merged(on = false, tailnet = listOf(mini)).single()
        assertTrue(c.needsTailscale)
        assertEquals(null, c.online)
    }

    @Test fun aNameOnTheWifiIsNoProof() {
        val fake = Nearby("evil", "mac-mini", "macos", "http://mac-mini.local:8080", "192.168.1.66:8080")
        val all = merged(tailnet = listOf(mini), account = listOf(miniAccount), nearby = listOf(fake))
        assertEquals(2, all.size)
        assertTrue(all.none { c -> c.ways.any { it.kind == Way.Kind.Account } && c.ways.any { it.at != null } })
    }

    @Test fun theSameKeyOnTheWifiIsTheSameComputer() {
        val heard = Nearby("abc", "Mac mini", "macos", "http://mac-mini.local:8080", "192.168.1.5:8080")
        assertEquals(1, merged(account = listOf(miniAccount), nearby = listOf(heard)).size)
    }

    @Test fun offOnesComeLast() {
        val off = TailnetComputer("a.tail1.ts.net", "a", "linux", false)
        assertEquals(listOf("mac-mini", "a"), merged(tailnet = listOf(off, mini)).map { it.name })
    }
}
