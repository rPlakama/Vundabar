package dev.vundabar.mobile.ui.components

import androidx.compose.foundation.IndicationNodeFactory
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.FocusInteraction
import androidx.compose.foundation.interaction.InteractionSource
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.ripple
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.composed
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.drawOutline
import androidx.compose.ui.graphics.drawscope.ContentDrawScope
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.translate
import androidx.compose.ui.graphics.isSpecified
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.node.DelegatableNode
import androidx.compose.ui.node.DelegatingNode
import androidx.compose.ui.node.DrawModifierNode
import androidx.compose.ui.node.invalidateDraw
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.launch

/** Default shapes and stroke metrics for the universal D-pad / remote corner highlight. */
object FocusHighlightDefaults {
    val CardShape: Shape = RoundedCornerShape(12.dp)
    val ButtonShape: Shape = CircleShape
    val ChipShape: Shape = RoundedCornerShape(8.dp)
    val StrokeWidth = 2.5.dp
    val HaloWidth = 4.5.dp
}

/**
 * Pure focus-highlight visibility rule: leaf Material 3 controls (buttons,
 * tabs, switches, nav items) may host their internal `focusTarget` on a child
 * node, so [matchDescendants] = `true` checks `isFocused || hasFocus`.
 * Composite containers with nested buttons (such as poster cards with a heart
 * overlay) pass `matchDescendants = false` so only the card itself lights up.
 */
fun shouldShowFocusHighlight(
    isFocused: Boolean,
    hasFocus: Boolean,
    matchDescendants: Boolean = true,
): Boolean = if (matchDescendants) isFocused || hasFocus else isFocused

/**
 * Draws a crisp, zero-layout-shift double-ring focus outline (surface halo +
 * primary border) matching [shape] whenever this control holds D-pad / keyboard
 * focus. Works on Google TV, Android TV, Waydroid, and any device navigated via
 * Up/Left/Right/Down keys without affecting touch taps.
 */
fun Modifier.focusHighlight(
    shape: Shape = FocusHighlightDefaults.CardShape,
    matchDescendants: Boolean = true,
    ringColor: Color = Color.Unspecified,
    haloColor: Color = Color.Unspecified,
): Modifier = composed {
    var highlighted by remember { mutableStateOf(false) }
    val resolvedRing = if (ringColor.isSpecified) ringColor else MaterialTheme.colorScheme.primary
    val resolvedHalo = if (haloColor.isSpecified) haloColor else MaterialTheme.colorScheme.surface
    this
        .onFocusChanged { state ->
            highlighted = shouldShowFocusHighlight(
                isFocused = state.isFocused,
                hasFocus = state.hasFocus,
                matchDescendants = matchDescendants,
            )
        }
        .drawWithContent {
            drawContent()
            if (highlighted) {
                drawFocusRing(shape = shape, ringColor = resolvedRing, haloColor = resolvedHalo)
            }
        }
}

internal fun DrawScope.drawFocusRing(
    shape: Shape,
    ringColor: Color,
    haloColor: Color,
) {
    val strokePx = FocusHighlightDefaults.StrokeWidth.toPx()
    val haloPx = FocusHighlightDefaults.HaloWidth.toPx()
    val inset = strokePx / 2f
    val innerW = (size.width - strokePx).coerceAtLeast(1f)
    val innerH = (size.height - strokePx).coerceAtLeast(1f)
    val outline = shape.createOutline(Size(innerW, innerH), layoutDirection, this)
    translate(left = inset, top = inset) {
        drawOutline(
            outline = outline,
            color = haloColor.copy(alpha = 0.90f),
            style = Stroke(width = haloPx),
        )
        drawOutline(
            outline = outline,
            color = ringColor,
            style = Stroke(width = strokePx),
        )
    }
}

/**
 * `LocalIndication` wrapper that keeps the Material 3 ripple while adding a
 * universal corner highlight to any `Modifier.clickable` surface focused via
 * D-pad / keyboard navigation.
 */
data class FocusHighlightIndication(
    private val delegate: IndicationNodeFactory,
    private val ringColor: Color,
    private val haloColor: Color,
) : IndicationNodeFactory {
    override fun create(interactionSource: InteractionSource): DelegatableNode =
        FocusHighlightIndicationNode(
            delegateNode = delegate.create(interactionSource),
            interactionSource = interactionSource,
            ringColor = ringColor,
            haloColor = haloColor,
        )
}

private class FocusHighlightIndicationNode(
    delegateNode: DelegatableNode,
    private val interactionSource: InteractionSource,
    private val ringColor: Color,
    private val haloColor: Color,
) : DelegatingNode(), DrawModifierNode {
    private var focusCount = 0

    init {
        delegate(delegateNode)
    }

    override fun onAttach() {
        coroutineScope.launch {
            interactionSource.interactions.collect { interaction ->
                val wasFocused = focusCount > 0
                when (interaction) {
                    is FocusInteraction.Focus -> focusCount += 1
                    is FocusInteraction.Unfocus -> focusCount = (focusCount - 1).coerceAtLeast(0)
                }
                if ((focusCount > 0) != wasFocused) {
                    invalidateDraw()
                }
            }
        }
    }

    override fun ContentDrawScope.draw() {
        drawContent()
        if (focusCount > 0) {
            val radiusPx = (size.minDimension * 0.25f).coerceAtMost(12.dp.toPx())
            drawFocusRing(
                shape = RoundedCornerShape(size = radiusPx),
                ringColor = ringColor,
                haloColor = haloColor,
            )
        }
    }
}

/**
 * Clickable tonal Surface with button semantics and an explicit high-contrast
 * focus highlight whenever focused via D-pad / remote / keyboard (zero layout
 * shift). On touch taps it behaves like `Surface + Modifier.clickable(Role.Button)`.
 */
@Composable
fun FocusableSurface(
    onClick: () -> Unit,
    shape: Shape,
    modifier: Modifier = Modifier,
    color: Color = MaterialTheme.colorScheme.surfaceContainerLow,
    contentColor: Color = MaterialTheme.colorScheme.onSurface,
    content: @Composable () -> Unit,
) {
    val interactions = remember { MutableInteractionSource() }
    Surface(
        color = color,
        contentColor = contentColor,
        shape = shape,
        modifier = modifier
            .focusHighlight(shape = shape, matchDescendants = false)
            .clip(shape)
            .clickable(
                interactionSource = interactions,
                indication = ripple(),
                role = Role.Button,
                onClick = onClick,
            ),
    ) { content() }
}

/**
 * 48dp touch/remote target with a compact 30dp tonal circle: used for the
 * favorite/like overlay on poster cards (previously a 34dp IconButton, below
 * the Android 48dp minimum target). The focus ring wraps the full 48dp target.
 */
@Composable
fun OverlayActionButton(
    icon: ImageVector,
    contentDescription: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    tint: Color = MaterialTheme.colorScheme.onSurfaceVariant,
) {
    val shape = CircleShape
    val interactions = remember { MutableInteractionSource() }
    Box(
        modifier = modifier
            .size(48.dp)
            .focusHighlight(shape = shape, matchDescendants = false)
            .clip(shape)
            .clickable(
                interactionSource = interactions,
                indication = ripple(),
                role = Role.Button,
                onClick = onClick,
            ),
        contentAlignment = Alignment.Center,
    ) {
        Surface(shape = shape, color = MaterialTheme.colorScheme.surfaceContainerHigh) {
            Icon(
                imageVector = icon,
                contentDescription = contentDescription,
                tint = tint,
                modifier = Modifier.padding(6.dp).size(18.dp),
            )
        }
    }
}
