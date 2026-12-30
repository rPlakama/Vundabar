package dev.vundabar.mobile.feature.reader.manga

import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.ChevronLeft
import androidx.compose.material.icons.rounded.ChevronRight
import androidx.compose.material.icons.rounded.Tune
import androidx.compose.material3.FilterChip
import androidx.compose.material3.FilterChipDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.SingleChoiceSegmentedButtonRowScope
import androidx.compose.material3.Slider
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusProperties
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import dev.vundabar.mobile.feature.reader.shared.ReaderFocusRefs
import dev.vundabar.mobile.feature.reader.shared.ReaderHudIconButton
import dev.vundabar.mobile.feature.reader.shared.ReaderHudPill
import dev.vundabar.mobile.feature.reader.shared.ReaderHudTokens
import dev.vundabar.mobile.feature.reader.shared.dismissReaderHudOnDown
import dev.vundabar.mobile.ui.components.focusHighlight
import dev.vundabar.mobile.ui.theme.LocalIsTelevision
import kotlinx.coroutines.delay

/**
 * Centered floating M3 pill at the bottom of the manga reader:
 * `[prev 48] [scrubber] [page x / y] [next 48] [layout 48]`.
 *
 * - 64dp tall (48dp touch targets + 8dp vertical padding), `surfaceContainerHigh`,
 *   full pill radius, restrained tonal + shadow elevation (M3 level 2).
 * - 12dp side margins, `widthIn(max = 480dp)`; at 360dp the pill is 336dp wide
 *   and the scrubber keeps ~120dp (see [MangaHudMetrics]).
 * - Paged RTL manga advances leftwards, matching the tap zones: the physical
 *   left button becomes "Next page", the right becomes "Previous page", and the
 *   scrubber is laid out RTL so progress also flows right-to-left. Webtoon has
 *   no horizontal direction, so callers pass `rtl = false` there (prev stays on
 *   the left, next on the right, scrubber LTR). The layout trigger stays at the
 *   physical trailing edge so it never jumps.
 * - In Webtoon mode the transport is announced as "Previous/Next screen"
 *   because a press scrolls one viewport (and chains volumes at the ends).
 * - Disabled transport buttons mirror the edge-chain availability; the page
 *   counter is the single place the page number is shown in the chrome.
 */
