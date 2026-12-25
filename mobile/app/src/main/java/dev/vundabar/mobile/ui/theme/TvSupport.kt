package dev.vundabar.mobile.ui.theme

import android.content.res.Configuration
import android.content.pm.PackageManager
import androidx.compose.material3.Typography
import androidx.compose.runtime.Composable
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.remember
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.sp

/**
 * True on television / Leanback devices (Google TV, Android TV, or a Waydroid
 * image launched as a TV target). Provided once by [VundabarTheme] and read by
 * cards, grids and focus styling to switch from touch-first to 10-foot sizing.
 */
val LocalIsTelevision = compositionLocalOf { false }

/**
 * Pure television detection used by [rememberIsTelevision] and JVM tests:
 * either the runtime UI mode is television, or the device advertises the
 * Leanback / television system feature (Waydroid TV images may report either).
 */
fun isTelevisionMode(uiMode: Int, hasLeanbackFeature: Boolean = false): Boolean =
    hasLeanbackFeature ||
        (uiMode and Configuration.UI_MODE_TYPE_MASK) == Configuration.UI_MODE_TYPE_TELEVISION

/**
 * 10-foot viewport heuristic for TV images that do not advertise Leanback or
 * set `UI_MODE_TYPE_TELEVISION` (common for Waydroid phone images launched as
 * TV at 1920x1080 @ 320dpi → 960x540dp). Only the 16:9-ish 900–1080dp ×
 * 480–620dp window matches; phones (360–411dp wide), portrait/landscape
 * tablets (800x1280, 1280x800) and desktop windows are unaffected.
 */
fun isTelevisionViewport(widthDp: Int, heightDp: Int): Boolean =
    widthDp in 900..1080 && heightDp in 480..620

@Composable
fun rememberIsTelevision(): Boolean {
    val context = LocalContext.current
    val config = LocalConfiguration.current
    val uiMode = config.uiMode
    val widthDp = config.screenWidthDp
    val heightDp = config.screenHeightDp
    return remember(uiMode, widthDp, heightDp, context) {
        val pm = context.packageManager
        isTelevisionViewport(widthDp, heightDp) ||
            isTelevisionMode(
                uiMode = uiMode,
                hasLeanbackFeature = pm.hasSystemFeature(PackageManager.FEATURE_LEANBACK),
            )
    }
}

/**
 * 10-foot type scale for TV: body 16–18sp, labels 12–15sp, titles 17–26sp,
 * headings 32–36sp. Derived from the active (resting) typography so theme
 * switching and cover-scoped palettes keep the same font families/weights.
 */
fun tvTypography(base: Typography): Typography = base.copy(
    displaySmall = base.displaySmall.copy(fontSize = 40.sp, lineHeight = 48.sp),
    headlineLarge = base.headlineLarge.copy(fontSize = 36.sp, lineHeight = 44.sp),
    headlineMedium = base.headlineMedium.copy(fontSize = 32.sp, lineHeight = 40.sp),
    headlineSmall = base.headlineSmall.copy(fontSize = 32.sp, lineHeight = 40.sp),
    titleLarge = base.titleLarge.copy(fontSize = 26.sp, lineHeight = 32.sp),
    titleMedium = base.titleMedium.copy(fontSize = 20.sp, lineHeight = 28.sp),
    titleSmall = base.titleSmall.copy(fontSize = 17.sp, lineHeight = 24.sp),
    bodyLarge = base.bodyLarge.copy(fontSize = 18.sp, lineHeight = 28.sp),
    bodyMedium = base.bodyMedium.copy(fontSize = 16.sp, lineHeight = 24.sp),
    bodySmall = base.bodySmall.copy(fontSize = 14.sp, lineHeight = 20.sp),
    labelLarge = base.labelLarge.copy(fontSize = 15.sp, lineHeight = 20.sp),
    labelMedium = base.labelMedium.copy(fontSize = 13.sp, lineHeight = 18.sp),
    labelSmall = base.labelSmall.copy(fontSize = 12.sp, lineHeight = 16.sp),
)
