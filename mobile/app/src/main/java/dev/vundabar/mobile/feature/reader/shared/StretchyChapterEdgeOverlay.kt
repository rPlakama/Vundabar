package dev.vundabar.mobile.feature.reader.shared

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.ArrowBack
import androidx.compose.material.icons.automirrored.rounded.ArrowForward
import androidx.compose.material.icons.rounded.ArrowDownward
import androidx.compose.material.icons.rounded.ArrowUpward
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp

/** Labels shown inside the stretchy edge-pull pill. */
data class EdgePullLabels(
    val previous: String = "Previous chapter",
    val next: String = "Next chapter",
    /** Shown when pulling at a work boundary with no adjacent chapter/work. */
    val previousBoundary: String = "Start of work",
    val nextBoundary: String = "End of work",
)

/**
 * Shared Material 3 Expressive stretchy chapter-edge overlay.
 *
 * Painted above both the manga and novel readers from the shared
 * [ChapterEdgePullController]:
 * - solid M3 tonal roles (no blur/glow): `surfaceContainerHigh` while
 *   charging, `primaryContainer` when armed, muted `surfaceContainer` on a
 *   dead-end boundary;
 * - a compact pill stretches along the pull axis using `MotionScheme.expressive()`
 *   spatial springs, revealing the chapter label past 48% progress;
 * - one crisp haptic tick when the pull arms and one on commit;
 * - reduced-motion mode drops translation/stretch and relies on a quick
 *   in-place fade so the state change stays legible without spring motion.
 */
