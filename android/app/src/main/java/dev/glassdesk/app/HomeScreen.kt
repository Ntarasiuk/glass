package dev.glassdesk.app

import androidx.annotation.DrawableRes
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.launch

@Immutable
class HomeActions(
    val open: (Computer) -> Unit,
    val forget: (Computer) -> Unit,
    val openLink: suspend (String) -> Boolean,
    val refresh: suspend () -> Unit,
    val signIn: () -> Unit,
    val signInBrowser: () -> Unit,
    val signOut: () -> Unit,
    val turnOnTailscale: () -> Unit,
    val scan: () -> Unit,
)

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun HomeScreen(home: Home, snackbar: SnackbarHostState, actions: HomeActions) {
    var typing by rememberSaveable { mutableStateOf(false) }
    var refreshing by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    val empty = home.computers.isEmpty()

    Scaffold(
        topBar = {
            TopAppBar(
                title = { Text("Glass", fontWeight = FontWeight.SemiBold) },
                actions = { if (home.signedIn) AccountMenu(actions.signOut) },
            )
        },
        snackbarHost = { SnackbarHost(snackbar) },
    ) { inner ->
        PullToRefreshBox(
            isRefreshing = refreshing,
            onRefresh = {
                scope.launch {
                    refreshing = true
                    try {
                        actions.refresh()
                    } finally {
                        refreshing = false
                    }
                }
            },
            modifier = Modifier.fillMaxSize().padding(top = inner.calculateTopPadding()),
        ) {
            LazyColumn(
                modifier = Modifier.fillMaxSize(),
                contentPadding = PaddingValues(start = 16.dp, end = 16.dp, top = 4.dp, bottom = inner.calculateBottomPadding() + 24.dp),
                verticalArrangement = Arrangement.spacedBy(12.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                item(key = "tailscale") { TailscaleCard(home.tailscale, home.turningOn, actions.turnOnTailscale, Modifier.animateItem()) }
                if (!home.signedIn) {
                    item(key = "sign-in") { SignInCard(home, actions, Modifier.animateItem()) }
                }
                if (empty) {
                    item(key = "empty") { Empty(home, Modifier.animateItem()) }
                } else {
                    item(key = "computers") {
                        Text(
                            "Your computers",
                            style = MaterialTheme.typography.titleSmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            modifier = Modifier.animateItem().row().padding(start = 4.dp, top = 8.dp),
                        )
                    }
                    items(home.computers, key = { it.name + it.where + it.kept }) { c ->
                        ComputerRow(c, home.turningOn && c.needsTailscale, { actions.open(c) }, { actions.forget(c) }, Modifier.animateItem())
                    }
                }
                item(key = "add") { AddCard(actions.scan, { typing = true }, Modifier.animateItem()) }
            }
        }
    }
    if (typing) AddressDialog(actions.openLink) { typing = false }
}

/** As wide as the screen on a phone, a readable column on a tablet. */
private fun Modifier.row() = widthIn(max = 640.dp).fillMaxWidth()

@Composable
private fun Card(modifier: Modifier = Modifier, onClick: (() -> Unit)? = null, content: @Composable () -> Unit) {
    val shape = RoundedCornerShape(16.dp)
    Surface(
        color = MaterialTheme.colorScheme.surfaceContainerLow,
        shape = shape,
        modifier = modifier.row().clip(shape).then(if (onClick != null) Modifier.clickable(role = Role.Button, onClick = onClick) else Modifier),
        content = content,
    )
}

@Composable
private fun Dot(color: Color, modifier: Modifier = Modifier) = Box(modifier.size(9.dp).background(color, CircleShape))

private fun Modifier.semanticsLabel(label: String) = semantics { contentDescription = label }

@Composable
private fun Symbol(@DrawableRes icon: Int, label: String? = null, tint: Color = MaterialTheme.colorScheme.onSurfaceVariant) =
    Icon(painterResource(icon), label, Modifier.size(24.dp), tint)

@Composable
private fun Lines(title: String, detail: String, modifier: Modifier = Modifier) = Column(modifier, Arrangement.spacedBy(2.dp)) {
    Text(title, style = MaterialTheme.typography.titleMedium, maxLines = 1, overflow = TextOverflow.Ellipsis)
    Text(detail, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
}

@Composable
private fun TailscaleCard(tailscale: Tailscale, turningOn: Boolean, turnOn: () -> Unit, modifier: Modifier) {
    val (title, detail) = when (tailscale) {
        Tailscale.Checking -> "Tailscale" to "Checking…"
        is Tailscale.On -> "Tailscale is on" to (tailscale.domain ?: "Connected to your tailnet")
        Tailscale.Off -> "Tailscale is off" to "Turn it on to reach the computers on your tailnet."
        Tailscale.NotInstalled -> "Tailscale isn't installed" to "It's optional. Computers on this Wi-Fi and on your account open without it."
    }
    Card(modifier) {
        Row(Modifier.padding(16.dp), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
            Dot(
                when (tailscale) {
                    is Tailscale.On -> good
                    Tailscale.Off -> warn
                    else -> MaterialTheme.colorScheme.outline
                },
            )
            Lines(title, detail, Modifier.weight(1f))
            when {
                turningOn -> CircularProgressIndicator(Modifier.size(22.dp), strokeWidth = 2.5.dp)
                tailscale is Tailscale.Off -> Button(turnOn) { Text("Turn on") }
                tailscale is Tailscale.NotInstalled -> TextButton(turnOn) { Text("Get it") }
            }
        }
    }
}

@Composable
private fun SignInCard(home: Home, actions: HomeActions, modifier: Modifier) = Card(modifier) {
    Column(Modifier.padding(16.dp), Arrangement.spacedBy(12.dp)) {
        Lines("Your computers, from anywhere", "Sign in with a passkey to see them here. No email, no password.")
        Button(actions.signIn, Modifier.fillMaxWidth().height(48.dp)) {
            if (home.signingIn) {
                CircularProgressIndicator(Modifier.size(18.dp), color = MaterialTheme.colorScheme.onPrimary, strokeWidth = 2.dp)
                Spacer(Modifier.width(10.dp))
                Text(if (home.inBrowser) "Waiting for your browser. Open it again" else "Waiting for your passkey")
            } else {
                Icon(painterResource(R.drawable.ic_key), null, Modifier.size(20.dp))
                Spacer(Modifier.width(8.dp))
                Text("Sign in with a passkey")
            }
        }
        if (home.offerBrowser && !home.signingIn) {
            TextButton(actions.signInBrowser, Modifier.fillMaxWidth()) { Text("Use your browser, or make an account") }
        }
    }
}

@Composable
private fun Empty(home: Home, modifier: Modifier) = Row(modifier.row().padding(horizontal = 4.dp, vertical = 12.dp), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
    if (!home.looked) CircularProgressIndicator(Modifier.size(20.dp), strokeWidth = 2.dp)
    Text(
        when {
            !home.looked -> "Looking for your computers…"
            home.signedIn -> "No computers on your account yet. On your computer, open Glass and press Add this computer, or run: glass account add"
            else -> "No computers found on this Wi-Fi yet. They show up here by themselves once they run Glass (glassdesk.dev)."
        },
        style = MaterialTheme.typography.bodyMedium,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
    )
}

@Composable
private fun ComputerRow(c: Computer, waiting: Boolean, open: () -> Unit, forget: () -> Unit, modifier: Modifier) {
    val off = c.online == false
    Card(modifier, open) {
        Row(Modifier.padding(start = 16.dp, top = 14.dp, bottom = 14.dp, end = if (c.kept.isEmpty()) 16.dp else 4.dp), Arrangement.spacedBy(14.dp), Alignment.CenterVertically) {
            Box(Modifier.alpha(if (off) 0.5f else 1f)) {
                Symbol(
                    when (c.os.lowercase()) {
                        "macos" -> R.drawable.ic_laptop
                        "linux" -> R.drawable.ic_server
                        else -> R.drawable.ic_desktop
                    },
                    tint = MaterialTheme.colorScheme.onSurface,
                )
            }
            Lines(
                c.name,
                when {
                    c.needsTailscale -> "Turns Tailscale on, then connects"
                    off -> if (c.where == "Tailscale" || c.where == "Your account") "Offline · ${c.where}" else c.where
                    else -> c.where
                },
                Modifier.weight(1f).alpha(if (off) 0.6f else 1f),
            )
            if (waiting) CircularProgressIndicator(Modifier.size(20.dp), strokeWidth = 2.dp) else if (c.online == true) Dot(good, Modifier.semanticsLabel("Online"))
            if (c.kept.isNotEmpty()) {
                var menu by remember { mutableStateOf(false) }
                Box {
                    IconButton({ menu = true }) { Symbol(R.drawable.ic_more, "More for ${c.name}") }
                    DropdownMenu(menu, { menu = false }) {
                        DropdownMenuItem({ Text("Forget this computer") }, {
                            menu = false
                            forget()
                        })
                    }
                }
            }
        }
    }
}

@Composable
private fun AddCard(scan: () -> Unit, type: () -> Unit, modifier: Modifier) = Column(modifier.row().padding(top = 8.dp), Arrangement.spacedBy(8.dp)) {
    HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
    Text("Add another computer", Modifier.padding(start = 4.dp, top = 8.dp), color = MaterialTheme.colorScheme.onSurfaceVariant, style = MaterialTheme.typography.titleSmall)
    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        OutlinedButton(scan, Modifier.weight(1f).height(48.dp)) {
            Icon(painterResource(R.drawable.ic_qr), null, Modifier.size(20.dp))
            Spacer(Modifier.width(8.dp))
            Text("Scan QR code")
        }
        OutlinedButton(type, Modifier.weight(1f).height(48.dp)) {
            Icon(painterResource(R.drawable.ic_link), null, Modifier.size(20.dp))
            Spacer(Modifier.width(8.dp))
            Text("Link or address", maxLines = 1)
        }
    }
    Text(
        "The QR code is in Glass on your computer, under Links, or from: glass link",
        Modifier.padding(horizontal = 4.dp),
        style = MaterialTheme.typography.bodySmall,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
    )
}

@Composable
private fun AddressDialog(openLink: suspend (String) -> Boolean, close: () -> Unit) {
    var text by rememberSaveable { mutableStateOf("") }
    var looking by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    val focus = remember { FocusRequester() }
    val connect = {
        if (text.isNotBlank() && !looking) {
            scope.launch {
                looking = true
                openLink(text.trim())
                looking = false
                close()
            }
        }
    }
    AlertDialog(
        onDismissRequest = close,
        title = { Text("Open a computer") },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                Text("A link someone sent you, a name on your tailnet (mac-mini), or an address (192.168.1.20).")
                OutlinedTextField(
                    text, { text = it }, Modifier.fillMaxWidth().focusRequester(focus),
                    singleLine = true,
                    placeholder = { Text("mac-mini") },
                    keyboardOptions = KeyboardOptions(KeyboardCapitalization.None, autoCorrectEnabled = false, keyboardType = KeyboardType.Uri, imeAction = ImeAction.Go),
                    keyboardActions = KeyboardActions(onGo = { connect() }),
                )
                AnimatedVisibility(looking) { Text("Finding it…", style = MaterialTheme.typography.bodySmall) }
            }
        },
        confirmButton = { Button({ connect() }, enabled = text.isNotBlank() && !looking) { Text("Connect") } },
        dismissButton = { TextButton(close) { Text("Cancel") } },
    )
    LaunchedEffect(Unit) { focus.requestFocus() }
}

@Composable
private fun AccountMenu(signOut: () -> Unit) {
    var menu by remember { mutableStateOf(false) }
    Box {
        IconButton({ menu = true }) { Symbol(R.drawable.ic_more, "Account") }
        DropdownMenu(menu, { menu = false }) {
            DropdownMenuItem({ Text("Sign out of your account") }, {
                menu = false
                signOut()
            })
        }
    }
}
