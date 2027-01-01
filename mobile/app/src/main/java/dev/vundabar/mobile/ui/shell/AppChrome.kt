package dev.vundabar.mobile.ui.shell

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.MenuBook
import androidx.compose.material.icons.rounded.ArrowDropDown
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material.icons.rounded.Headphones
import androidx.compose.material.icons.rounded.Menu
import androidx.compose.material.icons.rounded.MoreVert
import androidx.compose.material.icons.rounded.Public
import androidx.compose.material.icons.rounded.Search
import androidx.compose.material.icons.rounded.Settings
import androidx.compose.material.icons.rounded.SmartDisplay
import androidx.compose.material.icons.rounded.Translate
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.NavigationDrawerItem
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.ripple
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import dev.vundabar.mobile.core.network.ActiveScan
import dev.vundabar.mobile.core.network.dto.MediaSpace
import dev.vundabar.mobile.ui.components.FocusHighlightDefaults
import dev.vundabar.mobile.ui.components.StatusChip
import dev.vundabar.mobile.ui.components.focusHighlight
import dev.vundabar.mobile.ui.navigation.NavDest
import dev.vundabar.mobile.ui.navigation.extendedDestinations
import dev.vundabar.mobile.ui.navigation.primaryDestinations

/** Top bar, compact Watch/Read/Listen space switcher dropdown pill, overflow menu and drawer navigation content. */
private fun spaceIcon(space: MediaSpace): ImageVector = when (space) {
    MediaSpace.Watch -> Icons.Rounded.SmartDisplay
    MediaSpace.Read -> Icons.AutoMirrored.Rounded.MenuBook
    MediaSpace.Listen -> Icons.Rounded.Headphones
}

@Composable
private fun SpaceSwitcher(activeSpace: MediaSpace, onSpaceSelected: (MediaSpace) -> Unit) {
    val currentOnSpaceSelected by rememberUpdatedState(onSpaceSelected)
    var expanded by remember { mutableStateOf(false) }
    val interactions = remember { MutableInteractionSource() }
    Box {
        Surface(
            shape = CircleShape,
            color = MaterialTheme.colorScheme.secondaryContainer,
            contentColor = MaterialTheme.colorScheme.onSecondaryContainer,
            border = BorderStroke(1.dp, MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.45f)),
            modifier = Modifier
                .heightIn(min = 40.dp)
                .focusHighlight(CircleShape, matchDescendants = false)
                .clip(CircleShape)
                .semantics {
                    role = Role.DropdownList
                    contentDescription = "Switch media space, current: ${activeSpace.label}"
                }
                .clickable(
                    interactionSource = interactions,
                    indication = ripple(),
                    onClick = { expanded = true },
                ),
        ) {
            Row(
                modifier = Modifier.padding(start = 12.dp, end = 8.dp, top = 6.dp, bottom = 6.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                Icon(
                    imageVector = spaceIcon(activeSpace),
                    contentDescription = null,
                    modifier = Modifier.size(18.dp),
                )
                Text(
                    text = activeSpace.label,
                    style = MaterialTheme.typography.labelLarge,
                    fontWeight = FontWeight.SemiBold,
                    maxLines = 1,
                    softWrap = false,
                )
                Icon(
                    imageVector = Icons.Rounded.ArrowDropDown,
                    contentDescription = null,
                    modifier = Modifier.size(18.dp),
                )
            }
        }
        DropdownMenu(
            expanded = expanded,
            onDismissRequest = { expanded = false },
        ) {
            MediaSpace.entries.forEach { space ->
                val isSelected = space == activeSpace
                DropdownMenuItem(
                    text = {
                        Text(
                            text = space.label,
                            style = MaterialTheme.typography.labelLarge,
                            fontWeight = if (isSelected) FontWeight.SemiBold else FontWeight.Medium,
                            color = if (isSelected) {
                                MaterialTheme.colorScheme.primary
                            } else {
                                MaterialTheme.colorScheme.onSurface
                            },
                        )
                    },
                    leadingIcon = {
                        Icon(
                            imageVector = spaceIcon(space),
                            contentDescription = null,
                            tint = if (isSelected) {
                                MaterialTheme.colorScheme.primary
                            } else {
                                MaterialTheme.colorScheme.onSurfaceVariant
                            },
                        )
                    },
                    trailingIcon = if (isSelected) {
                        {
                            Icon(
                                imageVector = Icons.Rounded.Check,
                                contentDescription = null,
                                tint = MaterialTheme.colorScheme.primary,
                            )
                        }
                    } else {
                        null
                    },
                    onClick = {
                        expanded = false
                        currentOnSpaceSelected(space)
                    },
                    modifier = Modifier
                        .focusHighlight(FocusHighlightDefaults.ButtonShape)
                        .semantics {
                            role = Role.RadioButton
                            selected = isSelected
                        },
                )
            }
        }
    }
}

