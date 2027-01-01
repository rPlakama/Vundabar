package dev.vundabar.mobile.feature.watch.player

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.displayCutoutPadding
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.SkipNext
import androidx.compose.material3.Button
import androidx.compose.material3.Icon
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusProperties
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import dev.vundabar.mobile.R
import dev.vundabar.mobile.core.network.dto.WatchChapterDto
import dev.vundabar.mobile.core.network.dto.WatchItemCard
import dev.vundabar.mobile.core.network.dto.WatchSegmentDto
import dev.vundabar.mobile.ui.components.FocusHighlightDefaults
import dev.vundabar.mobile.ui.components.focusHighlight
import kotlinx.coroutines.delay

/** Pure JVM Up Next detection & countdown math (mirrored 1:1 with web `player_next_up.js`). */
object PlayerUpNextLogic {
    const val COUNTDOWN_SECONDS: Int = 10
    const val PRE_END_MAX_LEAD_MS: Long = 180_000L
    const val PRE_END_FALLBACK_LEAD_MS: Long = 30_000L
    const val MIN_PRE_END_RUNTIME_MS: Long = 60_000L

    fun isEndingChapterTitle(title: String?): Boolean {
        val lower = title?.trim()?.lowercase().orEmpty()
        if (lower.isEmpty()) return false
        return lower.contains("ending") ||
            lower.contains("closing") ||
            lower.contains("outro") ||
            lower.contains("end credits") ||
            lower.contains("credits") ||
            lower == "ed" ||
            lower.startsWith("ed ")
    }

    /**
     * Timestamp (ms) when the Netflix/Jellyfin-style Up Next banner should appear:
     * 1. First `outro` segment (capped to the last 180s),
     * 2. Else first ending/outro/credits chapter in the second half of the episode,
     * 3. Else fallback to 30s before the end (when runtime >= 60s).
     */
    fun triggerStartMs(
        durationMs: Long,
        segments: List<WatchSegmentDto>,
        chapters: List<WatchChapterDto>,
    ): Long? {
        if (durationMs < MIN_PRE_END_RUNTIME_MS) return null
        val maxEnd = (durationMs - 1_000L).coerceAtLeast(0L)
        val outro = segments
            .filter { it.kind.equals("outro", ignoreCase = true) && it.startMs > 0L && it.startMs < durationMs }
            .minOfOrNull { it.startMs }
        if (outro != null) {
            return maxOf(outro, durationMs - PRE_END_MAX_LEAD_MS).coerceIn(0L, maxEnd)
        }
        val endingChapter = chapters
            .filter { isEndingChapterTitle(it.title) && it.startMs > (durationMs * 0.45).toLong() && it.startMs < durationMs }
            .minOfOrNull { it.startMs }
        if (endingChapter != null) {
            return maxOf(endingChapter, durationMs - PRE_END_MAX_LEAD_MS).coerceIn(0L, maxEnd)
        }
        return (durationMs - PRE_END_FALLBACK_LEAD_MS).coerceIn(0L, maxEnd)
    }

    /** Computes banner visibility and fill progress (`0f..1f`) for the current playhead. */
    fun computePreEndProgress(
        positionMs: Long,
        durationMs: Long,
        segments: List<WatchSegmentDto>,
        chapters: List<WatchChapterDto>,
    ): Float? {
        val start = triggerStartMs(durationMs, segments, chapters) ?: return null
        if (positionMs < start || positionMs >= (durationMs - 200L).coerceAtLeast(start + 1L)) {
            return null
        }
        val window = (durationMs - start).coerceAtLeast(1_000L).toFloat()
        val elapsed = (positionMs - start).coerceAtLeast(0L).toFloat()
        return (elapsed / window).coerceIn(0f, 1f)
    }

    /** Formats `S01E02 · Title` for the Up Next card. */
    fun episodeLabel(item: WatchItemCard): String {
        val tag = item.episodeLabel
            ?: item.episodeNumber?.let { "E%02d".format(it) }
        val title = item.title.takeIf { it.isNotBlank() }
        return listOfNotNull(tag, title).joinToString(" · ")
    }
}

/** Tracks D-pad focus inside [FloatingUpNextBanner] and manages auto-focus/restore transitions. */
internal class PlayerUpNextFocusState(
    val isFocused: Boolean,
    val onFocusChanged: (Boolean) -> Unit,
)

