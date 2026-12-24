package dev.glassdesk.app.session

import androidx.annotation.DrawableRes
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.waitForUpOrCancellation
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.displayCutout
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.input.rememberTextFieldState
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedSecureTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import dev.glassdesk.app.R
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/** The height of the row of keys above the keyboard. */
const val KEY_ROW_DP = 48

data class Display(val id: String, val name: String, val size: String)

/** What the session's screen shows; [SessionActivity] keeps it up to date. */
class SessionScreenState {
    var name by mutableStateOf("")
    var status by mutableStateOf("connecting")
    var message by mutableStateOf("")
    var needsToken by mutableStateOf(false)
    /** The passkey didn't do here: the browser may have another. */
    var offerBrowser by mutableStateOf(false)
    /** There's a picture to see, even if it's the last one there was. */
    var picture by mutableStateOf(false)
    var mac by mutableStateOf(false)
    var windows by mutableStateOf(false)
    var canInput by mutableStateOf(true)
    var latency by mutableIntStateOf(0)
    var fps by mutableIntStateOf(0)
    var displays by mutableStateOf(emptyList<Display>())
    var display by mutableStateOf("")
    var trackpad by mutableStateOf(true)
    var sound by mutableStateOf(true)
    /** Kept sideways. */
    var landscape by mutableStateOf(false)
    var canTurn by mutableStateOf(false)
    /** The on-screen keyboard is up. */
    var keyboard by mutableStateOf(false)
    /** Modifier keys held for the next key or click. */
    var held by mutableStateOf(emptyList<Int>())
    var explain by mutableStateOf(false)
    var say by mutableStateOf<String?>(null)

    fun begin() {
        status = "connecting"
        message = ""
        needsToken = false
        offerBrowser = false
        picture = false
        held = emptyList()
    }
}

@Immutable
class SessionActions(
    val keyboard: (Boolean) -> Unit,
    val tap: (Int) -> Unit,
    val trackpad: (Boolean) -> Unit,
    val landscape: (Boolean) -> Unit,
    val sound: (Boolean) -> Unit,
    val display: (String) -> Unit,
    val paste: () -> Unit,
    val explained: () -> Unit,
    val retry: () -> Unit,
    val token: (String) -> Unit,
    val leave: () -> Unit,
)

@Composable
fun SessionScreen(s: SessionScreenState, view: SessionView, actions: SessionActions) {
    BoxWithConstraints(Modifier.fillMaxSize().background(Color.Black)) {
        val wide = maxWidth > maxHeight
        AndroidView({ view }, Modifier.fillMaxSize())
        val live = s.status == "live"
        when {
            s.needsToken -> TokenDialog(s, actions)
            s.status == "refused" -> Panel(s.name, s.message.ifEmpty { "It didn't let this device in." }) {
                TextButton(actions.leave) { Text("Back") }
                Button(actions.retry) { Text("Try again") }
            }
            !live || !s.picture -> Connecting(s, actions.leave)
        }
        if (live && s.picture) {
            if (s.explain) {
                Panel("How it works", explanation(s.trackpad)) { Button(actions.explained) { Text("Got it") } }
            } else if (!s.keyboard) {
                Controls(s, actions, wide, Modifier.align(if (wide) Alignment.CenterEnd else Alignment.BottomCenter))
            }
            if (s.keyboard && s.canInput) KeyRow(s, actions, Modifier.align(Alignment.BottomCenter).imePadding())
        }
        // Kept while it fades out.
        var last by remember { mutableStateOf("") }
        s.say?.let { last = it }
        AnimatedVisibility(s.say != null, Modifier.align(Alignment.TopCenter), enter = fadeIn(), exit = fadeOut()) {
            Glass(Modifier.windowInsetsPadding(WindowInsets.displayCutout).padding(16.dp)) {
                Text(last, Modifier.padding(horizontal = 16.dp, vertical = 10.dp), textAlign = TextAlign.Center)
            }
        }
    }
}

private fun explanation(trackpad: Boolean) = if (trackpad) {
    "Slide a finger to move the pointer, tap to click.\nTap with two fingers to right-click.\nSlide two fingers to scroll, pinch to zoom.\nTap, then hold and slide, to drag."
} else {
    "Tap to click, hold to right-click, slide to drag.\nSlide two fingers to scroll, pinch to zoom, three fingers to move the zoomed view."
}

@Composable
private fun Glass(modifier: Modifier = Modifier, content: @Composable () -> Unit) =
    Surface(modifier, RoundedCornerShape(24.dp), color = MaterialTheme.colorScheme.surfaceContainer.copy(alpha = 0.92f), contentColor = MaterialTheme.colorScheme.onSurface, content = content)

