package dev.vundabar.mobile.ui.components

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp
import dev.vundabar.mobile.ui.theme.LocalIsTelevision

/**
 * Clickable tonal Surface with button semantics and an explicit high-contrast
 * focus ring on television surfaces (2dp primary border, drawn inside the
 * component shape so layout never shifts). On touch devices it behaves exactly
 * like `Surface + Modifier.clickable(role = Role.Button)`.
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
    val tv = LocalIsTelevision.current
    var focused by remember { mutableStateOf(false) }
    Surface(
        color = color,
        contentColor = contentColor,
        shape = shape,
        border = if (tv && focused) BorderStroke(2.dp, MaterialTheme.colorScheme.primary) else null,
        modifier = modifier
            .onFocusChanged { focused = it.isFocused }
            .clip(shape)
            .clickable(role = Role.Button, onClick = onClick),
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
    val tv = LocalIsTelevision.current
    var focused by remember { mutableStateOf(false) }
    val shape = CircleShape
    Box(
        modifier = modifier
            .size(48.dp)
            .onFocusChanged { focused = it.isFocused }
            .clip(shape)
            .clickable(role = Role.Button, onClick = onClick)
            .then(if (tv && focused) Modifier.border(2.dp, MaterialTheme.colorScheme.primary, shape) else Modifier),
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
