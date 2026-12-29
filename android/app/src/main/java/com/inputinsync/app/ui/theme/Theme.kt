package com.inputinsync.app.ui.theme

import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Color

/** InputInSync's warm charcoal and amber, as in `tailwind.config.js`. */
private val Colors = darkColorScheme(
    primary = Color(0xFFFFC174),
    onPrimary = Color(0xFF472A00),
    primaryContainer = Color(0xFFF59E0B),
    onPrimaryContainer = Color(0xFF2A1700),
    secondary = Color(0xFF7BD0FF),
    onSecondary = Color(0xFF00354A),
    secondaryContainer = Color(0xFF363433),
    onSecondaryContainer = Color(0xFFFFC174),
    background = Color(0xFF141312),
    onBackground = Color(0xFFE6E1DF),
    surface = Color(0xFF141312),
    onSurface = Color(0xFFE6E1DF),
    onSurfaceVariant = Color(0xFFD8C3AD),
    surfaceContainerLowest = Color(0xFF0F0E0D),
    surfaceContainerLow = Color(0xFF1C1B1A),
    surfaceContainer = Color(0xFF211F1E),
    surfaceContainerHigh = Color(0xFF2B2A28),
    surfaceContainerHighest = Color(0xFF363433),
    outline = Color(0xFFA08E7A),
    outlineVariant = Color(0xFF3B3734),
    error = Color(0xFFF87171),
    onError = Color(0xFF450A0A),
)

/** Marks a live connection. */
val Success = Color(0xFF34D399)

@Composable
fun InputInSyncTheme(content: @Composable () -> Unit) {
    MaterialTheme(colorScheme = Colors, content = content)
}
