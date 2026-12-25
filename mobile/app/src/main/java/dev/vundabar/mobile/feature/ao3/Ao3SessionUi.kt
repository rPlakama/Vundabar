package dev.vundabar.mobile.feature.ao3

import androidx.compose.foundation.layout.Arrangement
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
import androidx.compose.material.icons.rounded.Key
import androidx.compose.material.icons.rounded.NetworkCheck
import androidx.compose.material.icons.rounded.Public
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material3.Button
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import dev.vundabar.mobile.ui.components.StatusChip

/**
 * Full Luthesca-parity AO3 session management card:
 * - State badge (`Active`, `Imported`, `Incomplete`, `Logged Out`), username,
 *   pseuds, source, and user-agent indicator.
 * - Live verification (`Verify / Ping`), CSRF token refresh, and session clear.
 * - Dual sign-in tabs: direct AO3 username/password login OR browser handoff /
 *   Netscape cookies.txt / JSON cookie paste.
 */
@Composable
fun Ao3SessionPanel(
    state: Ao3UiState,
    viewModel: Ao3ViewModel,
    modifier: Modifier = Modifier,
) {
    val session = state.session
    Surface(
        color = MaterialTheme.colorScheme.surfaceContainerLow,
        shape = RoundedCornerShape(16.dp),
        modifier = modifier.fillMaxWidth().padding(horizontal = 16.dp),
    ) {
        Column(modifier = Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Icon(Icons.Rounded.Public, contentDescription = null, tint = MaterialTheme.colorScheme.primary)
                Text("AO3 Session", style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold, modifier = Modifier.weight(1f))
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
                Text(
                    text = when {
                        !session.configured -> "AO3 is disabled on the server. Ask an operator to enable AO3 in server settings."
                        session.hasSession -> buildString {
                            append("Session ")
                            append(session.state.replace('_', ' '))
                            session.username?.let { append(" · @$it") }
                            session.source?.let { append(" · via $it") }
                            if (session.hasUserAgent) append(" · UA bound")
                        }
                        else -> "No AO3 session stored. Sign in or import cookies to access restricted works and authenticated searches."
                    },
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                if (session.pseuds.isNotEmpty()) {
                    FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                        session.pseuds.forEach { pseud -> StatusChip(text = pseud) }
                    }
                }
            }

            if (session?.hasSession == true) {
                FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    FilledTonalButton(onClick = viewModel::pingSession, enabled = !state.handoffBusy) {
                        Icon(Icons.Rounded.NetworkCheck, contentDescription = null, modifier = Modifier.size(16.dp))
                        Spacer(Modifier.width(6.dp))
                        Text("Verify live")
                    }
                    FilledTonalButton(onClick = viewModel::refreshCsrfToken, enabled = !state.handoffBusy) {
                        Icon(Icons.Rounded.Refresh, contentDescription = null, modifier = Modifier.size(16.dp))
                        Spacer(Modifier.width(6.dp))
                        Text("Refresh token")
                    }
                    OutlinedButton(onClick = viewModel::logout, enabled = !state.handoffBusy) {
                        Text("Clear session")
                    }
                }
            }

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
    }
}