@Composable
internal fun MangaHudPill(
    currentPage: Int,
    pageCount: Int,
    rtl: Boolean,
    prevEnabled: Boolean,
    nextEnabled: Boolean,
    onPrev: () -> Unit,
    onNext: () -> Unit,
    onScrub: (Int) -> Unit,
    onOpenLayout: () -> Unit,
    scrollMode: Boolean = false,
    tvMode: Boolean = false,
    hasScrubber: Boolean = false,
    focusRefs: ReaderFocusRefs? = null,
    layoutFocusRequester: FocusRequester? = null,
    onDismissHud: (() -> Unit)? = null,
    modifier: Modifier = Modifier,
) {
    val leftIsNext = MangaHudLogic.leftButtonIsNext(rtl)
    val prevLabel = if (scrollMode) "Previous screen" else "Previous page"
    val nextLabel = if (scrollMode) "Next screen" else "Next page"
    val leftEnabled = if (leftIsNext) nextEnabled else prevEnabled
    val rightEnabled = if (leftIsNext) prevEnabled else nextEnabled
    val leftBtnFocus = remember { FocusRequester() }
    val rightBtnFocus = remember { FocusRequester() }
    val fallbackLayoutFocus = remember { FocusRequester() }
    val effectiveLayoutFocus = layoutFocusRequester ?: focusRefs?.bottomDefault ?: fallbackLayoutFocus
    val upTarget = if (hasScrubber) focusRefs?.scrubber else focusRefs?.topBack
    ReaderHudPill(
        modifier = modifier
            .widthIn(max = MangaHudMetrics.PILL_MAX_WIDTH_DP.dp)
            .fillMaxWidth(),
    ) {
        // The transport bar is physically LTR in every system locale so the
        // reading direction alone decides which side advances; the scrubber
        // below re-mirrors itself for RTL reading.
        CompositionLocalProvider(LocalLayoutDirection provides LayoutDirection.Ltr) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .then(if (tvMode && onDismissHud != null) Modifier.dismissReaderHudOnDown(onDismissHud) else Modifier)
                    .padding(
                        horizontal = MangaHudMetrics.PILL_HORIZONTAL_PADDING_DP.dp,
                        vertical = ReaderHudTokens.PillVerticalPadding,
                    ),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(ReaderHudTokens.SlotSpacing),
            ) {
                ReaderHudIconButton(
                    icon = Icons.Rounded.ChevronLeft,
                    contentDescription = if (leftIsNext) nextLabel else prevLabel,
                    enabled = leftEnabled,
                    onClick = if (leftIsNext) onNext else onPrev,
                    modifier = if (tvMode) {
                        Modifier
                            .focusRequester(leftBtnFocus)
                            .focusProperties {
                                if (upTarget != null) up = upTarget
                                down = FocusRequester.Cancel
                                left = FocusRequester.Cancel
                                right = if (rightEnabled) rightBtnFocus else effectiveLayoutFocus
                            }
                    } else {
                        Modifier
                    },
                )
                if (!tvMode && pageCount > 1) {
                    val sliderDirection = if (rtl) LayoutDirection.Rtl else LayoutDirection.Ltr
                    CompositionLocalProvider(LocalLayoutDirection provides sliderDirection) {
                        // M3 expressive Slider defaults: primary active track/thumb/
                        // stop-indicator (5.2-8.4:1 on surfaceContainerHigh) with the
                        // subtle secondaryContainer inactive track; kept unmodified.
                        Slider(
                            value = currentPage.toFloat(),
                            valueRange = 0f..(pageCount - 1).toFloat(),
                            onValueChange = { raw ->
                                onScrub(raw.toInt().coerceIn(0, pageCount - 1))
                            },
                            modifier = Modifier
                                .weight(1f)
                                .padding(horizontal = MangaHudMetrics.SLIDER_HORIZONTAL_PADDING_DP.dp)
                                .semantics { contentDescription = "Page progress" },
                        )
                    }
                } else {
                    Spacer(Modifier.weight(1f))
                }
                Text(
                    text = "${currentPage + 1} / $pageCount",
                    style = MaterialTheme.typography.labelMedium.copy(fontFeatureSettings = "tnum"),
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 1,
                    softWrap = false,
                    overflow = TextOverflow.Ellipsis,
                    textAlign = TextAlign.Center,
                    modifier = Modifier
                        .widthIn(min = MangaHudMetrics.COUNTER_MIN_WIDTH_DP.dp)
                        .clearAndSetSemantics {
                            contentDescription = "Page ${currentPage + 1} of $pageCount"
                        }
                        .padding(horizontal = MangaHudMetrics.COUNTER_HORIZONTAL_PADDING_DP.dp),
                )
                // In TV mode (dedicated scrubber pill above) or single-page works,
                // center the counter between the transport buttons.
                if (tvMode || pageCount <= 1) Spacer(Modifier.weight(1f))
                ReaderHudIconButton(
                    icon = Icons.Rounded.ChevronRight,
                    contentDescription = if (leftIsNext) prevLabel else nextLabel,
                    enabled = rightEnabled,
                    onClick = if (leftIsNext) onPrev else onNext,
                    modifier = if (tvMode) {
                        Modifier
                            .focusRequester(rightBtnFocus)
                            .focusProperties {
                                if (upTarget != null) up = upTarget
                                down = FocusRequester.Cancel
                                left = if (leftEnabled) leftBtnFocus else FocusRequester.Cancel
                                right = effectiveLayoutFocus
                            }
                    } else {
                        Modifier
                    },
                )
                ReaderHudIconButton(
                    icon = Icons.Rounded.Tune,
                    contentDescription = "Reading layout",
                    onClick = onOpenLayout,
                    modifier = if (tvMode) {
                        Modifier
                            .focusRequester(effectiveLayoutFocus)
                            .focusProperties {
                                if (upTarget != null) up = upTarget
                                down = FocusRequester.Cancel
                                left = when {
                                    rightEnabled -> rightBtnFocus
                                    leftEnabled -> leftBtnFocus
                                    else -> FocusRequester.Cancel
                                }
                                right = FocusRequester.Cancel
                            }
                    } else {
                        Modifier
                    },
                )
            }
        }
    }
}

/** Offline status notice shown above the HUD pill when pages fall back to cache/downloads. */
@Composable
internal fun MangaOfflineNotice(
    offline: Boolean,
    downloaded: Boolean,
    modifier: Modifier = Modifier,
) {
    if (!offline) return
    Surface(
        shape = RoundedCornerShape(12.dp),
        color = MaterialTheme.colorScheme.surfaceContainerHigh,
        contentColor = MaterialTheme.colorScheme.onSurface,
        modifier = modifier.semantics { liveRegion = LiveRegionMode.Polite },
    ) {
        Text(
            text = if (downloaded) {
                "Offline — reading downloaded pages"
            } else {
                "Offline — showing cached pages where available"
            },
            style = MaterialTheme.typography.labelSmall,
            modifier = Modifier.padding(horizontal = 10.dp, vertical = 6.dp),
        )
    }
}

