package com.palveni.node.ui.theme

import androidx.compose.foundation.background
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import com.palveni.node.data.ThemeMode

@Immutable
data class PalveniPalette(
    val isDark: Boolean,
    val bg: Color,
    val panel: Color,
    val panelRaised: Color,
    val border: Color,
    val borderStrong: Color,
    val text: Color,
    val muted: Color,
    val faint: Color,
    val accent: Color,
    val amber: Color,
    val orchid: Color,
    val peri: Color,
    val good: Color,
    val warn: Color,
    val bad: Color,
    val info: Color,
    val glowPrimary: Color,
    val glowSecondary: Color
) {
    val brandBrush: Brush
        get() = Brush.horizontalGradient(listOf(amber, accent, orchid, peri))
}

val DarkPalveniPalette = PalveniPalette(
    isDark = true,
    bg = Color(0xFF0C0C10),
    panel = Color(0xFF15151C),
    panelRaised = Color(0xFF1C1C26),
    border = Color(0x14FFFFFF),
    borderStrong = Color(0x26FFFFFF),
    text = Color(0xFFECEBE8),
    muted = Color(0xFF9C99A6),
    faint = Color(0xFF6A6876),
    accent = Color(0xFFD97757),
    amber = Color(0xFFF0A35E),
    orchid = Color(0xFFB06AB3),
    peri = Color(0xFF7B8CDE),
    good = Color(0xFF6FCF97),
    warn = Color(0xFFF2C45C),
    bad = Color(0xFFEF6F6C),
    info = Color(0xFF7BA0E8),
    glowPrimary = Color(0x29D97757),
    glowSecondary = Color(0x1F7B8CDE)
)

val LightPalveniPalette = PalveniPalette(
    isDark = false,
    bg = Color(0xFFF6F4F1),
    panel = Color(0xFFFFFFFF),
    panelRaised = Color(0xFFF3F0EB),
    border = Color(0x14000000),
    borderStrong = Color(0x26000000),
    text = Color(0xFF1D1B22),
    muted = Color(0xFF6B6875),
    faint = Color(0xFF9A97A3),
    accent = Color(0xFFD97757),
    amber = Color(0xFFE08D42),
    orchid = Color(0xFF9F5BA2),
    peri = Color(0xFF6476CA),
    good = Color(0xFF2D9C5E),
    warn = Color(0xFFC58B16),
    bad = Color(0xFFD64C49),
    info = Color(0xFF4773CC),
    glowPrimary = Color(0x22D97757),
    glowSecondary = Color(0x1C7B8CDE)
)

val LocalPalveniPalette = staticCompositionLocalOf { DarkPalveniPalette }

@Composable
fun PalveniTheme(
    themeMode: ThemeMode,
    content: @Composable () -> Unit
) {
    val dark = when (themeMode) {
        ThemeMode.DARK -> true
        ThemeMode.LIGHT -> false
        ThemeMode.SYSTEM -> isSystemInDarkTheme()
    }
    val palette = if (dark) DarkPalveniPalette else LightPalveniPalette
    val colorScheme = if (dark) {
        darkColorScheme(
            primary = palette.accent,
            onPrimary = Color(0xFF1A1410),
            secondary = palette.peri,
            tertiary = palette.amber,
            background = palette.bg,
            onBackground = palette.text,
            surface = palette.panel,
            onSurface = palette.text,
            surfaceVariant = palette.panelRaised,
            onSurfaceVariant = palette.muted,
            outline = palette.borderStrong,
            error = palette.bad
        )
    } else {
        lightColorScheme(
            primary = palette.accent,
            onPrimary = Color.White,
            secondary = palette.peri,
            tertiary = palette.amber,
            background = palette.bg,
            onBackground = palette.text,
            surface = palette.panel,
            onSurface = palette.text,
            surfaceVariant = palette.panelRaised,
            onSurfaceVariant = palette.muted,
            outline = palette.borderStrong,
            error = palette.bad
        )
    }

    CompositionLocalProvider(LocalPalveniPalette provides palette) {
        MaterialTheme(
            colorScheme = colorScheme,
            content = content
        )
    }
}

@Composable
fun PalveniAmbientBackground(
    modifier: Modifier = Modifier,
    content: @Composable BoxScope.() -> Unit
) {
    val palette = LocalPalveniPalette.current
    Box(
        modifier = modifier
            .fillMaxSize()
            .background(palette.bg)
            .drawBehind {
                drawCircle(
                    brush = Brush.radialGradient(
                        colors = listOf(palette.glowPrimary, Color.Transparent),
                        center = Offset(size.width * 0.1f, size.height * 0.04f),
                        radius = size.maxDimension * 0.65f
                    ),
                    radius = size.maxDimension * 0.65f,
                    center = Offset(size.width * 0.1f, size.height * 0.04f)
                )
                drawCircle(
                    brush = Brush.radialGradient(
                        colors = listOf(palette.glowSecondary, Color.Transparent),
                        center = Offset(size.width * 0.92f, size.height * 0.88f),
                        radius = size.maxDimension * 0.58f
                    ),
                    radius = size.maxDimension * 0.58f,
                    center = Offset(size.width * 0.92f, size.height * 0.88f)
                )
            },
        content = content
    )
}