@Composable
internal fun ShellTopBar(
    activeSpace: MediaSpace,
    onSpaceSelected: (MediaSpace) -> Unit,
    online: Boolean,
    pendingCount: Int,
    scan: ActiveScan?,
    showMenuButton: Boolean,
    onMenu: () -> Unit,
    onSearch: () -> Unit,
    activeDest: String?,
    onOpenAo3: () -> Unit,
    onOpenTranslations: () -> Unit,
    onSettings: () -> Unit,
    onSyncNow: () -> Unit,
    onSignOut: () -> Unit,
    username: String,
) {
    var menuOpen by remember { mutableStateOf(false) }
    Column {
        TopAppBar(
            title = { SpaceSwitcher(activeSpace = activeSpace, onSpaceSelected = onSpaceSelected) },
            navigationIcon = {
                if (showMenuButton) {
                    IconButton(onClick = onMenu, modifier = Modifier.focusHighlight(CircleShape)) {
                        Icon(Icons.Rounded.Menu, contentDescription = "Open navigation")
                    }
                }
            },
            actions = {
                if (!online) {
                    StatusChip(
                        text = if (pendingCount > 0) "Offline · $pendingCount" else "Offline",
                        modifier = Modifier.padding(end = 4.dp),
                    )
                } else if (pendingCount > 0) {
                    StatusChip(text = "$pendingCount sync", modifier = Modifier.padding(end = 4.dp))
                }
                IconButton(onClick = onSearch, modifier = Modifier.focusHighlight(CircleShape)) {
                    Icon(Icons.Rounded.Search, contentDescription = "Search")
                }
                Box {
                    IconButton(onClick = { menuOpen = true }, modifier = Modifier.focusHighlight(CircleShape)) {
                        Icon(Icons.Rounded.MoreVert, contentDescription = "More actions")
                    }
                    DropdownMenu(expanded = menuOpen, onDismissRequest = { menuOpen = false }) {
                        DropdownMenuItem(
                            text = { Text(username) },
                            enabled = false,
                            onClick = {},
                        )
                        if (activeSpace == MediaSpace.Read) {
                            DropdownMenuItem(
                                text = { Text("AO3 Hub") },
                                leadingIcon = { Icon(Icons.Rounded.Public, contentDescription = null) },
                                onClick = {
                                    menuOpen = false
                                    onOpenAo3()
                                },
                            )
                            DropdownMenuItem(
                                text = { Text("Translations") },
                                leadingIcon = { Icon(Icons.Rounded.Translate, contentDescription = null) },
                                onClick = {
                                    menuOpen = false
                                    onOpenTranslations()
                                },
                            )
                        }
                        HorizontalDivider()
                        DropdownMenuItem(
                            text = { Text("Settings & account") },
                            leadingIcon = { Icon(Icons.Rounded.Settings, contentDescription = null) },
                            onClick = {
                                menuOpen = false
                                onSettings()
                            },
                        )
                        if (pendingCount > 0) {
                            DropdownMenuItem(
                                text = { Text("Sync $pendingCount queued change(s)") },
                                onClick = {
                                    menuOpen = false
                                    onSyncNow()
                                },
                            )
                        }
                        DropdownMenuItem(
                            text = { Text("Sign out") },
                            onClick = {
                                menuOpen = false
                                onSignOut()
                            },
                        )
                    }
                }
            },
        )
        if (scan != null) {
            Row(
                modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 4.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                androidx.compose.material3.LinearProgressIndicator(
                    progress = { scan.fraction },
                    modifier = Modifier.weight(1f),
                )
                Text(
                    text = "Scanning ${scan.libraryName} · ${scan.phase.name.lowercase()} · ${scan.filesDone}/${scan.filesTotal}",
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
    }
}

@Composable
internal fun DrawerContent(
    activeSpace: MediaSpace,
    activeDest: String?,
    username: String,
    online: Boolean,
    pendingCount: Int,
    onNavigate: (String) -> Unit,
    onSettings: () -> Unit,
    onSignOut: () -> Unit,
) {
    Column(modifier = Modifier.fillMaxHeight().verticalScroll(rememberScrollState()).padding(vertical = 12.dp)) {
        Text(
            text = "Vundabar",
            style = MaterialTheme.typography.titleLarge,
            fontWeight = FontWeight.Bold,
            modifier = Modifier.padding(horizontal = 24.dp),
        )
        Text(
            text = "Watch, Read & Listen library",
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.padding(horizontal = 24.dp, vertical = 2.dp),
        )
        Spacer(Modifier.height(10.dp))
        (primaryDestinations(activeSpace) + extendedDestinations(activeSpace)).forEach { dest ->
            DrawerDestination(dest = dest, selected = activeDest == dest.id, onClick = { onNavigate(dest.route) })
        }
        HorizontalDivider(modifier = Modifier.padding(vertical = 10.dp, horizontal = 16.dp))
        NavigationDrawerItem(
            label = { Text("Settings & account") },
            icon = { Icon(Icons.Rounded.Settings, contentDescription = null) },
            selected = false,
            onClick = onSettings,
            modifier = Modifier.padding(horizontal = 12.dp).focusHighlight(FocusHighlightDefaults.ButtonShape),
        )
        NavigationDrawerItem(
            label = { Text("Sign out") },
            icon = { Icon(Icons.Rounded.MoreVert, contentDescription = null) },
            selected = false,
            onClick = onSignOut,
            modifier = Modifier.padding(horizontal = 12.dp).focusHighlight(FocusHighlightDefaults.ButtonShape),
        )
        Spacer(Modifier.height(12.dp))
        Text(
            text = "$username · ${if (online) "online" else "offline"}" +
                (if (pendingCount > 0) " · $pendingCount queued" else ""),
            style = MaterialTheme.typography.labelSmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.padding(horizontal = 24.dp),
        )
    }
}

@Composable
private fun DrawerDestination(dest: NavDest, selected: Boolean, onClick: () -> Unit) {
    NavigationDrawerItem(
        label = { Text(dest.label) },
        icon = { Icon(dest.icon, contentDescription = null) },
        selected = selected,
        onClick = onClick,
        modifier = Modifier.padding(horizontal = 12.dp).focusHighlight(FocusHighlightDefaults.ButtonShape),
    )
}