@Composable
private fun Panel(title: String, text: String, buttons: @Composable () -> Unit) = Box(Modifier.fillMaxSize().background(Color.Black.copy(alpha = 0.5f)).pointerInput(Unit) { awaitEachGesture { awaitFirstDown().consume() } }.imePadding().padding(24.dp), Alignment.Center) {
    Glass(Modifier.widthIn(max = 420.dp)) {
        Column(Modifier.padding(24.dp), Arrangement.spacedBy(12.dp)) {
            Text(title, style = MaterialTheme.typography.titleLarge)
            Text(text, color = MaterialTheme.colorScheme.onSurfaceVariant)
            Row(Modifier.fillMaxWidth(), Arrangement.spacedBy(8.dp, Alignment.End)) { buttons() }
        }
    }
}

@Composable
private fun Connecting(s: SessionScreenState, leave: () -> Unit) = Box(Modifier.fillMaxSize().background(Color.Black.copy(alpha = if (s.picture) 0.6f else 0f)).padding(24.dp), Alignment.Center) {
    Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(16.dp)) {
        CircularProgressIndicator()
        Text(s.name, color = MaterialTheme.colorScheme.onSurface, style = MaterialTheme.typography.titleLarge, textAlign = TextAlign.Center)
        Text(
            s.message.ifEmpty { if (s.status == "live") "Waiting for its picture…" else "Connecting…" },
            Modifier.widthIn(max = 420.dp),
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            textAlign = TextAlign.Center,
        )
        TextButton(leave) { Text("Cancel") }
    }
}

@Composable
private fun TokenDialog(s: SessionScreenState, actions: SessionActions) {
    val token = rememberTextFieldState()
    val go = { if (token.text.isNotBlank()) actions.token(token.text.trim().toString()) }
    AlertDialog(
        onDismissRequest = actions.leave,
        title = { Text(s.name) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                Text(s.message.ifEmpty { "This computer asks for its access token." })
                OutlinedSecureTextField(
                    token, Modifier.fillMaxWidth(), label = { Text("Access token") },
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password, imeAction = ImeAction.Go),
                    onKeyboardAction = { go() },
                )
                Text("To see it, run on that computer: glass token", style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
        },
        confirmButton = { Button({ go() }, enabled = token.text.isNotBlank()) { Text("Connect") } },
        dismissButton = {
            if (s.offerBrowser) TextButton(actions.retry) { Text("Use your browser") }
            TextButton(actions.leave) { Text("Cancel") }
        },
    )
}