@Composable
fun StretchyChapterEdgeOverlay(
    controller: ChapterEdgePullController,
    labels: EdgePullLabels = EdgePullLabels(),
    modifier: Modifier = Modifier,
) {
    val snapshot = controller.snapshot
    if (snapshot.phase == PullPhase.IDLE && !snapshot.isSettling) return

    val haptic = LocalHapticFeedback.current
    val fastSpatial = MaterialTheme.motionScheme.fastSpatialSpec<Float>()
    val fastEffects = MaterialTheme.motionScheme.fastEffectsSpec<Float>()
    val reducedMotion = snapshot.reducedMotion

    val edge = snapshot.edge ?: return
    val target = snapshot.target ?: return
    val muted = snapshot.muted
    val label = when {
        muted && target == PullTarget.PREVIOUS -> labels.previousBoundary
        muted && target == PullTarget.NEXT -> labels.nextBoundary
        target == PullTarget.PREVIOUS -> labels.previous
        else -> labels.next
    }

    LaunchedEffect(snapshot.armedTickCount) {
        if (snapshot.armedTickCount > 0 && snapshot.phase == PullPhase.ARMED) {
            haptic.performHapticFeedback(HapticFeedbackType.LongPress)
        }
    }
    LaunchedEffect(snapshot.commitTickCount) {
        if (snapshot.commitTickCount > 0 && snapshot.phase == PullPhase.COMMITTING) {
            haptic.performHapticFeedback(HapticFeedbackType.LongPress)
        }
    }
    // Settle back to IDLE once the exit animation has played.
    LaunchedEffect(snapshot.phase) {
        if (snapshot.phase == PullPhase.COMMITTING || snapshot.phase == PullPhase.CANCELLING) {
            kotlinx.coroutines.delay(if (reducedMotion) 90L else 260L)
            controller.finishSettle()
        }
    }

    val outward = when (snapshot.phase) {
        PullPhase.COMMITTING -> snapshot.offsetPx + 56f
        PullPhase.CANCELLING -> 0f
        else -> snapshot.offsetPx
    }
    val animatedOffset by animateFloatAsState(
        targetValue = if (reducedMotion) 0f else outward,
        animationSpec = if (snapshot.isSettling || snapshot.phase == PullPhase.IDLE) {
            fastSpatial
        } else {
            tween(durationMillis = 0)
        },
        label = "chapterEdgeOffset",
    )
    val alpha by animateFloatAsState(
        targetValue = when (snapshot.phase) {
            PullPhase.IDLE -> 0f
            PullPhase.CANCELLING -> 0f
            PullPhase.COMMITTING -> if (reducedMotion) 0f else 1f
            else -> if (reducedMotion) {
                (snapshot.progress / 0.35f).coerceIn(0f, 1f)
            } else {
                snapshot.visualProgress
            }
        },
        animationSpec = if (snapshot.isSettling) fastEffects else tween(durationMillis = 0),
        label = "chapterEdgeAlpha",
    )
    val armedScale by animateFloatAsState(
        targetValue = if (snapshot.isArmed) 1f + 0.04f * snapshot.labelProgress else 1f,
        animationSpec = fastSpatial,
        label = "chapterEdgeArmedScale",
    )
    val stretch = if (reducedMotion) 1f else snapshot.stretchFactor

    val containerColor = when {
        muted -> MaterialTheme.colorScheme.surfaceContainer
        snapshot.isArmed -> MaterialTheme.colorScheme.primaryContainer
        else -> MaterialTheme.colorScheme.surfaceContainerHigh
    }
    val contentColor = when {
        muted -> MaterialTheme.colorScheme.onSurfaceVariant
        snapshot.isArmed -> MaterialTheme.colorScheme.onPrimaryContainer
        else -> MaterialTheme.colorScheme.onSurface
    }
    val icon = when {
        target == PullTarget.PREVIOUS && edge.axis == PullAxis.HORIZONTAL -> Icons.AutoMirrored.Rounded.ArrowBack
        target == PullTarget.NEXT && edge.axis == PullAxis.HORIZONTAL -> Icons.AutoMirrored.Rounded.ArrowForward
        target == PullTarget.PREVIOUS -> Icons.Rounded.ArrowUpward
        else -> Icons.Rounded.ArrowDownward
    }

    val alignment = when (edge) {
        PullEdge.START -> Alignment.CenterStart
        PullEdge.END -> Alignment.CenterEnd
        PullEdge.TOP -> Alignment.TopCenter
        PullEdge.BOTTOM -> Alignment.BottomCenter
    }
    val edgePadding = when (edge) {
        PullEdge.START, PullEdge.END -> Modifier.padding(horizontal = 12.dp)
        PullEdge.TOP, PullEdge.BOTTOM -> Modifier.padding(vertical = 16.dp)
    }

    Box(modifier = modifier.fillMaxSize().then(edgePadding), contentAlignment = alignment) {
        Surface(
            shape = RoundedCornerShape(percent = 50),
            color = containerColor,
            contentColor = contentColor,
            tonalElevation = 2.dp,
            modifier = Modifier
                .graphicsLayer {
                    this.alpha = alpha
                    this.scaleX = armedScale * if (edge.axis == PullAxis.HORIZONTAL) stretch else 1f
                    this.scaleY = armedScale * if (edge.axis == PullAxis.VERTICAL) stretch else 1f
                    if (!reducedMotion) {
                        when (edge) {
                            PullEdge.START -> translationX = animatedOffset
                            PullEdge.END -> translationX = -animatedOffset
                            PullEdge.TOP -> translationY = animatedOffset
                            PullEdge.BOTTOM -> translationY = -animatedOffset
                        }
                    }
                }
                .semantics {
                    liveRegion = LiveRegionMode.Polite
                    contentDescription = if (snapshot.isArmed) "Release to open $label" else label
                },
        ) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                modifier = Modifier.padding(horizontal = 14.dp, vertical = 10.dp),
            ) {
                if (snapshot.isArmed) {
                    Icon(
                        imageVector = Icons.Rounded.Check,
                        contentDescription = null,
                        modifier = Modifier.size(20.dp),
                    )
                } else {
                    Icon(
                        imageVector = icon,
                        contentDescription = null,
                        modifier = Modifier.size(20.dp),
                    )
                }
                AnimatedVisibility(
                    visible = snapshot.labelProgress > 0.05f || snapshot.isArmed,
                    enter = fadeIn(animationSpec = fastEffects),
                    exit = fadeOut(animationSpec = fastEffects),
                ) {
                    Text(
                        text = label,
                        style = MaterialTheme.typography.labelLarge,
                        fontWeight = FontWeight.SemiBold,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.padding(start = 8.dp),
                    )
                }
            }
        }
    }
}
