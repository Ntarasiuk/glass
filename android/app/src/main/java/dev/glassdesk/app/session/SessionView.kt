package dev.glassdesk.app.session

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.Path
import android.text.InputType
import android.view.InputDevice
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.Surface
import android.view.SurfaceHolder
import android.view.SurfaceView
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputConnection
import android.view.inputmethod.InputMethodManager
import android.widget.FrameLayout
import androidx.core.graphics.withTranslation
import kotlin.math.roundToInt

/** The computer's screen, and everything done to it with fingers, a mouse, a pen or keys. */
@SuppressLint("ViewConstructor") // Made in code, never from a layout.
class SessionView(context: Context, private val host: Host) : FrameLayout(context), Pointer, Typing.Out {
    interface Host {
        fun surface(surface: Surface?)
        fun pointer(kind: Int, button: Int, a: Float, b: Float)
        fun key(keycode: Int, down: Boolean)
        /** [chord]: with keys held, so it's about the keys rather than the text. */
        fun type(text: String, chord: Boolean)
        /** The picture's size here, in pixels: more than that needn't be sent. */
        fun shownAt(width: Int, height: Int)
        /** Takes the keys held down in the row above the keyboard, for one key or click. */
        fun takeHeld(): List<Int>
    }

    private companion object {
        const val MOVE = 0
        const val PRESS = 1
        const val RELEASE = 2
        const val SCROLL = 3
        const val SHOWN_AT_MS = 300L
        /** How far one notch of a mouse wheel scrolls, in the computer's points. */
        const val NOTCH = 60f
    }

    private val dp = resources.displayMetrics.density
    private val picture = SurfaceView(context)
    private val port = Viewport()
    private val gestures = Gestures(port, this, dp) { ms, what ->
        val r = Runnable(what)
        postDelayed(r, ms)
        return@Gestures { removeCallbacks(r) }
    }
    private var typing: Typing? = null
    private var videoWidth = 0
    private var videoHeight = 0
    /** How wide the computer's screen is in its own points, to scroll as far as the fingers go. */
    var pointsWidth = 0f
    /** When the picture was last tapped (uptime). */
    var tappedAt = 0L
        private set
    var trackpad: Boolean
        get() = gestures.trackpad
        set(on) {
            gestures.trackpad = on
            invalidate()
        }
    private val down = mutableSetOf<Int>()
    private val buttons = mutableSetOf<Int>()
    private val sayShown = Runnable {
        if (port.ready) host.shownAt((port.pictureWidth * port.zoom).roundToInt(), (port.pictureHeight * port.zoom).roundToInt())
    }

