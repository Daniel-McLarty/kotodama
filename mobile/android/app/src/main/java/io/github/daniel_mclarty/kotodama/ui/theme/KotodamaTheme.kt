// SPDX-License-Identifier: MPL-2.0

package io.github.daniel_mclarty.kotodama.ui.theme

import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.graphics.Color
import uniffi.kotodama_ffi.FfiThemeMode

@Immutable
data class KotodamaColors(
    val isDark: Boolean,
    val canvasBg: Color,
    val sidebarBg: Color,
    val topBarBg: Color,
    val cardSurface: Color,
    val cardMuted: Color,
    val border: Color,
    val textPrimary: Color,
    val textMuted: Color,
    val coral: Color,
    val coralHover: Color,
    val coralSoft: Color,
    val coralText: Color,
    val amber: Color,
    val amberSoft: Color,
    val sage: Color,
    val sageSoft: Color,
    val danger: Color,
    val dangerSoft: Color,
    val primaryButtonText: Color,
)

val LightKotodamaColors = KotodamaColors(
    isDark = false,
    canvasBg = Color(0xFFFBF7F0),
    sidebarBg = Color(0xFFF4EDE2),
    topBarBg = Color(0xFFF8F2E8),
    cardSurface = Color(0xFFFFFDF9),
    cardMuted = Color(0xFFF7F1E7),
    border = Color(0xFFE6DAC8),
    textPrimary = Color(0xFF2E2925),
    textMuted = Color(0xFF6E655E),
    coral = Color(0xFFE86A58),
    coralHover = Color(0xFFD65846),
    coralSoft = Color(0xFFFCEBE8),
    coralText = Color(0xFFD65846),
    amber = Color(0xFFD98F2B),
    amberSoft = Color(0xFFFEF4DF),
    sage = Color(0xFF52996E),
    sageSoft = Color(0xFFEAF5EE),
    danger = Color(0xFFC94A4A),
    dangerSoft = Color(0xFFFDECEC),
    primaryButtonText = Color(0xFFFFFDF9),
)

val DarkKotodamaColors = KotodamaColors(
    isDark = true,
    canvasBg = Color(0xFF1D1917),
    sidebarBg = Color(0xFF241F1C),
    topBarBg = Color(0xFF26211E),
    cardSurface = Color(0xFF2C2622),
    cardMuted = Color(0xFF352E29),
    border = Color(0xFF463D36),
    textPrimary = Color(0xFFF3ECE3),
    textMuted = Color(0xFFB5A99C),
    coral = Color(0xFFE66E5C),
    coralHover = Color(0xFFF08271),
    coralSoft = Color(0xFF3F2925),
    coralText = Color(0xFFF7A193),
    amber = Color(0xFFEDAD4F),
    amberSoft = Color(0xFF3A2F1F),
    sage = Color(0xFF6FC18D),
    sageSoft = Color(0xFF213428),
    danger = Color(0xFFE36B6B),
    dangerSoft = Color(0xFF3C2323),
    primaryButtonText = Color(0xFF1D1917),
)

val LocalKotodamaColors = staticCompositionLocalOf { LightKotodamaColors }

fun resolveKotodamaColors(themeMode: FfiThemeMode, systemDark: Boolean): KotodamaColors {
    val useDark = when (themeMode) {
        FfiThemeMode.SYSTEM -> systemDark
        FfiThemeMode.LIGHT -> false
        FfiThemeMode.DARK -> true
    }
    return if (useDark) DarkKotodamaColors else LightKotodamaColors
}

@Composable
fun KotodamaTheme(
    themeMode: FfiThemeMode = FfiThemeMode.SYSTEM,
    content: @Composable () -> Unit,
) {
    val tokens = resolveKotodamaColors(themeMode, isSystemInDarkTheme())
    val materialScheme = if (tokens.isDark) {
        darkColorScheme(
            primary = tokens.coral,
            onPrimary = tokens.primaryButtonText,
            primaryContainer = tokens.coralSoft,
            onPrimaryContainer = tokens.coralText,
            secondary = tokens.sage,
            onSecondary = tokens.primaryButtonText,
            secondaryContainer = tokens.sageSoft,
            onSecondaryContainer = tokens.sage,
            tertiary = tokens.amber,
            tertiaryContainer = tokens.amberSoft,
            background = tokens.canvasBg,
            onBackground = tokens.textPrimary,
            surface = tokens.cardSurface,
            onSurface = tokens.textPrimary,
            surfaceVariant = tokens.cardMuted,
            onSurfaceVariant = tokens.textMuted,
            outline = tokens.border,
            error = tokens.danger,
            errorContainer = tokens.dangerSoft,
        )
    } else {
        lightColorScheme(
            primary = tokens.coral,
            onPrimary = tokens.primaryButtonText,
            primaryContainer = tokens.coralSoft,
            onPrimaryContainer = tokens.coralText,
            secondary = tokens.sage,
            onSecondary = tokens.primaryButtonText,
            secondaryContainer = tokens.sageSoft,
            onSecondaryContainer = tokens.sage,
            tertiary = tokens.amber,
            tertiaryContainer = tokens.amberSoft,
            background = tokens.canvasBg,
            onBackground = tokens.textPrimary,
            surface = tokens.cardSurface,
            onSurface = tokens.textPrimary,
            surfaceVariant = tokens.cardMuted,
            onSurfaceVariant = tokens.textMuted,
            outline = tokens.border,
            error = tokens.danger,
            errorContainer = tokens.dangerSoft,
        )
    }

    CompositionLocalProvider(LocalKotodamaColors provides tokens) {
        MaterialTheme(
            colorScheme = materialScheme,
            content = content,
        )
    }
}
