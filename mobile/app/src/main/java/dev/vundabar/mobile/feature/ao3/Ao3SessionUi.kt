package dev.vundabar.mobile.feature.ao3

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.Logout
import androidx.compose.material.icons.rounded.Cookie
import androidx.compose.material.icons.rounded.Key
import androidx.compose.material.icons.rounded.KeyboardArrowDown
import androidx.compose.material.icons.rounded.NetworkCheck
import androidx.compose.material.icons.rounded.Public
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material3.Button
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.FilterChip
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.SplitButtonDefaults
import androidx.compose.material3.SplitButtonLayout
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import dev.vundabar.mobile.ui.components.StatusChip

private val NON_PSEUD_COUNT_RE = Regex("^\\d+\\s+(works?|bookmarks?|series|gifts?)$", RegexOption.IGNORE_CASE)

/**
 * Compact Luthesca-parity AO3 session management card:
 * - State badge (`Active`, `Imported`, `Incomplete`, `Logged out`), username,
 *   distinct pseuds, source, and user-agent indicator.
 * - Material 3 Expressive split button for session actions (`Verify live` +
 *   dropdown with `Refresh token`, `Switch account / Sign in`, `Import cookies`,
 *   and `Clear session`).
 * - Collapses the sign-in / browser handoff form while an active session is
 *   connected, expanding automatically when signed out or on demand.
 */
@Composable
fun Ao3SessionPanel(
    state: Ao3UiState,
    viewModel: Ao3ViewModel,
    modifier: Modifier = Modifier,
) {
    val session = state.session
    val hasSession = session?.hasSession == true
    val isSignedIn = hasSession && (session.authenticated || session.state == "active" || session.state == "imported")
    var showAuthForm by rememberSaveable(isSignedIn) { mutableStateOf(!isSignedIn) }
    var actionsMenuOpen by remember { mutableStateOf(false) }

    LaunchedEffect(session?.updatedAt, isSignedIn) {
        if (isSignedIn) showAuthForm = false
    }

    val extraPseuds = remember(session?.pseuds, session?.username) {
        session?.pseuds.orEmpty().filter { pseud ->
            val trimmed = pseud.trim()
            trimmed.isNotEmpty() &&
                !trimmed.equals(session?.username, ignoreCase = true) &&
                !trimmed.startsWith("Edit ", ignoreCase = true) &&
                !NON_PSEUD_COUNT_RE.matches(trimmed)
        }
    }

    Surface(
        color = MaterialTheme.colorScheme.surfaceContainerLow,
        shape = RoundedCornerShape(16.dp),
        modifier = modifier.fillMaxWidth().padding(horizontal = 16.dp),
    ) {
        Column(modifier = Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Icon(Icons.Rounded.Public, contentDescription = null, tint = MaterialTheme.colorScheme.primary)
                Text(
                    text = "AO3 Session",
                    style = MaterialTheme.typography.titleMedium,
                    fontWeight = FontWeight.SemiBold,
                    modifier = Modifier.weight(1f),
                )
                val chipLabel = when {
                    state.sessionLoading -> "Checking…"
                    session == null || !session.configured -> "Not configured"
                    session.state == "active" -> "Active"
                    session.state == "imported" -> "Imported"
                    session.state == "session_incomplete" -> "Incomplete"
                    session.authenticated -> "Signed in"
                    else -> "Logged out"
                }
                StatusChip(text = chipLabel)
            }

            if (session != null) {
                val summary = when {
                    !session.configured -> "AO3 is disabled on the server. Ask an operator to enable AO3 in server settings."
                    hasSession -> buildList {
                        session.username?.takeIf { it.isNotBlank() }?.let { add("@$it") }
                        if (session.state == "session_incomplete") add("Missing cookies")
                        else if (session.state == "blocked") add("Challenge required")
                        session.source?.takeIf { it.isNotBlank() }?.let { add("via $it") }
                        if (session.hasUserAgent) add("UA bound")
                    }.ifEmpty { listOf("Session ${session.state.replace('_', ' ')}") }.joinToString(" · ")
                    else -> "No AO3 session stored. Sign in or import cookies for restricted works."
                }
                FlowRow(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                    itemVerticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        text = summary,
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        modifier = Modifier.padding(end = 8.dp),
                    )
                    if (hasSession) {
                        Ao3SessionActionsSplitButton(
                            busy = state.handoffBusy,
                            menuOpen = actionsMenuOpen,
                            onMenuOpenChange = { actionsMenuOpen = it },
                            onVerifyLive = viewModel::pingSession,
                            onRefreshToken = viewModel::refreshCsrfToken,
                            onSwitchAccount = {
                                viewModel.selectAuthTab(Ao3AuthTab.Password)
                                showAuthForm = true
                            },
                            onImportCookies = {
                                viewModel.selectAuthTab(Ao3AuthTab.Handoff)
                                showAuthForm = true
                            },
                            onClearSession = viewModel::logout,
                        )
                    }
                }
                if (extraPseuds.isNotEmpty()) {
                    FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                        extraPseuds.forEach { pseud -> StatusChip(text = pseud) }
                    }
                }
            }

            val canShowAuth = session?.configured == true || (session == null && !state.sessionLoading)
            AnimatedVisibility(visible = showAuthForm && canShowAuth) {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    if (isSignedIn) {
                        HorizontalDivider(modifier = Modifier.padding(vertical = 2.dp))
                        Row(verticalAlignment = Alignment.CenterVertically, modifier = Modifier.fillMaxWidth()) {
                            Text(
                                text = "Switch AO3 account",
                                style = MaterialTheme.typography.labelLarge,
                                fontWeight = FontWeight.SemiBold,
                                modifier = Modifier.weight(1f),
                            )
                            TextButton(onClick = { showAuthForm = false }) { Text("Cancel") }
                        }
                    }
                    Ao3AuthForm(state = state, viewModel = viewModel)
                }
            }
        }
    }
}