/**
 * Contextual "Reading layout" sheet opened from the HUD. It is the single entry
 * point for mode/direction/spread/tap-zone settings (the pill itself only
 * carries transport, progress and the sheet trigger), so no control is
 * duplicated on screen. All values stay remembered across chrome hide/show and
 * mode toggles exactly like the previous inline chips.
 */
@Composable
internal fun MangaLayoutSheet(
    webtoon: Boolean,
    rtl: Boolean,
    twoPageSpread: Boolean,
    coverSingle: Boolean,
    tapScheme: MangaTapZoneScheme,
    onWebtoonChange: (Boolean) -> Unit,
    onRtlChange: (Boolean) -> Unit,
    onTwoPageSpreadChange: (Boolean) -> Unit,
    onCoverSingleChange: (Boolean) -> Unit,
    onTapSchemeChange: (MangaTapZoneScheme) -> Unit,
    onDismiss: () -> Unit,
) {
    val sheetState = rememberModalBottomSheetState()
    val tv = LocalIsTelevision.current
    val firstFocus = remember { FocusRequester() }
    LaunchedEffect(tv) {
        if (!tv) return@LaunchedEffect
        delay(200)
        runCatching { firstFocus.requestFocus() }
    }
    ModalBottomSheet(onDismissRequest = onDismiss, sheetState = sheetState) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .verticalScroll(rememberScrollState())
                .padding(horizontal = 20.dp)
                .padding(bottom = 28.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Text(
                text = "Reading layout",
                style = MaterialTheme.typography.titleLarge,
                fontWeight = FontWeight.SemiBold,
            )

            LayoutSectionLabel("Reading mode")
            SingleChoiceSegmentedButtonRow(modifier = Modifier.fillMaxWidth()) {
                LayoutSegment(
                    label = "Paged",
                    selected = !webtoon,
                    onClick = { onWebtoonChange(false) },
                    shape = SegmentedButtonDefaults.itemShape(index = 0, count = 2),
                    modifier = Modifier.focusRequester(firstFocus),
                )
                LayoutSegment(
                    label = "Webtoon",
                    selected = webtoon,
                    onClick = { onWebtoonChange(true) },
                    shape = SegmentedButtonDefaults.itemShape(index = 1, count = 2),
                )
            }

            if (!webtoon) {
                LayoutSectionLabel("Page direction")
                SingleChoiceSegmentedButtonRow(modifier = Modifier.fillMaxWidth()) {
                    LayoutSegment(
                        label = "RTL",
                        selected = rtl,
                        onClick = { onRtlChange(true) },
                        shape = SegmentedButtonDefaults.itemShape(index = 0, count = 2),
                    )
                    LayoutSegment(
                        label = "LTR",
                        selected = !rtl,
                        onClick = { onRtlChange(false) },
                        shape = SegmentedButtonDefaults.itemShape(index = 1, count = 2),
                    )
                }

                LayoutSectionLabel("Spread")
                FlowRow(
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    LayoutChip(
                        label = "Two-page spread",
                        selected = twoPageSpread,
                        onClick = { onTwoPageSpreadChange(!twoPageSpread) },
                    )
                    if (twoPageSpread) {
                        LayoutChip(
                            label = "Cover page alone",
                            selected = coverSingle,
                            onClick = { onCoverSingleChange(!coverSingle) },
                        )
                    }
                }

                LayoutSectionLabel("Tap zones")
                FlowRow(
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    MangaTapZoneScheme.entries.forEach { scheme ->
                        LayoutChip(
                            label = scheme.label,
                            selected = tapScheme == scheme,
                            onClick = { onTapSchemeChange(scheme) },
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun LayoutSectionLabel(text: String) {
    Text(
        text = text,
        style = MaterialTheme.typography.titleSmall,
        fontWeight = FontWeight.SemiBold,
    )
}

/**
 * M3 [SegmentedButton] with the shared TV focus ring (`Modifier.focusHighlight`).
 */
@Composable
private fun SingleChoiceSegmentedButtonRowScope.LayoutSegment(
    label: String,
    selected: Boolean,
    shape: Shape,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    SegmentedButton(
        selected = selected,
        onClick = onClick,
        shape = shape,
        modifier = modifier.focusHighlight(shape),
    ) { Text(label) }
}

/** M3 [FilterChip] with the shared TV focus ring for D-pad navigation. */
@Composable
private fun LayoutChip(
    label: String,
    selected: Boolean,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val shape = FilterChipDefaults.shape
    FilterChip(
        selected = selected,
        onClick = onClick,
        label = { Text(label) },
        shape = shape,
        modifier = modifier.focusHighlight(shape),
    )
}
