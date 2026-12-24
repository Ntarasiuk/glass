package dev.glassdesk.app.session

import kotlin.math.abs
import kotlin.math.hypot
import kotlin.math.min

/** Where gestures go. Positions are 0..1 of the picture. */
interface Pointer {
    fun move(x: Float, y: Float)
    fun press(button: Int)
    fun release(button: Int)
    /** In this view's pixels, as far as the fingers went. */
    fun scroll(dx: Float, dy: Float)
    /** The picture was zoomed or panned here, or the pointer drawn here moved. */
    fun viewChanged()
}

/** Runs something later; the answer takes it back. */
fun interface Later {
    operator fun invoke(ms: Long, what: () -> Unit): () -> Unit
}

/**
 * Fingers on the picture, the same as in the web viewer (`web/input.js`).
 *
 * As a trackpad: one finger moves the pointer, a tap clicks, a second tap held (or a long
 * press) drags, two fingers tap for a right click, scroll, or pinch to zoom.
 * Direct: a tap clicks there, a drag drags, a long press is a right click; two fingers as
 * above, and three move the zoomed view.
 */
class Gestures(private val view: Viewport, private val out: Pointer, private val dp: Float, private val later: Later) {
    companion object {
        const val LEFT = 0
        const val RIGHT = 2
        private const val LONG_PRESS = 500L
        private const val TAP = 250L
        private const val DOUBLE_TAP = 300L
        /** A second finger this soon makes it a scroll, not a click. */
        private const val PRESS_DELAY = 120L
        private const val SLOP = 10f
        private const val DOUBLE_TAP_SLOP = 40f
        private const val PINCH = 0.08f
        private const val GAIN = 1.25f
        private const val ACCELERATION = 1.1f
        private const val ACCELERATION_MAX = 2.2f
    }

    data class Finger(val id: Int, val x: Float, val y: Float)

    private enum class Two { Undecided, Scroll, Zoom, Pan }

    var trackpad = true
        set(on) {
            cancel()
            field = on
        }

    /** The trackpad's pointer, 0..1 of the picture. */
    var x = 0.5f
        private set
    var y = 0.5f
        private set

    private var down = false
    private var startX = 0f
    private var startY = 0f
    private var startT = 0L
    private var lastX = 0f
    private var lastY = 0f
    private var lastT = 0L
    private var moved = false
    private var pressed = false
    /** Over, though fingers are still down (a right click was made). */
    private var done = false
    private var again = false
    private var two: Two? = null
    private var spread = 0f
    private var fromZoom = 1f
    private var midX = 0f
    private var midY = 0f
    private var tapT = Long.MIN_VALUE / 2
    private var tapX = 0f
    private var tapY = 0f
    private var timers = mutableListOf<() -> Unit>()

    private fun after(ms: Long, what: () -> Unit) {
        timers += later(ms, what)
    }

    private fun stopTimers() {
        timers.forEach { it() }
        timers.clear()
    }

    /** A finger came down; [fingers] has all of them. */
    fun down(fingers: List<Finger>, t: Long) {
        if (!view.ready) return
        if (fingers.size == 1) {
            cancel()
            val f = fingers[0]
            down = true
            startX = f.x; startY = f.y; startT = t
            lastX = f.x; lastY = f.y; lastT = t
            if (trackpad) {
                again = t - tapT < DOUBLE_TAP && hypot(f.x - tapX, f.y - tapY) < DOUBLE_TAP_SLOP * dp
                after(LONG_PRESS) { if (!moved && two == null) press() }
            } else {
                x = view.pictureX(f.x); y = view.pictureY(f.y)
                out.move(x, y)
                after(PRESS_DELAY) { if (two == null && !done) press() }
                after(LONG_PRESS) {
                    if (two == null && !moved && !done) {
                        if (pressed) lift()
                        click(RIGHT)
                        done = true
                    }
                }
            }
            return
        }
        if (!down || done) return
        stopTimers()
        // What one finger had pressed isn't dragged on by two.
        if (pressed) lift()
        two = Two.Undecided
        begin(fingers)
    }

    private fun begin(fingers: List<Finger>) {
        spread = spreadOf(fingers)
        fromZoom = view.zoom
        midX = midOf(fingers) { it.x }
        midY = midOf(fingers) { it.y }
    }