@Composable
private fun Ao3SessionActionsSplitButton(
    busy: Boolean,
    menuOpen: Boolean,
    onMenuOpenChange: (Boolean) -> Unit,
    onVerifyLive: () -> Unit,
    onRefreshToken: () -> Unit,
    onSwitchAccount: () -> Unit,
    onImportCookies: () -> Unit,
    onClearSession: () -> Unit,
) {
    val chevronRotation by animateFloatAsState(
        targetValue = if (menuOpen) 180f else 0f,
        animationSpec = MaterialTheme.motionScheme.fastEffectsSpec(),
        label = "ao3ActionsChevron",
    )
    Box {
        SplitButtonLayout(
            leadingButton = {
                SplitButtonDefaults.TonalLeadingButton(
                    onClick = onVerifyLive,
                    enabled = !busy,
                ) {
                    Icon(
                        imageVector = Icons.Rounded.NetworkCheck,
                        contentDescription = null,
                        modifier = Modifier.size(SplitButtonDefaults.LeadingIconSize),
                    )
                    Spacer(Modifier.width(6.dp))
                    Text("Verify live")
                }
            },
            trailingButton = {
                SplitButtonDefaults.TonalTrailingButton(
                    checked = menuOpen,
                    onCheckedChange = onMenuOpenChange,
                    enabled = !busy,
                ) {
                    Icon(
                        imageVector = Icons.Rounded.KeyboardArrowDown,
                        contentDescription = "Session actions",
                        modifier = Modifier
                            .size(SplitButtonDefaults.TrailingIconSize)
                            .graphicsLayer { rotationZ = chevronRotation },
                    )
                }
            },
        )
        DropdownMenu(expanded = menuOpen, onDismissRequest = { onMenuOpenChange(false) }) {
            DropdownMenuItem(
                text = { Text("Refresh token") },
                leadingIcon = { Icon(Icons.Rounded.Refresh, contentDescription = null) },
                onClick = {
                    onMenuOpenChange(false)
                    onRefreshToken()
                },
            )
            DropdownMenuItem(
                text = { Text("Switch account / Sign in") },
                leadingIcon = { Icon(Icons.Rounded.Key, contentDescription = null) },
                onClick = {
                    onMenuOpenChange(false)
                    onSwitchAccount()
                },
            )
            DropdownMenuItem(
                text = { Text("Import cookies / handoff") },
                leadingIcon = { Icon(Icons.Rounded.Cookie, contentDescription = null) },
                onClick = {
                    onMenuOpenChange(false)
                    onImportCookies()
                },
            )
            HorizontalDivider()
            DropdownMenuItem(
                text = { Text("Clear session", color = MaterialTheme.colorScheme.error) },
                leadingIcon = {
                    Icon(
                        imageVector = Icons.AutoMirrored.Rounded.Logout,
                        contentDescription = null,
                        tint = MaterialTheme.colorScheme.error,
                    )
                },
                onClick = {
                    onMenuOpenChange(false)
                    onClearSession()
                },
            )
        }
    }
}

