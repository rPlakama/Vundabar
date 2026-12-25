package dev.vundabar.mobile.ui.components

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.widthIn
import androidx.compose.runtime.Composable
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp

/**
 * Centers and width-caps long-form single-column content (settings, forms,
 * search results, AO3/translations, detail bodies) on wide windows so lines and
 * fields do not stretch across a tablet/TV display. On phones the content is
 * full width, so behaviour is unchanged.
 */
@Composable
fun WideContent(
    modifier: Modifier = Modifier,
    maxWidth: Dp = 840.dp,
    content: @Composable () -> Unit,
) {
    Box(modifier = modifier.fillMaxSize(), contentAlignment = Alignment.TopCenter) {
        Box(modifier = Modifier.widthIn(max = maxWidth).fillMaxSize()) {
            content()
        }
    }
}

/**
 * Detail-hero height: 232dp on regular windows, 168dp on compact-height
 * (landscape phone) windows so the hero does not consume most of the viewport.
 */
@Composable
fun rememberHeroHeight(): Dp =
    if (LocalConfiguration.current.screenHeightDp < 480) 168.dp else 232.dp
