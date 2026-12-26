package dev.vundabar.mobile.feature.reader.novel

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.BrokenImage
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import coil3.compose.AsyncImage
import coil3.compose.AsyncImagePainter
import coil3.request.ImageRequest
import coil3.request.crossfade
import coil3.size.Dimension
import coil3.size.Precision
import coil3.size.Scale
import coil3.size.Size
import dev.vundabar.mobile.ui.components.rememberArtworkUrl

/** How an illustration is placed inside the reflowable novel reader. */
internal enum class NovelImagePlacement {
    /** Paginated mode: the illustration fills the whole content box, fit and centered. */
    FullPage,

    /** Continuous scroll: full content width, height from the real aspect ratio. */
    Inline,
}

/**
 * Theme-aware illustration renderer for the reflowable novel reader.
 *
 * - [NovelImagePlacement.FullPage]: `ContentScale.Fit` inside the content box left
 *   by the page insets (`NovelLayout`), so the image scales up/down to fill the page
 *   while staying centered and uncropped.
 * - [NovelImagePlacement.Inline]: fills the content width; the height follows the
 *   decoded image's real aspect ratio (no hard height cap, no crop, no squash).
 *   The decode request is width-only so a short loading placeholder never forces a
 *   blurry height-limited decode; the image stays hidden until its real ratio is
 *   known, preventing a mismatched flash.
 * - Loading / failure / unresolvable-source states render an M3 tonal card with
 *   the alt text (never a black block) built from `surfaceContainerLow`,
 *   `onSurface`, `onSurfaceVariant` and `primary` of the active theme.
 */
@Composable
internal fun NovelImageView(
    image: NovelBlock.Image,
    placement: NovelImagePlacement,
    modifier: Modifier = Modifier,
) {
    val model = rememberArtworkUrl(image.src)
    val alt = image.alt.ifBlank { "Illustration" }
    if (model == null) {
        Box(modifier = modifier, contentAlignment = Alignment.Center) {
            NovelImageStatus(
                alt = alt,
                detail = "This illustration is unavailable.",
                loading = false,
                modifier = statusCardModifier(placement),
            )
        }
        return
    }

    val context = LocalContext.current
    val imageState = remember(model) { mutableStateOf<AsyncImagePainter.State>(AsyncImagePainter.State.Empty) }
    val onState: (AsyncImagePainter.State) -> Unit = remember(imageState) { { imageState.value = it } }

    when (placement) {
        NovelImagePlacement.FullPage -> {
            val request = remember(model) {
                ImageRequest.Builder(context).data(model).crossfade(true).build()
            }
            Box(modifier = modifier, contentAlignment = Alignment.Center) {
                AsyncImage(
                    model = request,
                    contentDescription = alt,
                    contentScale = ContentScale.Fit,
                    onState = onState,
                    modifier = Modifier.fillMaxSize(),
                )
                val state = imageState.value
                if (state !is AsyncImagePainter.State.Success) {
                    NovelImageStatus(
                        alt = alt,
                        detail = if (state is AsyncImagePainter.State.Error) {
                            "This illustration couldn't be loaded."
                        } else {
                            "Loading illustration…"
                        },
                        loading = state !is AsyncImagePainter.State.Error,
                        modifier = statusCardModifier(placement),
                    )
                }
            }
        }

        NovelImagePlacement.Inline -> {
            BoxWithConstraints(modifier = modifier.fillMaxWidth()) {
                val availableWidthPx = constraints.maxWidth
                    .takeIf { constraints.hasBoundedWidth && it > 0 }
                    ?: NovelImageLayout.MAX_DECODE_WIDTH_PX
                val decodeWidthPx = remember(availableWidthPx) { NovelImageLayout.decodeWidthPx(availableWidthPx) }
                val request = remember(model, decodeWidthPx) {
                    ImageRequest.Builder(context)
                        .data(model)
                        .size(Size(Dimension.Pixels(decodeWidthPx), Dimension.Undefined))
                        .scale(Scale.FIT)
                        .precision(Precision.INEXACT)
                        .crossfade(true)
                        .build()
                }
                val success = imageState.value as? AsyncImagePainter.State.Success
                val failed = imageState.value is AsyncImagePainter.State.Error
                val aspectRatio = success?.let {
                    NovelImageLayout.aspectRatio(it.result.image.width, it.result.image.height)
                }
                // Keep the loader attached while the ratio is unknown, but draw it
                // only once the real aspect ratio is applied.
                AsyncImage(
                    model = request,
                    contentDescription = alt,
                    contentScale = ContentScale.Fit,
                    alpha = if (aspectRatio != null) 1f else 0f,
                    onState = onState,
                    modifier = Modifier
                        .fillMaxWidth()
                        .aspectRatio(aspectRatio ?: NovelImageLayout.PLACEHOLDER_ASPECT_RATIO),
                )
                if (aspectRatio == null) {
                    NovelImageStatus(
                        alt = alt,
                        detail = when {
                            failed -> "This illustration couldn't be loaded."
                            success != null -> "This illustration couldn't be displayed."
                            else -> "Loading illustration…"
                        },
                        loading = !failed && success == null,
                        modifier = Modifier
                            .fillMaxWidth()
                            .aspectRatio(NovelImageLayout.PLACEHOLDER_ASPECT_RATIO),
                    )
                }
            }
        }
    }
}

/** Reserved box for a placeholder/fallback card: full-width in scroll, centered in paged mode. */
private fun statusCardModifier(placement: NovelImagePlacement): Modifier = when (placement) {
    NovelImagePlacement.FullPage -> Modifier.widthIn(max = 420.dp).fillMaxWidth().heightIn(min = 140.dp)
    NovelImagePlacement.Inline -> Modifier.fillMaxWidth().aspectRatio(NovelImageLayout.PLACEHOLDER_ASPECT_RATIO)
}

/** Readable, theme-role card used while an illustration loads or cannot be shown. */
@Composable
private fun NovelImageStatus(
    alt: String,
    detail: String,
    loading: Boolean,
    modifier: Modifier = Modifier,
) {
    Surface(
        modifier = modifier,
        shape = RoundedCornerShape(12.dp),
        color = MaterialTheme.colorScheme.surfaceContainerLow,
        contentColor = MaterialTheme.colorScheme.onSurface,
    ) {
        Column(
            modifier = Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 20.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(8.dp, Alignment.CenterVertically),
        ) {
            if (loading) {
                CircularProgressIndicator(modifier = Modifier.size(28.dp), strokeWidth = 3.dp)
            } else {
                Icon(
                    imageVector = Icons.Rounded.BrokenImage,
                    contentDescription = null,
                    tint = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.size(32.dp),
                )
            }
            Text(
                text = alt,
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurface,
                textAlign = TextAlign.Center,
                maxLines = 3,
                overflow = TextOverflow.Ellipsis,
            )
            Text(
                text = detail,
                style = MaterialTheme.typography.labelMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                textAlign = TextAlign.Center,
            )
        }
    }
}
