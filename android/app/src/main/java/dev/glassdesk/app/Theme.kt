package dev.glassdesk.app

import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Color

// The website's two lights (site/public/style.css): the green at the edge of a sheet of glass.
private val Day = lightColorScheme(
    primary = Color(0xFF0B6B57),
    onPrimary = Color.White,
    primaryContainer = Color(0xFFD9EBE4),
    onPrimaryContainer = Color(0xFF0A211D),
    secondaryContainer = Color(0xFFD9EBE4),
    onSecondaryContainer = Color(0xFF0A211D),
    background = Color(0xFFEEF3F1),
    onBackground = Color(0xFF0A211D),
    surface = Color(0xFFEEF3F1),
    onSurface = Color(0xFF0A211D),
    onSurfaceVariant = Color(0xFF3F5B55),
    surfaceContainerLowest = Color.White,
    surfaceContainerLow = Color(0xFFF9FBFA),
    surfaceContainer = Color(0xFFF9FBFA),
    surfaceContainerHigh = Color(0xFFF9FBFA),
    surfaceContainerHighest = Color(0xFFE6EEEB),
    outline = Color(0xFF536D67),
    outlineVariant = Color(0x240A2C26),
    error = Color(0xFFB3261E),
)
private val Night = darkColorScheme(
    primary = Color(0xFF84DFC2),
    onPrimary = Color(0xFF05201A),
    primaryContainer = Color(0xFF12332B),
    onPrimaryContainer = Color(0xFFEBF5F1),
    secondaryContainer = Color(0xFF12332B),
    onSecondaryContainer = Color(0xFFEBF5F1),
    background = Color(0xFF071412),
    onBackground = Color(0xFFEBF5F1),
    surface = Color(0xFF071412),
    onSurface = Color(0xFFEBF5F1),
    onSurfaceVariant = Color(0xFFA7BEB7),
    surfaceContainerLowest = Color(0xFF040D0B),
    surfaceContainerLow = Color(0xFF0D1F1C),
    surfaceContainer = Color(0xFF0D1F1C),
    surfaceContainerHigh = Color(0xFF142A26),
    surfaceContainerHighest = Color(0xFF142A26),
    outline = Color(0xFF869F98),
    outlineVariant = Color(0x21DCF4ED),
    error = Color(0xFFFF8D82),
)

/** On, answering. */
val good: Color @Composable get() = if (isSystemInDarkTheme()) Color(0xFF74DC9F) else Color(0xFF0F7A4C)
val warn: Color @Composable get() = if (isSystemInDarkTheme()) Color(0xFFF0B866) else Color(0xFF96590A)

@Composable
fun GlassTheme(dark: Boolean = isSystemInDarkTheme(), content: @Composable () -> Unit) {
    MaterialTheme(colorScheme = if (dark) Night else Day, content = content)
}
