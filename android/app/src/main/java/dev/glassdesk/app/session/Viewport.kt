package dev.glassdesk.app.session

import kotlin.math.max
import kotlin.math.min

/** Fits the computer's screen into this one, and zooms and pans it here. All in this view's pixels. */
class Viewport {
    companion object {
        const val MAX_ZOOM = 8f
    }

    var width = 0f
        private set
    var height = 0f
        private set

    /** The picture at zoom 1: as big as fits, in the middle. */
    var left = 0f
        private set
    var top = 0f
        private set
    var pictureWidth = 0f
        private set
    var pictureHeight = 0f
        private set

    var zoom = 1f
        private set
    var x = 0f
        private set
    var y = 0f
        private set

    /** What the on-screen keyboard leaves of the height. */
    private var visible = 0f

    val ready get() = pictureWidth > 0

    fun size(width: Float, height: Float, videoWidth: Int, videoHeight: Int) {
        this.width = width
        this.height = height
        if (videoWidth <= 0 || videoHeight <= 0 || width <= 0 || height <= 0) return
        val scale = min(width / videoWidth, height / videoHeight)
        pictureWidth = videoWidth * scale
        pictureHeight = videoHeight * scale
        left = (width - pictureWidth) / 2
        top = (height - pictureHeight) / 2
        if (visible <= 0 || visible > height) visible = height
        place(zoom, x, y)
    }

    /** Makes room for the keyboard, keeping [focusY] (0..1 of the picture) in sight. */
    fun keyboard(covered: Float, focusY: Float) {
        visible = height - covered
        val at = screenY(focusY)
        val margin = visible * 0.2f
        place(zoom, x, if (covered > 0 && at > visible - margin) y - (at - visible * 0.6f) else y)
    }

    fun screenX(px: Float) = x + (left + px * pictureWidth) * zoom
    fun screenY(py: Float) = y + (top + py * pictureHeight) * zoom
    /** 0..1 of the picture, wherever on the screen. */
    fun pictureX(sx: Float) = ((sx - x) / zoom - left) / pictureWidth
    fun pictureY(sy: Float) = ((sy - y) / zoom - top) / pictureHeight

    /** Zooms so that what was under the fingers at [fromX], [fromY] is under them at [toX], [toY]. */
    fun pinch(newZoom: Float, fromX: Float, fromY: Float, toX: Float, toY: Float) {
        val z = newZoom.coerceIn(1f, MAX_ZOOM)
        place(z, toX - (fromX - x) / zoom * z, toY - (fromY - y) / zoom * z)
    }

    fun reset() = place(1f, 0f, 0f)

    /** Pans just enough to keep a point of the picture comfortably in sight. */
    fun follow(px: Float, py: Float) {
        val mx = width * 0.18f
        val my = visible * 0.18f
        val sx = screenX(px)
        val sy = screenY(py)
        place(
            zoom,
            x + max(0f, mx - sx) - max(0f, sx - (width - mx)),
            y + max(0f, my - sy) - max(0f, sy - (visible - my)),
        )
    }

    /** No panning past the picture's edges; where it's smaller than the screen, it's in the middle. */
    private fun place(zoom: Float, x: Float, y: Float) {
        this.zoom = zoom
        this.x = axis(x, left, pictureWidth, width, width, zoom)
        this.y = axis(y, top, pictureHeight, height, visible, zoom)
    }

    private fun axis(at: Float, start: Float, size: Float, whole: Float, seen: Float, zoom: Float): Float {
        val shown = size * zoom
        val centred = (whole - shown) / 2 - start * zoom
        if (shown <= seen) {
            // Up out of the keyboard's way, if it's in it.
            return min(centred, seen - shown - start * zoom)
        }
        return at.coerceIn(seen - shown - start * zoom, -start * zoom)
    }
}
