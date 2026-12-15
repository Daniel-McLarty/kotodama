// SPDX-License-Identifier: MPL-2.0

package io.github.daniel_mclarty.kotodama

import androidx.compose.ui.graphics.Color
import io.github.daniel_mclarty.kotodama.ui.practice.focusedPracticeSubtitle
import io.github.daniel_mclarty.kotodama.ui.practice.focusedPracticeTitle
import io.github.daniel_mclarty.kotodama.ui.theme.DarkKotodamaColors
import io.github.daniel_mclarty.kotodama.ui.theme.LightKotodamaColors
import io.github.daniel_mclarty.kotodama.ui.theme.resolveKotodamaColors
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import uniffi.kotodama_ffi.FfiFocusedPracticeKind
import uniffi.kotodama_ffi.FfiThemeMode

class ThemeAndCopyTest {
    @Test
    fun themeTokensMatchKotodamaDesktopPalette() {
        assertEquals(Color(0xFFFBF7F0), LightKotodamaColors.canvasBg)
        assertEquals(Color(0xFFE86A58), LightKotodamaColors.coral)
        assertEquals(Color(0xFF1D1917), DarkKotodamaColors.canvasBg)
        assertEquals(Color(0xFFE66E5C), DarkKotodamaColors.coral)

        assertFalse(resolveKotodamaColors(FfiThemeMode.LIGHT, systemDark = true).isDark)
        assertTrue(resolveKotodamaColors(FfiThemeMode.DARK, systemDark = false).isDark)
        assertTrue(resolveKotodamaColors(FfiThemeMode.SYSTEM, systemDark = true).isDark)
        assertFalse(resolveKotodamaColors(FfiThemeMode.SYSTEM, systemDark = false).isDark)
    }

    @Test
    fun focusedPracticeCopyContainsZeroInternalJargon() {
        val banned = listOf("BYOR", "HVPT", "Ear-First", "FSRS", "Teaching Intro", "Perception Drill")
        FfiFocusedPracticeKind.entries.forEach { kind ->
            val combined = "${focusedPracticeTitle(kind)} ${focusedPracticeSubtitle(kind)}"
            banned.forEach { term ->
                assertFalse("Banned term '$term' found in '$combined'", combined.contains(term, ignoreCase = true))
            }
        }
    }
}
