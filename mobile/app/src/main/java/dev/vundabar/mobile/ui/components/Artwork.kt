package dev.vundabar.mobile.ui.components

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.RectangleShape
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import coil3.compose.AsyncImage
import coil3.request.ImageRequest
import coil3.request.crossfade
import dev.vundabar.mobile.core.image.ImagePipeline

/** Mihon `MangaCover.Book` standard portrait cover ratio (2:3). */
const val MANGA_COVER_RATIO = 2f / 3f

/** Configured server origin provided by the shell so artwork/page URLs resolve against it. */
val LocalServerBaseUrl = compositionLocalOf { "" }

/** Resolve a server-relative artwork/page path into an absolute URL (foreign URLs pass through). */
@Composable
fun rememberArtworkUrl(path: String?): String? {
    val baseUrl = LocalServerBaseUrl.current
    return remember(path, baseUrl) {
        ImagePipeline.resolveArtworkUrl(path, baseUrl)
    }
}

/** Deterministic monogram tint derived from a palette seed (no external color math needed). */
fun monogramColors(seed: Long?): Pair<Color, Color> {
    val hue = ((seed ?: 0x6750A4L) and 0xFFFFFFL)
    val r = ((hue shr 16) and 0xFF).toInt()
    val g = ((hue shr 8) and 0xFF).toInt()
    val b = (hue and 0xFF).toInt()
    // Tonal container approximation: keep hue, clamp luminance for legible text.
    val container = Color(
        red = (r * 0.35f + 40f).coerceIn(0f, 255f) / 255f,
        green = (g * 0.35f + 40f).coerceIn(0f, 255f) / 255f,
        blue = (b * 0.35f + 40f).coerceIn(0f, 255f) / 255f,
    )
    val onContainer = if (container.luminance() > 0.45f) Color(0xFF1C1B1F) else Color(0xFFF2ECF5)
    return container to onContainer
}

private fun Color.luminance(): Float = 0.2126f * red + 0.7152f * green + 0.0722f * blue

/**
 * Artwork image with a tonal monogram fallback. Never requests a missing
 * artwork URL: callers pass `null` when the server omits `poster_url` /
 * `cover_url`, and [ArtworkImage] renders the fallback without touching Coil.
 */
@Composable
fun ArtworkImage(
    path: String?,
    contentDescription: String,
    seed: Long?,
    modifier: Modifier = Modifier,
    cornerRadius: Dp = 12.dp,
    contentScale: ContentScale = ContentScale.Crop,
    monogram: String = contentDescription,
    fill: Boolean = true,
    fallbackPaths: List<String> = emptyList(),
) {
    val candidates = remember(path, fallbackPaths) {
        buildList {
            if (!path.isNullOrBlank()) add(path)
            fallbackPaths.forEach { if (it.isNotBlank() && it !in this) add(it) }
        }
    }
    var candidateIdx by remember(candidates) { mutableIntStateOf(0) }
    val activePath = candidates.getOrNull(candidateIdx)
    val url = rememberArtworkUrl(activePath)
    val (container, onContainer) = remember(seed) { monogramColors(seed) }
    val shape = if (cornerRadius > 0.dp) androidx.compose.foundation.shape.RoundedCornerShape(cornerRadius) else RectangleShape
    Box(
        modifier = modifier
            .then(if (fill) Modifier else Modifier.size(1.dp))
            .clip(shape)
            .background(container),
        contentAlignment = Alignment.Center,
    ) {
        val initial = monogram.trim().take(1).uppercase().ifEmpty { "?" }
        Text(
            text = initial,
            color = onContainer,
            style = MaterialTheme.typography.headlineMedium,
            fontWeight = FontWeight.Bold,
            modifier = Modifier,
        )
        if (url != null) {
            val context = LocalContext.current
            val cacheKey = remember(activePath) { ImagePipeline.cacheKeyFor(activePath) }
            val request = remember(context, url, cacheKey) {
                ImageRequest.Builder(context)
                    .data(url)
                    .apply {
                        if (cacheKey != null) {
                            memoryCacheKey(cacheKey)
                            diskCacheKey(cacheKey)
                        }
                    }
                    .crossfade(true)
                    .build()
            }
            AsyncImage(
                model = request,
                contentDescription = contentDescription,
                contentScale = contentScale,
                onError = {
                    if (candidateIdx + 1 < candidates.size) {
                        candidateIdx += 1
                    }
                },
                modifier = Modifier.fillMaxSize(),
            )
        }
    }
}

/** Circular artwork (artist/avatar) variant. */
@Composable
fun CircularArtwork(
    path: String?,
    contentDescription: String,
    seed: Long?,
    modifier: Modifier = Modifier,
    size: Dp = 48.dp,
) {
    Box(modifier = modifier.size(size).clip(CircleShape)) {
        ArtworkImage(
            path = path,
            contentDescription = contentDescription,
            seed = seed,
            modifier = Modifier.fillMaxSize(),
            cornerRadius = size / 2,
            monogram = contentDescription,
        )
    }
}
