package dev.vundabar.mobile.ui.shell

import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.MenuBook
import androidx.compose.material.icons.rounded.Menu
import androidx.compose.material.icons.rounded.MoreVert
import androidx.compose.material.icons.rounded.Public
import androidx.compose.material.icons.rounded.Search
import androidx.compose.material.icons.rounded.Settings
import androidx.compose.material.icons.rounded.SmartDisplay
import androidx.compose.material.icons.rounded.Translate
import androidx.compose.material3.DrawerValue
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalDrawerSheet
import androidx.compose.material3.ModalNavigationDrawer
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.NavigationDrawerItem
import androidx.compose.material3.NavigationRail
import androidx.compose.material3.NavigationRailItem
import androidx.compose.material3.PermanentDrawerSheet
import androidx.compose.material3.PermanentNavigationDrawer
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.rememberDrawerState
import androidx.compose.material3.ripple
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.dp
import androidx.hilt.navigation.compose.hiltViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.navigation.NavBackStackEntry
import androidx.navigation.NavHostController
import androidx.navigation.NavType
import androidx.navigation.compose.NavHost
import androidx.navigation.compose.composable
import androidx.navigation.compose.currentBackStackEntryAsState
import androidx.navigation.compose.rememberNavController
import androidx.navigation.navArgument
import dev.vundabar.mobile.core.auth.ServerCredentials
import dev.vundabar.mobile.core.network.ActiveScan
import dev.vundabar.mobile.core.network.dto.BrandingDto
import dev.vundabar.mobile.core.network.dto.MediaSpace
import dev.vundabar.mobile.core.network.dto.SearchHit
import dev.vundabar.mobile.feature.ao3.Ao3Screen
import dev.vundabar.mobile.feature.connect.ConnectScreen
import dev.vundabar.mobile.feature.read.ReadDetailScreen
import dev.vundabar.mobile.feature.read.ReadHomeScreen
import dev.vundabar.mobile.feature.read.ReadLibrariesScreen
import dev.vundabar.mobile.feature.read.ReadLibraryScreen
import dev.vundabar.mobile.feature.read.ReadListMode
import dev.vundabar.mobile.feature.read.ReadListsScreen
import dev.vundabar.mobile.feature.read.ReadSeriesScreen
import dev.vundabar.mobile.feature.reader.ReaderHostScreen
import dev.vundabar.mobile.feature.search.SearchScreen
import dev.vundabar.mobile.feature.settings.SettingsScreen
import dev.vundabar.mobile.feature.translations.TranslationsScreen
import dev.vundabar.mobile.feature.watch.WatchDetailScreen
import dev.vundabar.mobile.feature.watch.WatchHomeScreen
import dev.vundabar.mobile.feature.watch.WatchLibrariesScreen
import dev.vundabar.mobile.feature.watch.WatchLibraryScreen
import dev.vundabar.mobile.feature.watch.WatchListMode
import dev.vundabar.mobile.feature.watch.WatchListsScreen
import dev.vundabar.mobile.feature.watch.WatchSeriesScreen
import dev.vundabar.mobile.feature.watch.player.PlayerScreen
import dev.vundabar.mobile.ui.components.FocusHighlightDefaults
import dev.vundabar.mobile.ui.components.LocalServerBaseUrl
import dev.vundabar.mobile.ui.components.StatusChip
import dev.vundabar.mobile.ui.components.focusHighlight
import dev.vundabar.mobile.ui.navigation.NavDest
import dev.vundabar.mobile.ui.navigation.Routes
import dev.vundabar.mobile.ui.navigation.activeDestinationId
import dev.vundabar.mobile.ui.navigation.appRouteFromServerRoute
import dev.vundabar.mobile.ui.navigation.extendedDestinations
import dev.vundabar.mobile.ui.navigation.primaryDestinations
import dev.vundabar.mobile.ui.navigation.spaceForRoute
import dev.vundabar.mobile.ui.theme.AppearancePrefs
import dev.vundabar.mobile.ui.theme.LocalIsTelevision
import dev.vundabar.mobile.ui.theme.VundabarTheme
import kotlin.math.roundToInt
import kotlinx.coroutines.launch