/** Under the picture on a phone held upright; at its side, folded away, on one held sideways. */
@Composable
private fun Controls(s: SessionScreenState, actions: SessionActions, wide: Boolean, modifier: Modifier) {
    var open by rememberSaveable(wide) { mutableStateOf(!wide) }
    Box(modifier.windowInsetsPadding(WindowInsets.displayCutout).padding(12.dp)) {
        Glass {
            if (!open) {
                Control(R.drawable.ic_more, "Show the controls") { open = true }
            } else {
                // Each as big as a finger, or less where a small phone hasn't room for them all.
                val controls: @Composable (Modifier) -> Unit = { slot ->
                    if (s.canInput) {
                        Control(R.drawable.ic_keyboard, "Keyboard", slot) { actions.keyboard(true) }
                        Control(if (s.trackpad) R.drawable.ic_trackpad else R.drawable.ic_touch, if (s.trackpad) "Touch the screen directly" else "Use it as a trackpad", slot) { actions.trackpad(!s.trackpad) }
                        Control(R.drawable.ic_paste, "Paste what you copied here", slot) { actions.paste() }
                    }
                    if (s.displays.size > 1) Displays(s, actions, slot)
                    if (s.canTurn) {
                        Control(R.drawable.ic_landscape, if (s.landscape) "Turn with the phone" else "Keep it sideways", slot, if (s.landscape) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurface) {
                            actions.landscape(!s.landscape)
                        }
                    }
                    Control(if (s.sound) R.drawable.ic_sound else R.drawable.ic_mute, if (s.sound) "Sound off" else "Sound on", slot) { actions.sound(!s.sound) }
                    Control(R.drawable.ic_more, "Hide the controls", slot) { open = false }
                    Control(R.drawable.ic_close, "Disconnect", slot, MaterialTheme.colorScheme.error) { actions.leave() }
                }
                if (wide) {
                    Column(Modifier.padding(4.dp), horizontalAlignment = Alignment.CenterHorizontally) { controls(Modifier.weight(1f, fill = false)) }
                } else {
                    Column(horizontalAlignment = Alignment.CenterHorizontally) {
                        Text(
                            if (s.latency > 0) "${s.name} · ${s.latency} ms" else s.name,
                            Modifier.padding(top = 8.dp, start = 16.dp, end = 16.dp),
                            style = MaterialTheme.typography.labelMedium,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                        Row(Modifier.padding(4.dp)) { controls(Modifier.weight(1f, fill = false)) }
                    }
                }
            }
        }
    }
}

@Composable
private fun Control(@DrawableRes icon: Int, label: String, modifier: Modifier = Modifier, tint: Color = MaterialTheme.colorScheme.onSurface, act: () -> Unit) =
    Box(modifier.size(48.dp).clip(CircleShape).clickable(role = Role.Button, onClick = act), Alignment.Center) {
        Icon(painterResource(icon), label, Modifier.size(24.dp), tint)
    }

@Composable
private fun Displays(s: SessionScreenState, actions: SessionActions, modifier: Modifier) {
    var menu by remember { mutableStateOf(false) }
    Box(modifier) {
        Control(R.drawable.ic_displays, "Displays") { menu = true }
        DropdownMenu(menu, { menu = false }) {
            for (d in s.displays) {
                DropdownMenuItem(
                    text = {
                        Column {
                            Text(d.name, color = if (d.id == s.display) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurface)
                            Text(d.size, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                        }
                    },
                    onClick = {
                        menu = false
                        actions.display(d.id)
                    },
                )
            }
        }
    }
}

/** The keys phones' keyboards don't have, on top of it. */
@Composable
private fun KeyRow(s: SessionScreenState, actions: SessionActions, modifier: Modifier) =
    Surface(modifier.fillMaxWidth().height(KEY_ROW_DP.dp), color = MaterialTheme.colorScheme.surfaceContainer) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Row(Modifier.weight(1f).horizontalScroll(rememberScrollState()).padding(horizontal = 6.dp), Arrangement.spacedBy(4.dp)) {
                Key("esc", "Escape") { actions.tap(Keys.ESCAPE) }
                Key("tab", "Tab") { actions.tap(Keys.TAB) }
                HeldKey(s, Keys.CONTROL, if (s.mac) "⌃" else "ctrl", "Control")
                HeldKey(s, Keys.OPTION, if (s.mac) "⌥" else "alt", if (s.mac) "Option" else "Alt")
                HeldKey(s, Keys.COMMAND, if (s.mac) "⌘" else if (s.windows) "⊞" else "super", if (s.mac) "Command" else if (s.windows) "Windows key" else "Super")
                HeldKey(s, Keys.SHIFT, "⇧", "Shift")
                Key("←", "Left", repeats = true) { actions.tap(Keys.LEFT) }
                Key("↑", "Up", repeats = true) { actions.tap(Keys.UP) }
                Key("↓", "Down", repeats = true) { actions.tap(Keys.DOWN) }
                Key("→", "Right", repeats = true) { actions.tap(Keys.RIGHT) }
                Key("del", "Delete forward", repeats = true) { actions.tap(Keys.DELETE) }
            }
            Control(R.drawable.ic_close, "Hide the keyboard") { actions.keyboard(false) }
        }
    }

/** Held for the next key or click; tapped again, let go. */
@Composable
private fun HeldKey(s: SessionScreenState, key: Int, text: String, label: String) {
    val on = key in s.held
    Key(text, if (on) "$label, held" else label, on = on) { s.held = if (on) s.held - key else s.held + key }
}

@Composable
private fun Key(text: String, label: String, repeats: Boolean = false, on: Boolean = false, act: () -> Unit) {
    var pressed by remember { mutableStateOf(false) }
    val now by rememberUpdatedState(act)
    Box(
        Modifier
            .height(36.dp)
            .widthIn(min = 40.dp)
            .background(
                when {
                    on -> MaterialTheme.colorScheme.primary
                    pressed -> MaterialTheme.colorScheme.outlineVariant
                    else -> MaterialTheme.colorScheme.surfaceContainerHighest
                },
                CircleShape,
            )
            .semantics(mergeDescendants = true) {
                contentDescription = label
                onClick { now(); true }
            }
            .pointerInput(repeats) {
                coroutineScope {
                    awaitEachGesture {
                        awaitFirstDown()
                        pressed = true
                        // Held down, the ones that move or delete go on doing it.
                        var repeated = false
                        val again = if (repeats) {
                            launch {
                                delay(400)
                                while (true) {
                                    repeated = true
                                    now()
                                    delay(60)
                                }
                            }
                        } else {
                            null
                        }
                        // Null when it became a scroll of the row.
                        val up = waitForUpOrCancellation()
                        again?.cancel()
                        pressed = false
                        if (up != null && !repeated) now()
                    }
                }
            }
            .padding(horizontal = 10.dp),
        Alignment.Center,
    ) {
        Text(text, style = MaterialTheme.typography.labelLarge, color = if (on) MaterialTheme.colorScheme.onPrimary else MaterialTheme.colorScheme.onSurface)
    }
}