@Composable
internal fun rememberPlayerUpNextFocusState(
    tv: Boolean,
    ended: Boolean,
    bannerVisible: Boolean,
    hasError: Boolean,
    showSettingsSheet: Boolean,
    controlsVisible: Boolean,
    controlsLocked: Boolean,
    focusRefs: PlayerFocusRefs,
    rootFocus: FocusRequester,
    onInteraction: () -> Unit,
): PlayerUpNextFocusState {
    var upNextFocused by remember { mutableStateOf(false) }
    var hadUpNextFocus by remember { mutableStateOf(false) }
    var wasUpNextVisible by remember { mutableStateOf(false) }
    val currentBannerVisible by rememberUpdatedState(bannerVisible)
    val currentControlsVisible by rememberUpdatedState(controlsVisible)
    val currentControlsLocked by rememberUpdatedState(controlsLocked)
    val currentOnInteraction by rememberUpdatedState(onInteraction)

    val onFocusChanged: (Boolean) -> Unit = remember {
        { focused ->
            upNextFocused = focused
            if (focused) {
                hadUpNextFocus = true
                currentOnInteraction()
            } else if (currentBannerVisible) {
                hadUpNextFocus = false
            }
        }
    }

    LaunchedEffect(bannerVisible) {
        if (wasUpNextVisible && !bannerVisible && (upNextFocused || hadUpNextFocus)) {
            upNextFocused = false
            hadUpNextFocus = false
            val restoreTarget = if (currentControlsVisible && !currentControlsLocked) focusRefs.centerPlay else rootFocus
            if (runCatching { restoreTarget.requestFocus() }.isFailure) {
                runCatching { rootFocus.requestFocus() }
            }
        }
        wasUpNextVisible = bannerVisible
    }

    LaunchedEffect(tv, ended, bannerVisible, hasError, showSettingsSheet) {
        if (tv && ended && bannerVisible && !hasError && !showSettingsSheet) {
            delay(120)
            if (runCatching { focusRefs.upNextStart.requestFocus() }.isFailure) {
                delay(120)
                runCatching { focusRefs.upNextStart.requestFocus() }
            }
        }
    }

    return remember(upNextFocused, onFocusChanged) {
        PlayerUpNextFocusState(isFocused = upNextFocused, onFocusChanged = onFocusChanged)
    }
}

/**
 * Floating bottom-start Jellyfin/Netflix-style Up Next banner that appears
 * automatically during ending/outro segments (or the final 30s fallback) and
 * runs a cancelable 10s auto-play countdown once the episode finishes.
 */
