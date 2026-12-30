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
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusProperties
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import dev.vundabar.mobile.feature.reader.shared.ReaderFocusRefs
import dev.vundabar.mobile.feature.reader.shared.ReaderHudIconButton
import dev.vundabar.mobile.feature.reader.shared.ReaderHudPill
import dev.vundabar.mobile.feature.reader.shared.ReaderHudTokens
import dev.vundabar.mobile.feature.reader.shared.dismissReaderHudOnDown

/**
 * Centered floating pill at the bottom of the novel reader:
 * `[prev] [paged/scroll mode] [TOC] [bookmarks] [settings] [translate?] [next]`.
 *
 * - Reuses the shared manga/mobile HUD tokens: 64dp tall, 48dp touch targets,
 *   `surfaceContainerHigh`, full pill radius, M3 level-2 elevation, 12dp
 *   margins; capped at 400dp so icons do not drift far apart on tablets.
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
    tvMode: Boolean = false,
    hasScrubber: Boolean = false,
    focusRefs: ReaderFocusRefs? = null,
    tocFocusRequester: FocusRequester? = null,
    bookmarksFocusRequester: FocusRequester? = null,
    settingsFocusRequester: FocusRequester? = null,
    onDismissHud: (() -> Unit)? = null,
    modifier: Modifier = Modifier,
) {
    val prevFocus = remember { FocusRequester() }
    val modeFocus = remember { FocusRequester() }
    val fallbackTocFocus = remember { FocusRequester() }
    val fallbackBookmarksFocus = remember { FocusRequester() }
    val fallbackSettingsFocus = remember { FocusRequester() }
    val translateFocus = remember { FocusRequester() }
    val nextFocus = remember { FocusRequester() }

    val effectiveTocFocus = tocFocusRequester ?: focusRefs?.bottomDefault ?: fallbackTocFocus
    val effectiveBookmarksFocus = bookmarksFocusRequester ?: fallbackBookmarksFocus
    val effectiveSettingsFocus = settingsFocusRequester ?: fallbackSettingsFocus
    val upTarget = if (hasScrubber) focusRefs?.scrubber else focusRefs?.topBack

    fun Modifier.tvFocus(
        requester: FocusRequester,
        leftTarget: FocusRequester,
        rightTarget: FocusRequester,
    ): Modifier = if (!tvMode) {
        this
    } else {
        this
            .focusRequester(requester)
            .focusProperties {
                if (upTarget != null) up = upTarget
                down = FocusRequester.Cancel
                left = leftTarget
                right = rightTarget
            }
    }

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
                    .then(if (tvMode && onDismissHud != null) Modifier.dismissReaderHudOnDown(onDismissHud) else Modifier)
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
                    modifier = Modifier.tvFocus(
                        requester = prevFocus,
                        leftTarget = FocusRequester.Cancel,
                        rightTarget = modeFocus,
                    ),
                )
                ReaderHudIconButton(
                    icon = if (scrollMode) Icons.AutoMirrored.Rounded.MenuBook else Icons.Rounded.SwapVert,
                    contentDescription = if (scrollMode) "Switch to paged mode" else "Switch to scroll mode",
                    onClick = onToggleMode,
                    modifier = Modifier.tvFocus(
                        requester = modeFocus,
                        leftTarget = if (prevEnabled) prevFocus else FocusRequester.Cancel,
                        rightTarget = effectiveTocFocus,
                    ),
                )
                ReaderHudIconButton(
                    icon = Icons.AutoMirrored.Rounded.List,
                    contentDescription = "Table of contents",
                    onClick = onOpenToc,
                    modifier = Modifier.tvFocus(
                        requester = effectiveTocFocus,
                        leftTarget = modeFocus,
                        rightTarget = effectiveBookmarksFocus,
                    ),
                )
                ReaderHudIconButton(
                    icon = Icons.Rounded.Bookmark,
                    contentDescription = "Bookmarks",
                    onClick = onOpenBookmarks,
                    modifier = Modifier.tvFocus(
                        requester = effectiveBookmarksFocus,
                        leftTarget = effectiveTocFocus,
                        rightTarget = effectiveSettingsFocus,
                    ),
                )
                ReaderHudIconButton(
                    icon = Icons.Rounded.Tune,
                    contentDescription = "Reader settings",
                    onClick = onOpenSettings,
                    modifier = Modifier.tvFocus(
                        requester = effectiveSettingsFocus,
                        leftTarget = effectiveBookmarksFocus,
                        rightTarget = when {
                            showTranslate -> translateFocus
                            nextEnabled -> nextFocus
                            else -> FocusRequester.Cancel
                        },
                    ),
                )
                if (showTranslate) {
                    ReaderHudIconButton(
                        icon = Icons.Rounded.Translate,
                        contentDescription = if (translationActive) "Show original" else "Show translation",
                        onClick = onToggleTranslation,
                        tint = if (translationActive) MaterialTheme.colorScheme.primary else null,
                        modifier = Modifier.tvFocus(
                            requester = translateFocus,
                            leftTarget = effectiveSettingsFocus,
                            rightTarget = if (nextEnabled) nextFocus else FocusRequester.Cancel,
                        ),
                    )
                }
                ReaderHudIconButton(
                    icon = Icons.Rounded.ChevronRight,
                    contentDescription = if (scrollMode) "Next screen" else "Next page",
                    enabled = nextEnabled,
                    onClick = onNext,
                    modifier = Modifier.tvFocus(
                        requester = nextFocus,
                        leftTarget = if (showTranslate) translateFocus else effectiveSettingsFocus,
                        rightTarget = FocusRequester.Cancel,
                    ),
                )
            }
        }
    }
}
