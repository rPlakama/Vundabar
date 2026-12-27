package dev.vundabar.mobile.feature.read

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Collections
import androidx.compose.material.icons.rounded.Download
import androidx.compose.material.icons.rounded.DownloadDone
import androidx.compose.material.icons.rounded.Favorite
import androidx.compose.material.icons.rounded.FavoriteBorder
import androidx.compose.material.icons.rounded.KeyboardArrowDown
import androidx.compose.material.icons.rounded.Translate
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.SplitButtonDefaults
import androidx.compose.material3.SplitButtonLayout
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.unit.dp
import dev.vundabar.mobile.ui.components.FocusHighlightDefaults
import dev.vundabar.mobile.ui.components.focusHighlight

/**
 * M3 tonal split button for the secondary Read work actions:
 * the leading half toggles Like/Liked directly, and the trailing chevron opens
 * the [DropdownMenu] with Translate, Download for offline, and Collection.
 */
@Composable
internal fun ReadDetailActionsSplit(
    liked: Boolean,
    busy: Boolean,
    isDownloaded: Boolean,
    downloading: Boolean,
    onToggleLike: () -> Unit,
    onTranslate: () -> Unit,
    onDownload: () -> Unit,
    onOpenPicker: () -> Unit,
) {
    var actionsMenuOpen by remember { mutableStateOf(false) }
    Box {
        SplitButtonLayout(
            leadingButton = {
                SplitButtonDefaults.TonalLeadingButton(
                    onClick = onToggleLike,
                    enabled = !busy,
                    modifier = Modifier
                        .focusHighlight(FocusHighlightDefaults.ButtonShape)
                        .semantics {
                            stateDescription = if (liked) "Liked" else "Not liked"
                        },
                ) {
                    Icon(
                        imageVector = if (liked) Icons.Rounded.Favorite else Icons.Rounded.FavoriteBorder,
                        contentDescription = null,
                        modifier = Modifier.size(SplitButtonDefaults.LeadingIconSize),
                    )
                    Spacer(Modifier.width(6.dp))
                    Text(if (liked) "Liked" else "Like")
                }
            },
            trailingButton = {
                SplitButtonDefaults.TonalTrailingButton(
                    checked = actionsMenuOpen,
                    onCheckedChange = { actionsMenuOpen = it },
                    enabled = !busy,
                    modifier = Modifier.focusHighlight(FocusHighlightDefaults.ButtonShape),
                ) {
                    Icon(
                        imageVector = Icons.Rounded.KeyboardArrowDown,
                        contentDescription = "More actions",
                        modifier = Modifier.size(SplitButtonDefaults.TrailingIconSize),
                    )
                }
            },
        )
        DropdownMenu(
            expanded = actionsMenuOpen,
            onDismissRequest = { actionsMenuOpen = false },
        ) {
            DropdownMenuItem(
                text = { Text("Translate") },
                leadingIcon = { Icon(Icons.Rounded.Translate, contentDescription = null) },
                onClick = {
                    actionsMenuOpen = false
                    onTranslate()
                },
                enabled = !busy,
            )
            DropdownMenuItem(
                text = {
                    Text(
                        when {
                            downloading -> "Downloading…"
                            isDownloaded -> "Downloaded"
                            else -> "Download"
                        },
                    )
                },
                leadingIcon = {
                    Icon(
                        imageVector = if (isDownloaded) Icons.Rounded.DownloadDone else Icons.Rounded.Download,
                        contentDescription = null,
                    )
                },
                onClick = {
                    actionsMenuOpen = false
                    onDownload()
                },
                enabled = !downloading,
            )
            DropdownMenuItem(
                text = { Text("Collection") },
                leadingIcon = { Icon(Icons.Rounded.Collections, contentDescription = null) },
                onClick = {
                    actionsMenuOpen = false
                    onOpenPicker()
                },
                enabled = !busy,
            )
        }
    }
}
