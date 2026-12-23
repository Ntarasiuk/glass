package dev.glassdesk.app.session

import android.view.KeyEvent

/** Keys as they go on the wire: macOS virtual keycodes, by where they are on the keyboard (`web/keymap.js`). */
object Keys {
    const val COMMAND = 0x37
    const val SHIFT = 0x38
    const val OPTION = 0x3A
    const val CONTROL = 0x3B
    const val ENTER = 0x24
    const val TAB = 0x30
    const val BACKSPACE = 0x33
    const val ESCAPE = 0x35
    const val DELETE = 0x75
    const val LEFT = 0x7B
    const val RIGHT = 0x7C
    const val DOWN = 0x7D
    const val UP = 0x7E
    const val V = 0x09

    private val letters = intArrayOf(
        0x00, 0x0B, 0x08, 0x02, 0x0E, 0x03, 0x05, 0x04, 0x22, 0x26, 0x28, 0x25, 0x2E,
        0x2D, 0x1F, 0x23, 0x0C, 0x0F, 0x01, 0x11, 0x20, 0x09, 0x0D, 0x07, 0x10, 0x06,
    )
    private val digits = intArrayOf(0x1D, 0x12, 0x13, 0x14, 0x15, 0x17, 0x16, 0x1A, 0x1C, 0x19)
    private val function = intArrayOf(0x7A, 0x78, 0x63, 0x76, 0x60, 0x61, 0x62, 0x64, 0x65, 0x6D, 0x67, 0x6F)
    private val numpad = intArrayOf(0x52, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5B, 0x5C)

    /** An Android key's code on the wire; null for ones that are this device's own (Back, volume). */
    fun of(key: Int): Int? = when (key) {
        in KeyEvent.KEYCODE_A..KeyEvent.KEYCODE_Z -> letters[key - KeyEvent.KEYCODE_A]
        in KeyEvent.KEYCODE_0..KeyEvent.KEYCODE_9 -> digits[key - KeyEvent.KEYCODE_0]
        in KeyEvent.KEYCODE_F1..KeyEvent.KEYCODE_F12 -> function[key - KeyEvent.KEYCODE_F1]
        in KeyEvent.KEYCODE_NUMPAD_0..KeyEvent.KEYCODE_NUMPAD_9 -> numpad[key - KeyEvent.KEYCODE_NUMPAD_0]
        KeyEvent.KEYCODE_ENTER -> ENTER
        KeyEvent.KEYCODE_NUMPAD_ENTER -> 0x4C
        KeyEvent.KEYCODE_TAB -> TAB
        KeyEvent.KEYCODE_SPACE -> 0x31
        KeyEvent.KEYCODE_DEL -> BACKSPACE
        KeyEvent.KEYCODE_FORWARD_DEL -> DELETE
        KeyEvent.KEYCODE_ESCAPE -> ESCAPE
        KeyEvent.KEYCODE_META_LEFT -> COMMAND
        KeyEvent.KEYCODE_META_RIGHT -> 0x36
        KeyEvent.KEYCODE_SHIFT_LEFT -> SHIFT
        KeyEvent.KEYCODE_SHIFT_RIGHT -> 0x3C
        KeyEvent.KEYCODE_ALT_LEFT -> OPTION
        KeyEvent.KEYCODE_ALT_RIGHT -> 0x3D
        KeyEvent.KEYCODE_CTRL_LEFT -> CONTROL
        KeyEvent.KEYCODE_CTRL_RIGHT -> 0x3E
        KeyEvent.KEYCODE_CAPS_LOCK -> 0x39
        KeyEvent.KEYCODE_DPAD_LEFT -> LEFT
        KeyEvent.KEYCODE_DPAD_RIGHT -> RIGHT
        KeyEvent.KEYCODE_DPAD_DOWN -> DOWN
        KeyEvent.KEYCODE_DPAD_UP -> UP
        KeyEvent.KEYCODE_MOVE_HOME -> 0x73
        KeyEvent.KEYCODE_MOVE_END -> 0x77
        KeyEvent.KEYCODE_PAGE_UP -> 0x74
        KeyEvent.KEYCODE_PAGE_DOWN -> 0x79
        KeyEvent.KEYCODE_INSERT -> 0x72
        KeyEvent.KEYCODE_EQUALS -> 0x18
        KeyEvent.KEYCODE_MINUS -> 0x1B
        KeyEvent.KEYCODE_LEFT_BRACKET -> 0x21
        KeyEvent.KEYCODE_RIGHT_BRACKET -> 0x1E
        KeyEvent.KEYCODE_BACKSLASH -> 0x2A
        KeyEvent.KEYCODE_SEMICOLON -> 0x29
        KeyEvent.KEYCODE_APOSTROPHE -> 0x27
        KeyEvent.KEYCODE_COMMA -> 0x2B
        KeyEvent.KEYCODE_PERIOD -> 0x2F
        KeyEvent.KEYCODE_SLASH -> 0x2C
        KeyEvent.KEYCODE_GRAVE -> 0x32
        KeyEvent.KEYCODE_NUMPAD_DOT -> 0x41
        KeyEvent.KEYCODE_NUMPAD_MULTIPLY -> 0x43
        KeyEvent.KEYCODE_NUMPAD_ADD -> 0x45
        KeyEvent.KEYCODE_NUMPAD_DIVIDE -> 0x4B
        KeyEvent.KEYCODE_NUMPAD_SUBTRACT -> 0x4E
        KeyEvent.KEYCODE_NUMPAD_EQUALS -> 0x51
        else -> null
    }
}