@Composable
fun FloatingUpNextBanner(
    nextEpisode: WatchItemCard?,
    preEndProgress: Float?,
    ended: Boolean,
    dismissed: Boolean,
    hudVisible: Boolean,
    onStartEpisode: (Long) -> Unit,
    onDismiss: () -> Unit,
    modifier: Modifier = Modifier,
    visible: Boolean = nextEpisode != null && !dismissed && (ended || preEndProgress != null),
    startFocusRequester: FocusRequester? = null,
    dismissFocusRequester: FocusRequester? = null,
    upTarget: FocusRequester? = null,
    downTarget: FocusRequester? = null,
    rightTarget: FocusRequester? = null,
    onFocusStateChanged: (Boolean) -> Unit = {},
) {
    val fallbackStartFocus = remember { FocusRequester() }
    val fallbackDismissFocus = remember { FocusRequester() }
    val resolvedStartFocus = startFocusRequester ?: fallbackStartFocus
    val resolvedDismissFocus = dismissFocusRequester ?: fallbackDismissFocus
    var countdownLeft by remember(nextEpisode?.id, ended) { mutableIntStateOf(PlayerUpNextLogic.COUNTDOWN_SECONDS) }

    DisposableEffect(visible) {
        if (!visible) {
            onFocusStateChanged(false)
        }
        onDispose {
            if (visible) {
                onFocusStateChanged(false)
            }
        }
    }

    LaunchedEffect(visible, ended, nextEpisode?.id) {
        val targetId = nextEpisode?.id ?: return@LaunchedEffect
        if (!visible || !ended) return@LaunchedEffect
        countdownLeft = PlayerUpNextLogic.COUNTDOWN_SECONDS
        while (countdownLeft > 0) {
            delay(1_000L)
            countdownLeft -= 1
        }
        onStartEpisode(targetId)
    }

    val bottomPad by animateDpAsState(
        targetValue = when {
            hudVisible && ended -> 184.dp
            hudVisible -> 128.dp
            else -> 24.dp
        },
        label = "upNextBottom",
    )

    AnimatedVisibility(
        visible = visible,
        enter = fadeIn(),
        exit = fadeOut(),
        modifier = modifier
            .displayCutoutPadding()
            .padding(start = 24.dp, end = 24.dp, bottom = bottomPad),
    ) {
        val next = nextEpisode ?: return@AnimatedVisibility
        val progress = if (ended) {
            ((PlayerUpNextLogic.COUNTDOWN_SECONDS - countdownLeft).toFloat() / PlayerUpNextLogic.COUNTDOWN_SECONDS.toFloat())
                .coerceIn(0f, 1f)
        } else {
            (preEndProgress ?: 0f).coerceIn(0f, 1f)
        }
        Surface(
            shape = RoundedCornerShape(16.dp),
            color = Color.Black.copy(alpha = 0.88f),
            contentColor = Color.White,
            tonalElevation = 4.dp,
            modifier = Modifier
                .widthIn(max = 320.dp)
                .onFocusChanged { onFocusStateChanged(it.hasFocus) },
        ) {
            Column(
                modifier = Modifier.padding(horizontal = 16.dp, vertical = 12.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                Text(
                    text = stringResource(R.string.player_up_next).uppercase(),
                    style = MaterialTheme.typography.labelSmall,
                    fontWeight = FontWeight.Bold,
                    color = Color.White.copy(alpha = 0.78f),
                )
                Text(
                    text = PlayerUpNextLogic.episodeLabel(next).ifBlank { stringResource(R.string.player_next_episode) },
                    style = MaterialTheme.typography.titleSmall,
                    fontWeight = FontWeight.SemiBold,
                    color = Color.White,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
                Text(
                    text = if (ended) {
                        stringResource(R.string.player_starts_in, countdownLeft)
                    } else {
                        stringResource(R.string.player_starts_when_ended)
                    },
                    style = MaterialTheme.typography.bodySmall,
                    color = Color.White.copy(alpha = 0.78f),
                )
                LinearProgressIndicator(
                    progress = { progress },
                    modifier = Modifier
                        .fillMaxWidth()
                        .height(4.dp)
                        .clip(RoundedCornerShape(2.dp)),
                    color = MaterialTheme.colorScheme.primary,
                    trackColor = Color.White.copy(alpha = 0.24f),
                )
                Row(
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Button(
                        onClick = { onStartEpisode(next.id) },
                        contentPadding = PaddingValues(horizontal = 14.dp, vertical = 8.dp),
                        modifier = Modifier
                            .focusRequester(resolvedStartFocus)
                            .focusProperties {
                                left = FocusRequester.Cancel
                                right = resolvedDismissFocus
                                up = if (hudVisible && upTarget != null) upTarget else FocusRequester.Cancel
                                down = if (hudVisible && downTarget != null) downTarget else FocusRequester.Cancel
                            }
                            .focusHighlight(
                                shape = FocusHighlightDefaults.ButtonShape,
                                ringColor = Color.White,
                                haloColor = Color.Black,
                            ),
                    ) {
                        Icon(Icons.Rounded.SkipNext, contentDescription = null, modifier = Modifier.size(18.dp))
                        Spacer(Modifier.width(6.dp))
                        Text(stringResource(R.string.player_start_episode))
                    }
                    TextButton(
                        onClick = onDismiss,
                        modifier = Modifier
                            .focusRequester(resolvedDismissFocus)
                            .focusProperties {
                                left = resolvedStartFocus
                                right = rightTarget ?: FocusRequester.Cancel
                                up = if (hudVisible && upTarget != null) upTarget else FocusRequester.Cancel
                                down = if (hudVisible && downTarget != null) downTarget else FocusRequester.Cancel
                            }
                            .focusHighlight(
                                shape = FocusHighlightDefaults.ButtonShape,
                                ringColor = Color.White,
                                haloColor = Color.Black,
                            ),
                    ) {
                        Text(stringResource(R.string.common_dismiss), color = Color.White)
                    }
                }
            }
        }
    }
}