/** Top bar, sliding Watch/Read space switcher pill, overflow menu and drawer navigation content. */
@Composable
private fun SpaceSwitcher(activeSpace: MediaSpace, onSpaceSelected: (MediaSpace) -> Unit) {
    val tv = LocalIsTelevision.current
    val currentOnSpaceSelected by rememberUpdatedState(onSpaceSelected)
    val pillFraction by animateFloatAsState(
        targetValue = if (activeSpace == MediaSpace.Watch) 0f else 1f,
        animationSpec = MaterialTheme.motionScheme.fastSpatialSpec(),
        label = "spaceSwitcherPill",
    )
    Surface(
        shape = CircleShape,
        color = MaterialTheme.colorScheme.surfaceContainerHigh,
        border = BorderStroke(1.dp, MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.45f)),
    ) {
        Layout(
            modifier = Modifier.padding(3.dp),
            content = {
                Box(
                    modifier = Modifier
                        .clip(CircleShape)
                        .background(MaterialTheme.colorScheme.secondaryContainer),
                )
                SpaceSwitcherTab(
                    label = MediaSpace.Watch.label,
                    icon = Icons.Rounded.SmartDisplay,
                    selected = activeSpace == MediaSpace.Watch,
                    tv = tv,
                    onClick = { currentOnSpaceSelected(MediaSpace.Watch) },
                )
                SpaceSwitcherTab(
                    label = MediaSpace.Read.label,
                    icon = Icons.AutoMirrored.Rounded.MenuBook,
                    selected = activeSpace == MediaSpace.Read,
                    tv = tv,
                    onClick = { currentOnSpaceSelected(MediaSpace.Read) },
                )
            },
        ) { measurables, constraints ->
            val gapPx = 2.dp.roundToPx()
            val loose = constraints.copy(minWidth = 0, minHeight = 0)
            val watchPlaceable = measurables[1].measure(loose)
            val readPlaceable = measurables[2].measure(loose)
            val height = maxOf(watchPlaceable.height, readPlaceable.height)
            val totalWidth = watchPlaceable.width + gapPx + readPlaceable.width

            val clamped = pillFraction.coerceIn(0f, 1f)
            val pillWidth = (watchPlaceable.width + (readPlaceable.width - watchPlaceable.width) * clamped)
                .roundToInt()
                .coerceAtLeast(1)
            val maxX = (totalWidth - pillWidth).coerceAtLeast(0)
            val pillX = ((watchPlaceable.width + gapPx) * pillFraction).roundToInt().coerceIn(0, maxX)
            val indicatorPlaceable = measurables[0].measure(Constraints.fixed(pillWidth, height))

            layout(totalWidth, height) {
                indicatorPlaceable.placeRelative(pillX, 0)
                watchPlaceable.placeRelative(0, (height - watchPlaceable.height) / 2)
                readPlaceable.placeRelative(watchPlaceable.width + gapPx, (height - readPlaceable.height) / 2)
            }
        }
    }
}

@Composable
private fun SpaceSwitcherTab(
    label: String,
    icon: ImageVector,
    selected: Boolean,
    tv: Boolean,
    onClick: () -> Unit,
) {
    val interactions = remember { MutableInteractionSource() }
    val contentColor by animateColorAsState(
        targetValue = if (selected) {
            MaterialTheme.colorScheme.onSecondaryContainer
        } else {
            MaterialTheme.colorScheme.onSurfaceVariant
        },
        animationSpec = MaterialTheme.motionScheme.fastEffectsSpec(),
        label = "spaceSwitcherColor",
    )
    Row(
        modifier = Modifier
            .heightIn(min = 40.dp)
            .focusHighlight(CircleShape, matchDescendants = false)
            .clip(CircleShape)
            .semantics {
                this.selected = selected
                role = Role.Tab
            }
            .clickable(
                interactionSource = interactions,
                indication = ripple(),
                onClick = onClick,
            )
            .padding(horizontal = 14.dp, vertical = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Icon(
            imageVector = icon,
            contentDescription = null,
            tint = contentColor,
            modifier = Modifier.size(18.dp),
        )
        Text(
            text = label,
            style = MaterialTheme.typography.labelLarge,
            fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Medium,
            color = contentColor,
            maxLines = 1,
            softWrap = false,
        )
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
                        DropdownMenuItem(
                            text = { Text("Search") },
                            leadingIcon = { Icon(Icons.Rounded.Search, contentDescription = null) },
                            onClick = {
                                menuOpen = false
                                onSearch()
                            },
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
            text = "Watch & Read library",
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

/** Map the actual navigated URL from a back-stack entry (for space-route memory). */
