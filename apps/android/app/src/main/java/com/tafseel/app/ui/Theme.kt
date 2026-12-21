package com.tafseel.app.ui

import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Color

val Background = Color(0xFF070B0A)
val Panel = Color(0xFF0E1714)
val Panel2 = Color(0xFF121F1B)
val Line = Color(0xFF20352D)
val Text = Color(0xFFE7F3ED)
val Muted = Color(0xFF8BA39A)
val Mint = Color(0xFF6EE7B7)
val MintStrong = Color(0xFF34D399)
val Blue = Color(0xFF7DD3FC)
val Violet = Color(0xFFC4B5FD)
val Amber = Color(0xFFFBBF24)
val Red = Color(0xFFF87171)

private val TafseelColors = darkColorScheme(
    primary = Mint,
    onPrimary = Color(0xFF04231A),
    secondary = Blue,
    background = Background,
    onBackground = Text,
    surface = Panel,
    onSurface = Text,
    surfaceVariant = Panel2,
    onSurfaceVariant = Muted,
    outline = Line,
    error = Red,
)

@Composable
fun TafseelTheme(content: @Composable () -> Unit) {
    MaterialTheme(colorScheme = TafseelColors, content = content)
}