    private val arrow = Path().apply {
        // An arrow like a computer's own, its point at 0,0.
        moveTo(0f, 0f); lineTo(0f, 17f); lineTo(4.2f, 13.2f); lineTo(7f, 19.6f); lineTo(9.8f, 18.4f); lineTo(7f, 12.2f); lineTo(12.4f, 12f); close()
    }
    private val fill = Paint(Paint.ANTI_ALIAS_FLAG).apply { color = Color.BLACK }
    private val edge = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        color = Color.WHITE
        style = Paint.Style.STROKE
        strokeWidth = 1.6f
        strokeJoin = Paint.Join.ROUND
    }

    init {
        isFocusable = true
        isFocusableInTouchMode = true
        defaultFocusHighlightEnabled = false
        setWillNotDraw(false)
        contentDescription = "The computer's screen"
        picture.pivotX = 0f
        picture.pivotY = 0f
        addView(picture, LayoutParams(1, 1))
        picture.holder.addCallback(object : SurfaceHolder.Callback {
            override fun surfaceCreated(holder: SurfaceHolder) = host.surface(holder.surface)
            override fun surfaceChanged(holder: SurfaceHolder, format: Int, width: Int, height: Int) = Unit
            override fun surfaceDestroyed(holder: SurfaceHolder) = host.surface(null)
        })
    }

    /** The surface, if there is one: for a session started after it was made. */
    val surface: Surface? get() = picture.holder.surface?.takeIf { it.isValid }

    fun video(width: Int, height: Int) {
        if (width == videoWidth && height == videoHeight) return
        videoWidth = width
        videoHeight = height
        arrange()
    }

    /** What the keyboard and the keys above it cover, in pixels. */
    fun covered(px: Int) {
        port.keyboard(px.toFloat(), gestures.y)
        viewChanged()
    }

    override fun onSizeChanged(w: Int, h: Int, oldW: Int, oldH: Int) {
        super.onSizeChanged(w, h, oldW, oldH)
        // Not from within a layout.
        post(::arrange)
    }

    private fun arrange() {
        gestures.cancel()
        port.size(width.toFloat(), height.toFloat(), videoWidth, videoHeight)
        if (!port.ready) return
        val w = port.pictureWidth.roundToInt()
        val h = port.pictureHeight.roundToInt()
        if (picture.layoutParams.width != w || picture.layoutParams.height != h) picture.layoutParams = LayoutParams(w, h)
        viewChanged()
    }

    override fun viewChanged() {
        if (!port.ready) return
        picture.scaleX = port.zoom
        picture.scaleY = port.zoom
        picture.translationX = port.screenX(0f)
        picture.translationY = port.screenY(0f)
        invalidate()
        removeCallbacks(sayShown)
        postDelayed(sayShown, SHOWN_AT_MS)
    }

    override fun dispatchDraw(canvas: Canvas) {
        super.dispatchDraw(canvas)
        if (!trackpad || !port.ready) return
        // Drawn here at once; the one in the picture follows a moment later.
        canvas.withTranslation(port.screenX(gestures.x), port.screenY(gestures.y)) {
            scale(dp, dp)
            drawPath(arrow, fill)
            drawPath(arrow, edge)
        }
    }

    // ---- Pointer ----

    override fun move(x: Float, y: Float) = host.pointer(MOVE, 0, x.coerceIn(0f, 1f), y.coerceIn(0f, 1f))

    /** Keys held in the key row, for this click. */
    private var held = emptyList<Int>()

    override fun press(button: Int) {
        typing?.forget()
        held = host.takeHeld()
        held.forEach { host.key(it, true) }
        host.pointer(PRESS, button, 0f, 0f)
    }

    override fun release(button: Int) {
        host.pointer(RELEASE, button, 0f, 0f)
        held.asReversed().forEach { host.key(it, false) }
        held = emptyList()
        tappedAt = android.os.SystemClock.uptimeMillis()
    }

    override fun scroll(dx: Float, dy: Float) {
        val points = if (pointsWidth > 0) pointsWidth / (port.pictureWidth * port.zoom) else 1 / dp
        host.pointer(SCROLL, 0, dx * points, dy * points)
    }

    private fun fingers(e: MotionEvent, but: Int = -1) =
        (0 until e.pointerCount).filter { it != but }.map { Gestures.Finger(e.getPointerId(it), e.getX(it), e.getY(it)) }

    @SuppressLint("ClickableViewAccessibility") // Taps are for the computer, at a place in the picture.
    override fun onTouchEvent(e: MotionEvent): Boolean {
        if (e.isFromSource(InputDevice.SOURCE_MOUSE)) return mouse(e)
        when (e.actionMasked) {
            MotionEvent.ACTION_DOWN, MotionEvent.ACTION_POINTER_DOWN -> {
                requestFocus()
                gestures.down(fingers(e), e.eventTime)
            }
            MotionEvent.ACTION_MOVE -> gestures.move(fingers(e), e.eventTime)
            MotionEvent.ACTION_UP, MotionEvent.ACTION_POINTER_UP -> gestures.up(fingers(e, e.actionIndex), e.eventTime)
            MotionEvent.ACTION_CANCEL -> gestures.cancel()
        }
        return true
    }

    override fun onGenericMotionEvent(e: MotionEvent): Boolean = if (e.isFromSource(InputDevice.SOURCE_MOUSE)) mouse(e) else super.onGenericMotionEvent(e)

    /** A real mouse or trackpad: where it points is where it is. */
    private fun mouse(e: MotionEvent): Boolean {
        if (!port.ready) return true
        gestures.at(port.pictureX(e.x), port.pictureY(e.y))
        when (e.actionMasked) {
            MotionEvent.ACTION_DOWN, MotionEvent.ACTION_HOVER_MOVE, MotionEvent.ACTION_MOVE -> move(gestures.x, gestures.y)
            MotionEvent.ACTION_BUTTON_PRESS -> button(e)?.let {
                requestFocus()
                move(gestures.x, gestures.y)
                if (buttons.add(it)) press(it)
            }
            MotionEvent.ACTION_BUTTON_RELEASE -> button(e)?.let { if (buttons.remove(it)) release(it) }
            MotionEvent.ACTION_CANCEL -> letGo()
            MotionEvent.ACTION_SCROLL -> host.pointer(SCROLL, 0, e.getAxisValue(MotionEvent.AXIS_HSCROLL) * NOTCH, -e.getAxisValue(MotionEvent.AXIS_VSCROLL) * NOTCH)
        }
        invalidate()
        return true
    }

    private fun button(e: MotionEvent) = when (e.actionButton) {
        MotionEvent.BUTTON_PRIMARY -> 0
        MotionEvent.BUTTON_TERTIARY -> 1
        MotionEvent.BUTTON_SECONDARY -> 2
        else -> null
    }

    // ---- Keys ----

    override fun onKeyDown(keyCode: Int, e: KeyEvent): Boolean {
        val key = Keys.of(keyCode) ?: return super.onKeyDown(keyCode, e)
        typing?.forget()
        if (e.repeatCount == 0) {
            val held = host.takeHeld()
            held.forEach { host.key(it, true) }
            down += key
            host.key(key, true)
            held.asReversed().forEach { host.key(it, false) }
        } else {
            host.key(key, true)
        }
        return true
    }

    override fun onKeyUp(keyCode: Int, e: KeyEvent): Boolean {
        val key = Keys.of(keyCode) ?: return super.onKeyUp(keyCode, e)
        if (down.remove(key)) host.key(key, false)
        return true
    }

    override fun onWindowFocusChanged(has: Boolean) {
        super.onWindowFocusChanged(has)
        // Whatever is let go of elsewhere is never heard of here.
        if (!has) letGo()
    }

    private fun letGo() {
        gestures.cancel()
        buttons.forEach(::release)
        buttons.clear()
        down.forEach { host.key(it, false) }
        down.clear()
    }

    /** Presses a key with the ones held in the key row. */
    override fun tap(keycode: Int) {
        val held = host.takeHeld()
        held.forEach { host.key(it, true) }
        host.key(keycode, true)
        host.key(keycode, false)
        held.asReversed().forEach { host.key(it, false) }
    }

    override fun type(text: String) {
        val held = host.takeHeld()
        held.forEach { host.key(it, true) }
        // A shortcut is about the key, not the capital a keyboard may start with.
        host.type(if (held.isEmpty()) text else text.lowercase(), held.isNotEmpty())
        held.asReversed().forEach { host.key(it, false) }
    }

    override fun onCheckIsTextEditor() = true

    override fun onCreateInputConnection(info: EditorInfo): InputConnection {
        info.inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS
        // It may well be a password at the other end: nothing is learned from it.
        info.imeOptions = EditorInfo.IME_ACTION_NONE or EditorInfo.IME_FLAG_NO_FULLSCREEN or EditorInfo.IME_FLAG_NO_EXTRACT_UI or EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING
        info.initialSelStart = 0
        info.initialSelEnd = 0
        return Typing(this, this).also { typing = it }
    }

    fun keyboard(show: Boolean) {
        val ime = context.getSystemService(InputMethodManager::class.java)
        if (show) {
            requestFocus()
            ime.showSoftInput(this, 0)
        } else {
            ime.hideSoftInputFromWindow(windowToken, 0)
        }
    }
}
