package dev.glassdesk.app.session

import android.text.Editable
import android.text.Selection
import android.view.KeyEvent
import android.view.View
import android.view.inputmethod.BaseInputConnection

/** What turns [old] into [new] at the end of what's typed: how many backspaces, then what text. */
fun edits(old: CharSequence, new: CharSequence): Pair<Int, String> {
    var same = 0
    while (same < old.length && same < new.length && old[same] == new[same]) same++
    // Not through the middle of an emoji.
    if (same > 0 && Character.isHighSurrogate(old[same - 1])) same--
    return Character.codePointCount(old, same, old.length) to new.substring(same)
}

/**
 * The on-screen keyboard's side of it. Keyboards write in a text of their own, going back to
 * change words (swiping, composing, voice); whatever they change is made to happen at the
 * other end with backspaces and typing.
 */
class Typing(view: View, private val out: Out) : BaseInputConnection(view, true) {
    interface Out {
        fun type(text: String)
        fun tap(keycode: Int)
    }

    private val text: Editable = Editable.Factory.getInstance().newEditable("").also { Selection.setSelection(it, 0) }
    private var sent = ""
    private var batch = 0

    override fun getEditable(): Editable = text

    private fun send() {
        if (batch > 0 || text.contentEquals(sent)) return
        val (back, more) = edits(sent, text)
        repeat(back) { out.tap(Keys.BACKSPACE) }
        if (more.isNotEmpty()) out.type(more)
        sent = text.toString()
        // A line is done with once it's entered, and nobody goes back a whole page.
        if ('\n' in more || (sent.length > 2000 && getComposingSpanStart(text) < 0)) forget()
    }

    /** Whatever is typed next has nothing to do with what was: the focus may be elsewhere. */
    fun forget() {
        text.clear()
        sent = ""
    }

    override fun beginBatchEdit(): Boolean {
        batch++
        return true
    }

    override fun endBatchEdit(): Boolean {
        if (batch > 0) batch--
        send()
        return batch > 0
    }

    override fun commitText(t: CharSequence, cursor: Int) = super.commitText(t, cursor).also { send() }
    override fun setComposingText(t: CharSequence, cursor: Int) = super.setComposingText(t, cursor).also { send() }

    override fun deleteSurroundingText(before: Int, after: Int): Boolean {
        // Past what was typed here there's still text at the other end.
        val beyond = before - text.length
        super.deleteSurroundingText(before, after)
        send()
        repeat(beyond.coerceIn(0, 100)) { out.tap(Keys.BACKSPACE) }
        return true
    }

    override fun deleteSurroundingTextInCodePoints(before: Int, after: Int) = deleteSurroundingText(before, after)

    override fun performEditorAction(action: Int): Boolean {
        out.tap(Keys.ENTER)
        forget()
        return true
    }

    override fun sendKeyEvent(e: KeyEvent): Boolean {
        if (e.action != KeyEvent.ACTION_DOWN) return true
        val char = e.unicodeChar
        when {
            e.keyCode == KeyEvent.KEYCODE_DEL -> deleteSurroundingText(1, 0)
            char >= ' '.code -> commitText(String(Character.toChars(char)), 1)
            else -> Keys.of(e.keyCode)?.let {
                out.tap(it)
                forget()
            }
        }
        return true
    }
}
