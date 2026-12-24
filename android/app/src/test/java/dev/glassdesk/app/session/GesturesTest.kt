package dev.glassdesk.app.session

import dev.glassdesk.app.session.Gestures.Finger
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class GesturesTest {
    private val done = mutableListOf<String>()
    private var scrolled = 0f
    private val out = object : Pointer {
        override fun move(x: Float, y: Float) { if (done.lastOrNull() != "move") done += "move" }
        override fun press(button: Int) { done += "press $button" }
        override fun release(button: Int) { done += "release $button" }
        override fun scroll(dx: Float, dy: Float) { scrolled += dy }
        override fun viewChanged() = Unit
    }
    // Time, by hand.
    private var now = 1000L
    private val timers = mutableListOf<Pair<Long, () -> Unit>>()
    private val view = Viewport().apply { size(1000f, 2000f, 1600, 1000) }
    private val g = Gestures(view, out, 1f) { ms, what ->
        val t = (now + ms) to what
        timers += t
        return@Gestures { timers -= t }
    }

    private fun pass(ms: Long) {
        now += ms
        timers.filter { it.first <= now }.sortedBy { it.first }.forEach { if (timers.remove(it)) it.second() }
    }

    private fun f(vararg at: Pair<Int, Int>) = at.mapIndexed { i, (x, y) -> Finger(i, x.toFloat(), y.toFloat()) }
    private fun tap(x: Int, y: Int) {
        g.down(f(x to y), now)
        pass(50)
        g.up(emptyList(), now)
    }

    @Test fun trackpadTapClicksWhereThePointerIs() {
        tap(10, 10)
        assertEquals(listOf("move", "press 0", "release 0"), done)
        assertEquals(0.5f, g.x, 0f)
    }

    @Test fun trackpadSlideOnlyMoves() {
        g.down(f(100 to 100), now)
        pass(16); g.move(f(150 to 100), now)
        pass(16); g.move(f(200 to 100), now)
        pass(600); g.up(emptyList(), now)
        assertEquals(listOf("move"), done)
        assertTrue(g.x > 0.55f)
    }

    @Test fun trackpadTapThenHoldAndSlideDrags() {
        tap(100, 100)
        done.clear()
        pass(80)
        g.down(f(100 to 100), now)
        pass(16); g.move(f(130 to 100), now)
        pass(16); g.up(emptyList(), now)
        assertEquals(listOf("move", "press 0", "move", "release 0"), done)
    }

    @Test fun twoFingerTapIsARightClick() {
        for (trackpad in listOf(true, false)) {
            done.clear()
            g.trackpad = trackpad
            g.down(f(400 to 1000), now)
            pass(20)
            g.down(f(400 to 1000, 500 to 1000), now)
            pass(60)
            g.up(f(400 to 1000), now)
            g.up(emptyList(), now)
            assertEquals(listOf("move", "press 2", "release 2"), done)
        }
    }

    @Test fun twoFingersScrollAsFarAsTheyGo() {
        g.down(f(400 to 1000), now)
        g.down(f(400 to 1000, 500 to 1000), now)
        g.move(f(400 to 980, 500 to 980), now)
        g.move(f(400 to 900, 500 to 900), now)
        assertEquals(100f, scrolled, 0.01f)
        g.up(emptyList(), now)
        assertEquals("scrolls where the pointer is shown", listOf("move"), done)
    }

    @Test fun pinchZoomsAndBackSnaps() {
        g.down(f(450 to 1000), now)
        g.down(f(450 to 1000, 550 to 1000), now)
        g.move(f(400 to 1000, 600 to 1000), now)
        assertEquals(2f, view.zoom, 0.01f)
        g.move(f(449 to 1000, 551 to 1000), now)
        g.up(emptyList(), now)
        assertEquals(1f, view.zoom, 0f)
    }

    @Test fun zoomedInTwoFingersScrollAndThreeMoveTheView() {
        g.trackpad = false
        view.pinch(3f, 500f, 1000f, 500f, 1000f)
        val x = view.x
        g.down(f(400 to 1000), now)
        g.down(f(400 to 1000, 500 to 1000), now)
        g.move(f(400 to 900, 500 to 900), now)
        assertEquals(100f, scrolled, 0.01f)
        assertEquals(x, view.x, 0f)
        g.up(emptyList(), now)
        g.down(f(400 to 1000), now)
        g.down(f(400 to 1000, 500 to 1000), now)
        g.down(f(400 to 1000, 500 to 1000, 600 to 1000), now)
        g.move(f(460 to 1000, 560 to 1000, 660 to 1000), now)
        assertEquals(x + 60, view.x, 0.01f)
        assertEquals(100f, scrolled, 0.01f)
        assertEquals(3f, view.zoom, 0f)
    }

    @Test fun aSwipeWithUnsteadyFingersIsNoPinch() {
        g.down(f(400 to 1000), now)
        g.down(f(400 to 1000, 500 to 1000), now)
        g.move(f(385 to 900, 500 to 900), now)
        assertEquals(100f, scrolled, 0.01f)
        assertEquals(1f, view.zoom, 0f)
    }

    @Test fun directTapClicksThereAndALongOneRightClicks() {
        g.trackpad = false
        tap(250, 1000)
        assertEquals(listOf("move", "press 0", "release 0"), done)
        assertEquals(0.25f, g.x, 0.001f)
        done.clear()
        g.down(f(250 to 1000), now)
        pass(130); pass(400)
        g.up(emptyList(), now)
        assertEquals(listOf("move", "press 0", "release 0", "press 2", "release 2"), done)
    }

    @Test fun nothingStaysPressedWhenItsCutShort() {
        g.trackpad = false
        g.down(f(250 to 1000), now)
        pass(130)
        g.cancel()
        assertEquals("release 0", done.last())
    }
}

class ViewportTest {
    private val v = Viewport().apply { size(1000f, 2000f, 1600, 1000) }

    @Test fun fitsInTheMiddle() {
        assertEquals(1000f, v.pictureWidth, 0f)
        assertEquals(625f, v.pictureHeight, 0f)
        assertEquals(687.5f, v.screenY(0f), 0.01f)
        assertEquals(0.5f, v.pictureY(1000f), 0.001f)
    }

    @Test fun zoomKeepsWhatsUnderTheFingers() {
        val at = v.pictureX(300f)
        v.pinch(3f, 300f, 1000f, 300f, 1000f)
        assertEquals(at, v.pictureX(300f), 0.001f)
        // And never shows past the edges.
        v.pinch(3f, 300f, 1000f, 5000f, 1000f)
        assertEquals(0f, v.screenX(0f), 0.01f)
    }

    @Test fun movesUpForTheKeyboardAndBack() {
        v.keyboard(900f, 0.9f)
        assertTrue(v.screenY(1f) <= 1100.5f)
        v.keyboard(0f, 0.9f)
        assertEquals(687.5f, v.screenY(0f), 0.01f)
    }
}

class EditsTest {
    @Test fun onlyWhatChanged() {
        assertEquals(0 to "lo", edits("hel", "hello"))
        assertEquals(2 to "he ", edits("teh", "the "))
        assertEquals(1 to "", edits("a😀", "a"))
        // Two emoji that begin the same way, in UTF-16.
        assertEquals(1 to "😁", edits("😀", "😁"))
    }
}
