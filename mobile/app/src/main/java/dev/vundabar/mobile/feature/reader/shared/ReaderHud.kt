package dev.vundabar.mobile.feature.reader.shared

import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import dev.vundabar.mobile.ui.theme.LocalIsTelevision

/**
 * Shared floating-HUD tokens for the mobile readers (M3 floating toolbar):
 * 64dp tall full pill (`surfaceContainerHigh`, restrained level-2 tonal + shadow
 * elevation), 48dp touch targets, 12dp viewport/bottom margins and a 480dp cap.
 * Both the manga and novel readers build their bottom HUD from these values so
 * the two transports stay visually and ergonomically identical.
 */
object ReaderHudTokens {
    const val TOUCH_TARGET_DP = 48
    const val PILL_VERTICAL_PADDING_DP = 8

    /** 48dp targets + 8dp top/bottom padding = M3 floating toolbar 64dp height. */
    const val PILL_HEIGHT_DP = TOUCH_TARGET_DP + 2 * PILL_VERTICAL_PADDING_DP

    const val SCREEN_MARGIN_DP = 12
    const val BOTTOM_MARGIN_DP = 12
    const val PILL_MAX_WIDTH_DP = 480
    const val SLOT_SPACING_DP = 2

    /** M3 corner-full: a true pill at any height. */
    val PillShape: Shape = RoundedCornerShape(percent = 50)

    /** M3 elevation level 2 (3dp), restrained: tonal tint + soft shadow so the
     *  pill separates from arbitrary page art without glass/glow effects. */
    val PillElevation: Dp = 3.dp

    val TouchTarget: Dp = TOUCH_TARGET_DP.dp
    val PillMaxWidth: Dp = PILL_MAX_WIDTH_DP.dp
    val ScreenMargin: Dp = SCREEN_MARGIN_DP.dp
    val BottomMargin: Dp = BOTTOM_MARGIN_DP.dp
    val PillVerticalPadding: Dp = PILL_VERTICAL_PADDING_DP.dp
    val SlotSpacing: Dp = SLOT_SPACING_DP.dp
}

/**
 * Centered floating pill container: `surfaceContainerHigh` on `onSurface`, full
 * pill radius, restrained M3 level-2 elevation. Callers size it (e.g.
 * `widthIn(max = 480.dp).fillMaxWidth()`) and lay out the row inside.
 */
@Composable
fun ReaderHudPill(
    modifier: Modifier = Modifier,
    content: @Composable () -> Unit,
) {
    Surface(
        shape = ReaderHudTokens.PillShape,
        color = MaterialTheme.colorScheme.surfaceContainerHigh,
        contentColor = MaterialTheme.colorScheme.onSurface,
        tonalElevation = ReaderHudTokens.PillElevation,
        shadowElevation = ReaderHudTokens.PillElevation,
        modifier = modifier,
    ) {
        content()
    }
}

/**
 * 48dp HUD icon button. `enabled = false` uses the M3 disabled content alpha
 * (38% of `onSurface`); an optional [tint] overrides the default `onSurface`
 * content color for an active toggle (e.g. translated text shown). On
 * television a 2dp primary ring marks D-pad focus, matching the app's
 * `FocusableSurface` ring.
 */
@Composable
fun ReaderHudIconButton(
    icon: ImageVector,
    contentDescription: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    tint: Color? = null,
) {
    val tv = LocalIsTelevision.current
    var focused by remember { mutableStateOf(false) }
    IconButton(
        onClick = onClick,
        enabled = enabled,
        modifier = modifier
            .size(ReaderHudTokens.TouchTarget)
            .onFocusChanged { focused = it.isFocused }
            .then(if (tv && focused) Modifier.border(2.dp, MaterialTheme.colorScheme.primary, CircleShape) else Modifier),
    ) {
        Icon(
            imageVector = icon,
            contentDescription = contentDescription,
            tint = tint ?: LocalContentColor.current,
        )
    }
}

/**
 * Bottom-anchored floating HUD column: safe-area (`navigationBarsPadding()`) +
 * 12dp side/bottom margins, centered children with [spacing]. Used for the
 * manga pill (+ optional offline notice) and the novel pill.
 */
@Composable
fun ReaderHudBottomBar(
    modifier: Modifier = Modifier,
    spacing: Dp = 8.dp,
    content: @Composable ColumnScope.() -> Unit,
) {
    Column(
        modifier = modifier
            .fillMaxWidth()
            .navigationBarsPadding()
            .padding(horizontal = ReaderHudTokens.ScreenMargin)
            .padding(bottom = ReaderHudTokens.BottomMargin),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(spacing),
        content = content,
    )
}