@Composable
private fun Ao3AuthForm(state: Ao3UiState, viewModel: Ao3ViewModel) {
    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        Ao3AuthTab.entries.forEach { tab ->
            FilterChip(
                selected = state.authTab == tab,
                onClick = { viewModel.selectAuthTab(tab) },
                label = { Text(tab.label) },
            )
        }
    }

    when (state.authTab) {
        Ao3AuthTab.Password -> {
            OutlinedTextField(
                value = state.loginUsername,
                onValueChange = viewModel::onLoginUsernameChange,
                label = { Text("AO3 username or email") },
                singleLine = true,
                enabled = !state.handoffBusy,
                modifier = Modifier.fillMaxWidth(),
            )
            OutlinedTextField(
                value = state.loginPassword,
                onValueChange = viewModel::onLoginPasswordChange,
                label = { Text("AO3 password") },
                singleLine = true,
                enabled = !state.handoffBusy,
                visualTransformation = PasswordVisualTransformation(),
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
                modifier = Modifier.fillMaxWidth(),
            )
            Button(
                onClick = viewModel::submitLogin,
                enabled = !state.handoffBusy && state.loginUsername.isNotBlank() && state.loginPassword.isNotBlank(),
            ) {
                Icon(Icons.Rounded.Key, contentDescription = null, modifier = Modifier.size(16.dp))
                Spacer(Modifier.width(6.dp))
                Text(if (state.handoffBusy) "Signing in…" else "Sign in to AO3")
            }
        }
        Ao3AuthTab.Handoff -> {
            OutlinedTextField(
                value = state.handoffText,
                onValueChange = viewModel::onHandoffChange,
                label = { Text("Cookie header, cookies.txt, or JSON export") },
                placeholder = { Text("_otwarchive_session=…; user_credentials=…") },
                minLines = 2,
                maxLines = 4,
                enabled = !state.handoffBusy,
                modifier = Modifier.fillMaxWidth(),
            )
            OutlinedTextField(
                value = state.handoffUserAgent,
                onValueChange = viewModel::onHandoffUserAgentChange,
                label = { Text("Browser User-Agent (optional)") },
                singleLine = true,
                enabled = !state.handoffBusy,
                modifier = Modifier.fillMaxWidth(),
            )
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                Button(
                    onClick = { viewModel.submitHandoff(cookieFileMode = false) },
                    enabled = !state.handoffBusy && state.handoffText.isNotBlank(),
                ) { Text(if (state.handoffBusy) "Importing…" else "Import handoff") }
                FilledTonalButton(
                    onClick = { viewModel.submitHandoff(cookieFileMode = true) },
                    enabled = !state.handoffBusy && state.handoffText.isNotBlank(),
                ) { Text("Import cookie file") }
            }
        }
    }
}