    fun move(fingers: List<Finger>, t: Long) {
        if (!down || done || fingers.isEmpty()) return
        if (two != null) {
            if (fingers.size >= 2) moveTwo(fingers)
            return
        }
        val f = fingers[0]
        if (!moved && hypot(f.x - startX, f.y - startY) > SLOP * dp) {
            moved = true
            if (trackpad) {
                stopTimers()
                if (again) press()
            } else if (!pressed) {
                stopTimers()
                press()
            }
        }
        if (!trackpad) {
            x = view.pictureX(f.x); y = view.pictureY(f.y)
            if (moved) out.move(x, y)
            return
        }
        if (!moved && !pressed) return
        val dx = f.x - lastX
        val dy = f.y - lastY
        // Slow is precise; a flick goes far. (Speeds in dp, so every screen feels the same.)
        val speed = hypot(dx, dy) / dp / maxOf(1L, t - lastT)
        val gain = GAIN * (1 + min(ACCELERATION_MAX, speed * ACCELERATION))
        lastX = f.x; lastY = f.y; lastT = t
        x = (x + dx * gain / (view.pictureWidth * view.zoom)).coerceIn(0f, 1f)
        y = (y + dy * gain / (view.pictureHeight * view.zoom)).coerceIn(0f, 1f)
        out.move(x, y)
        view.follow(x, y)
        out.viewChanged()
    }

    private fun moveTwo(fingers: List<Finger>) {
        val cx = midOf(fingers) { it.x }
        val cy = midOf(fingers) { it.y }
        val apart = abs(spreadOf(fingers) - spread)
        if (two == Two.Undecided) {
            // A pinch or a swipe: whichever they did more, since no swipe keeps fingers exactly as far apart.
            val along = hypot(cx - midX, cy - midY)
            if (apart > along && apart > maxOf(SLOP * dp, spread * PINCH)) two = Two.Zoom
            else if (along >= apart && along > SLOP * dp) two = Two.Scroll
            // With a pointer to follow, the view moves by itself.
            if (!trackpad && two != Two.Undecided && fingers.size > 2 && view.zoom > 1f) two = Two.Pan
            // What scrolls is what's under the pointer, and the computer's own may be elsewhere.
            if (two == Two.Scroll) out.move(x, y)
        }
        when (two) {
            Two.Zoom -> {
                view.pinch(fromZoom * (if (spread > 0) spreadOf(fingers) / spread else 1f), midX, midY, cx, cy)
                out.viewChanged()
            }
            Two.Pan -> {
                view.pinch(view.zoom, midX, midY, cx, cy)
                out.viewChanged()
            }
            Two.Scroll -> out.scroll(midX - cx, midY - cy)
            else -> return
        }
        midX = cx
        midY = cy
    }

    /** A finger went up; [left] are still down. */
    fun up(left: List<Finger>, t: Long) {
        if (!down) return
        if (left.isNotEmpty()) {
            if (left.size >= 2) begin(left)
            return
        }
        stopTimers()
        val quick = t - startT
        when {
            done -> {}
            pressed -> lift()
            two == Two.Undecided && quick < TAP * 3 / 2 -> {
                if (trackpad) out.move(x, y)
                click(RIGHT)
            }
            two != null -> if (view.zoom < 1.05f && view.zoom != 1f) {
                view.reset()
                out.viewChanged()
            }
            !trackpad -> click(LEFT)
            !moved && quick < TAP -> {
                out.move(x, y)
                click(LEFT)
                tapT = t; tapX = startX; tapY = startY
            }
        }
        clear()
    }

    /** Ends a gesture cut short: nothing stays pressed on the computer. */
    fun cancel() {
        stopTimers()
        if (pressed) lift()
        clear()
    }

    /** The pointer went somewhere by other means (a mouse). */
    fun at(x: Float, y: Float) {
        this.x = x.coerceIn(0f, 1f)
        this.y = y.coerceIn(0f, 1f)
    }

    private fun clear() {
        down = false
        moved = false
        done = false
        again = false
        two = null
    }

    private fun press() {
        if (pressed) return
        pressed = true
        out.move(x, y)
        out.press(LEFT)
    }

    private fun lift() {
        pressed = false
        out.release(LEFT)
    }

    private fun click(button: Int) {
        out.press(button)
        out.release(button)
    }

    private fun spreadOf(f: List<Finger>) = hypot(f[0].x - f[1].x, f[0].y - f[1].y)
    private inline fun midOf(f: List<Finger>, of: (Finger) -> Float) = f.fold(0f) { sum, it -> sum + of(it) } / f.size
}
