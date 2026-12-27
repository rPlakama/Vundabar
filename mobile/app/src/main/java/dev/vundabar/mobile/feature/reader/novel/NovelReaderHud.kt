package dev.vundabar.mobile.feature.reader.novel

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.List
import androidx.compose.material.icons.automirrored.rounded.MenuBook
import androidx.compose.material.icons.rounded.Bookmark
import androidx.compose.material.icons.rounded.ChevronLeft
import androidx.compose.material.icons.rounded.ChevronRight
import androidx.compose.material.icons.rounded.SwapVert
import androidx.compose.material.icons.rounded.Translate
import androidx.compose.material.icons.rounded.Tune
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import dev.vundabar.mobile.feature.reader.shared.ReaderHudIconButton
import dev.vundabar.mobile.feature.reader.shared.ReaderHudPill
import dev.vundabar.mobile.feature.reader.shared.ReaderHudTokens

/**
 * Centered floating pill at the bottom of the novel reader:
 * `[prev] [paged/scroll mode] [TOC] [bookmarks] [translate?] [next]`.
 *
 * - Reuses the shared manga/mobile HUD tokens: 64dp tall, 48dp touch targets,
 *   `surfaceContainerHigh`, full pill radius, M3 level-2 elevation, 12dp
 *   margins; capped at 400dp so six icons do not drift far apart on tablets.
 * - The page/block counter stays in the top bar, so the same number is never
 *   shown twice on screen.
 * - `prev`/`next` step one page (paged) or one scroll step (scroll) and chain
 *   to the adjacent chapter/work through the edge handlers at a boundary; they
 *   are disabled only when neither is possible.
 * - The mode trigger shows the target mode's icon and its content description
 *   names the action ("Switch to scroll mode" / "Switch to paged mode").
 */
@Composable
internal fun NovelHudPill(
    scrollMode: Boolean,
    prevEnabled: Boolean,
    nextEnabled: Boolean,
    showTranslate: Boolean,
    translationActive: Boolean,
    onPrev: () -> Unit,
    onNext: () -> Unit,
    onToggleMode: () -> Unit,
    onOpenToc: () -> Unit,
    onOpenBookmarks: () -> Unit,
    onOpenSettings: () -> Unit,
    onToggleTranslation: () -> Unit,
    modifier: Modifier = Modifier,
) {
    ReaderHudPill(
        modifier = modifier
            .widthIn(max = NovelHudMetrics.PILL_MAX_WIDTH_DP.dp)
            .fillMaxWidth(),
    ) {
        // Physically LTR transport bar in every system locale (the novel reader
        // has no RTL mode): previous stays on the left, next on the right.
        CompositionLocalProvider(LocalLayoutDirection provides LayoutDirection.Ltr) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(
                        horizontal = NovelHudMetrics.PILL_HORIZONTAL_PADDING_DP.dp,
                        vertical = ReaderHudTokens.PillVerticalPadding,
                    ),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.SpaceEvenly,
            ) {
                ReaderHudIconButton(
                    icon = Icons.Rounded.ChevronLeft,
                    contentDescription = if (scrollMode) "Previous screen" else "Previous page",
                    enabled = prevEnabled,
                    onClick = onPrev,
                )
                ReaderHudIconButton(
                    icon = if (scrollMode) Icons.AutoMirrored.Rounded.MenuBook else Icons.Rounded.SwapVert,
                    contentDescription = if (scrollMode) "Switch to paged mode" else "Switch to scroll mode",
                    onClick = onToggleMode,
                )
                ReaderHudIconButton(
                    icon = Icons.AutoMirrored.Rounded.List,
                    contentDescription = "Table of contents",
                    onClick = onOpenToc,
                )
                ReaderHudIconButton(
                    icon = Icons.Rounded.Bookmark,
                    contentDescription = "Bookmarks",
                    onClick = onOpenBookmarks,
                )
                ReaderHudIconButton(
                    icon = Icons.Rounded.Tune,
                    contentDescription = "Reader settings",
                    onClick = onOpenSettings,
                )
                if (showTranslate) {
                    ReaderHudIconButton(
                        icon = Icons.Rounded.Translate,
                        contentDescription = if (translationActive) "Show original" else "Show translation",
                        onClick = onToggleTranslation,
                        tint = if (translationActive) MaterialTheme.colorScheme.primary else null,
                    )
                }
                ReaderHudIconButton(
                    icon = Icons.Rounded.ChevronRight,
                    contentDescription = if (scrollMode) "Next screen" else "Next page",
                    enabled = nextEnabled,
                    onClick = onNext,
                )
            }
        }
    }
}
