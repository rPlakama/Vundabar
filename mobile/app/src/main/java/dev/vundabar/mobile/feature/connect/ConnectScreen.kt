package dev.vundabar.mobile.feature.connect

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.systemBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Key
import androidx.compose.material.icons.rounded.Lock
import androidx.compose.material.icons.rounded.QrCode2
import androidx.compose.material.icons.rounded.Visibility
import androidx.compose.material.icons.rounded.VisibilityOff
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.hilt.navigation.compose.hiltViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.vundabar.mobile.core.auth.ServerOrigin
import dev.vundabar.mobile.ui.components.ErrorBanner
import dev.vundabar.mobile.ui.components.FocusHighlightDefaults
import dev.vundabar.mobile.ui.components.focusHighlight
import dev.vundabar.mobile.ui.components.StatusChip

/**
 * Shared Connect / first-run setup / login / API-key screen.
 *
 * Mirrors the Web Shell's `/setup` + `/login` flows with mobile-friendly
 * 'server address first' discovery: the client probes `/meta` + `/auth/status`
 * and renders either first-admin setup, login, or API-key auth. Cleartext
 * HTTP gets a calm inline caution (self-hosted LAN servers are HTTP-first).
 */
@Composable
fun ConnectScreen(viewModel: ConnectViewModel = hiltViewModel()) {
    val state by viewModel.state.collectAsStateWithLifecycle()

    Surface(modifier = Modifier.fillMaxSize(), color = MaterialTheme.colorScheme.background) {
        Box(modifier = Modifier.fillMaxSize().systemBarsPadding(), contentAlignment = Alignment.TopCenter) {
            Column(
                modifier = Modifier
                    .widthIn(max = 520.dp)
                    .fillMaxWidth()
                    .verticalScroll(rememberScrollState())
                    .imePadding()
                    .padding(horizontal = 24.dp, vertical = 28.dp),
                verticalArrangement = Arrangement.spacedBy(14.dp),
            ) {
                Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                    Text(
                        text = state.meta?.branding?.title?.takeIf { it.isNotBlank() } ?: "Vundabar",
                        style = MaterialTheme.typography.headlineLarge,
                        fontWeight = FontWeight.Bold,
                    )
                    Text(
                        text = state.meta?.branding?.tagline?.takeIf { it.isNotBlank() }
                            ?: "Your self-hosted Watch & Read library",
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }

                if (state.error != null) {
                    ErrorBanner(message = state.error.orEmpty())
                }

                when (state.step) {
                    ConnectStep.SERVER, ConnectStep.READY -> ConnectServerStep(state, viewModel)
                    ConnectStep.SETUP -> SetupStep(state, viewModel)
                    ConnectStep.LOGIN -> LoginStep(state, viewModel)
                    ConnectStep.API_KEY -> ApiKeyStep(state, viewModel)
                    ConnectStep.QR_LOGIN -> QrLoginStep(state, viewModel)
                }
            }
        }
    }
}

@Composable
private fun ConnectServerStep(state: ConnectUiState, viewModel: ConnectViewModel) {
    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Text("Server", style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold)
        OutlinedTextField(
            value = state.serverUrl,
            onValueChange = viewModel::onServerUrlChange,
            label = { Text("Server address") },
            placeholder = { Text("http://192.168.1.10:8097") },
            singleLine = true,
            enabled = !state.busy,
            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri, imeAction = ImeAction.Done),
            supportingText = {
                Text("LAN hostnames and IPs work. HTTPS is recommended outside your home network.")
            },
            modifier = Modifier.fillMaxWidth(),
        )
        if (ServerOrigin.isCleartext(ServerOrigin.normalize(state.serverUrl) ?: state.serverUrl)) {
            Text(
                text = "This address uses unencrypted http://. Credentials are only sent to this server, but anyone on the network path could see them.",
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
        Button(
            onClick = viewModel::checkServer,
            enabled = !state.busy && state.serverUrl.isNotBlank(),
            modifier = Modifier.fillMaxWidth(),
        ) {
            if (state.busy && !state.externalLogin) {
                CircularProgressIndicator(
                    modifier = Modifier.size(18.dp),
                    strokeWidth = 2.dp,
                    color = MaterialTheme.colorScheme.onPrimary,
                )
                Spacer(Modifier.width(10.dp))
                Text("Checking server…")
            } else {
                Text("Check server")
            }
        }
        if (state.step == ConnectStep.SERVER) {
            OutlinedButton(
                onClick = viewModel::startQrLogin,
                enabled = !state.busy && state.serverUrl.isNotBlank(),
                modifier = Modifier
                    .fillMaxWidth()
                    .focusHighlight(FocusHighlightDefaults.ButtonShape),
            ) {
                Icon(Icons.Rounded.QrCode2, contentDescription = null, modifier = Modifier.size(18.dp))
                Spacer(Modifier.width(8.dp))
                Text("Sign in with QR code")
            }
            OutlinedButton(
                onClick = viewModel::useExternalLogin,
                enabled = !state.busy && state.serverUrl.isNotBlank(),
                modifier = Modifier
                    .fillMaxWidth()
                    .focusHighlight(FocusHighlightDefaults.ButtonShape),
            ) {
                if (state.busy && state.externalLogin) {
                    CircularProgressIndicator(
                        modifier = Modifier.size(18.dp),
                        strokeWidth = 2.dp,
                        color = MaterialTheme.colorScheme.primary,
                    )
                    Spacer(Modifier.width(10.dp))
                    Text("Checking external bridge…")
                } else {
                    Icon(Icons.Rounded.Key, contentDescription = null, modifier = Modifier.size(18.dp))
                    Spacer(Modifier.width(8.dp))
                    Text("Use External Vundabar Login")
                }
            }
        }
        if (state.meta != null) {
            ServerMetaCard(state)
            OutlinedButton(
                onClick = {
                    if (state.step == ConnectStep.READY) viewModel.backToServer() else viewModel.backToServer()
                },
                modifier = Modifier.fillMaxWidth(),
            ) { Text("Change server details") }
        }
    }
}

@Composable
private fun ServerMetaCard(state: ConnectUiState) {
    val meta = state.meta ?: return
    Surface(
        shape = MaterialTheme.shapes.large,
        color = MaterialTheme.colorScheme.surfaceContainerLow,
        modifier = Modifier.fillMaxWidth(),
    ) {
        Column(modifier = Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(
                    text = meta.branding.title.ifBlank { "Vundabar server" },
                    style = MaterialTheme.typography.titleMedium,
                    fontWeight = FontWeight.SemiBold,
                )
                StatusChip(text = "v${meta.version.ifBlank { "?" }}")
            }
            if (meta.branding.tagline.isNotBlank()) {
                Text(meta.branding.tagline, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
            Text(
                text = "Capabilities: " + meta.capabilities.joinToString(", ").ifEmpty { "unknown" },
                style = MaterialTheme.typography.labelSmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}

@Composable
private fun SetupStep(state: ConnectUiState, viewModel: ConnectViewModel) {
    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Text("First-run setup", style = MaterialTheme.typography.titleLarge, fontWeight = FontWeight.SemiBold)
        Text(
            "This server has no accounts yet. Create the first administrator account for this Vundabar instance.",
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        UsernameField(state, viewModel)
        PasswordField(
            value = state.password,
            onValueChange = viewModel::onPasswordChange,
            label = "Password",
            visible = state.showPassword,
            onToggleVisible = viewModel::toggleShowPassword,
            enabled = !state.busy,
            imeAction = ImeAction.Next,
        )
        PasswordField(
            value = state.confirmPassword,
            onValueChange = viewModel::onConfirmPasswordChange,
            label = "Confirm password",
            visible = state.showPassword,
            onToggleVisible = viewModel::toggleShowPassword,
            enabled = !state.busy,
            imeAction = ImeAction.Done,
        )
        Text("At least 8 characters.", style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        PrimaryActionButton(
            label = "Create admin account",
            busyLabel = "Creating account…",
            busy = state.busy,
            enabled = !state.busy,
            onClick = viewModel::submitSetup,
        )
        TextButton(onClick = viewModel::backToServer, enabled = !state.busy) { Text("Back to server address") }
    }
}

@Composable
private fun LoginStep(state: ConnectUiState, viewModel: ConnectViewModel) {
    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Text("Sign in", style = MaterialTheme.typography.titleLarge, fontWeight = FontWeight.SemiBold)
        if (state.meta != null) {
            Text(
                "Connected to ${state.meta.branding.title.ifBlank { state.serverUrl }}.",
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
        UsernameField(state, viewModel)
        PasswordField(
            value = state.password,
            onValueChange = viewModel::onPasswordChange,
            label = "Password",
            visible = state.showPassword,
            onToggleVisible = viewModel::toggleShowPassword,
            enabled = !state.busy,
            imeAction = ImeAction.Done,
        )
        PrimaryActionButton(
            label = "Sign in",
            busyLabel = "Signing in…",
            busy = state.busy,
            enabled = !state.busy,
            onClick = viewModel::submitLogin,
        )
        OutlinedButton(
            onClick = viewModel::startQrLogin,
            enabled = !state.busy,
            modifier = Modifier
                .fillMaxWidth()
                .focusHighlight(FocusHighlightDefaults.ButtonShape),
        ) {
            Icon(Icons.Rounded.QrCode2, contentDescription = null, modifier = Modifier.size(18.dp))
            Spacer(Modifier.width(8.dp))
            Text("Sign in with QR code")
        }
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
            TextButton(onClick = viewModel::backToServer, enabled = !state.busy) { Text("Change server") }
            FilterChip(
                selected = false,
                onClick = viewModel::switchToApiKey,
                enabled = !state.busy,
                leadingIcon = { Icon(Icons.Rounded.Key, contentDescription = null, modifier = Modifier.size(16.dp)) },
                label = { Text("Use an API key") },
            )
        }
    }
}

@Composable
private fun ApiKeyStep(state: ConnectUiState, viewModel: ConnectViewModel) {
    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Text(
            if (state.externalLogin) "External Vundabar login" else "Connect with an API key",
            style = MaterialTheme.typography.titleLarge,
            fontWeight = FontWeight.SemiBold,
        )
        Text(
            if (state.externalLogin) {
                "Connected to ${state.serverUrl}. Paste a Bearer API key created with external access enabled (Settings → API keys)."
            } else {
                "Paste a scoped API key created in Settings → API keys. API keys skip CSRF and act with only their granted scopes."
            },
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        OutlinedTextField(
            value = state.apiKey,
            onValueChange = viewModel::onApiKeyChange,
            label = { Text("API key") },
            placeholder = { Text("vnd_…") },
            singleLine = true,
            enabled = !state.busy,
            leadingIcon = { Icon(Icons.Rounded.Key, contentDescription = null) },
            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password, imeAction = ImeAction.Done),
            modifier = Modifier.fillMaxWidth(),
        )
        PrimaryActionButton(
            label = "Connect with key",
            busyLabel = "Checking key…",
            busy = state.busy,
            enabled = !state.busy,
            onClick = viewModel::submitApiKey,
        )
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            if (!state.externalLogin) {
                TextButton(onClick = viewModel::switchToLogin, enabled = !state.busy) { Text("Sign in with password") }
            }
            TextButton(onClick = viewModel::backToServer, enabled = !state.busy) { Text("Change server") }
        }
    }
}

@Composable
private fun UsernameField(state: ConnectUiState, viewModel: ConnectViewModel) {
    OutlinedTextField(
        value = state.username,
        onValueChange = viewModel::onUsernameChange,
        label = { Text("Username") },
        singleLine = true,
        enabled = !state.busy,
        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Text, imeAction = ImeAction.Next),
        modifier = Modifier.fillMaxWidth(),
    )
}

@Composable
private fun PasswordField(
    value: String,
    onValueChange: (String) -> Unit,
    label: String,
    visible: Boolean,
    onToggleVisible: () -> Unit,
    enabled: Boolean,
    imeAction: ImeAction,
) {
    OutlinedTextField(
        value = value,
        onValueChange = onValueChange,
        label = { Text(label) },
        singleLine = true,
        enabled = enabled,
        leadingIcon = { Icon(Icons.Rounded.Lock, contentDescription = null) },
        trailingIcon = {
            IconButton(onClick = onToggleVisible, enabled = enabled) {
                Icon(
                    imageVector = if (visible) Icons.Rounded.VisibilityOff else Icons.Rounded.Visibility,
                    contentDescription = if (visible) "Hide password" else "Show password",
                )
            }
        },
        visualTransformation = if (visible) VisualTransformation.None else PasswordVisualTransformation(),
        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password, imeAction = imeAction),
        modifier = Modifier.fillMaxWidth(),
    )
}

@Composable
private fun PrimaryActionButton(
    label: String,
    busyLabel: String,
    busy: Boolean,
    enabled: Boolean,
    onClick: () -> Unit,
) {
    Button(
        onClick = onClick,
        enabled = enabled,
        modifier = Modifier
            .fillMaxWidth()
            .height(48.dp)
            .focusHighlight(FocusHighlightDefaults.ButtonShape),
    ) {
        if (busy) {
            CircularProgressIndicator(
                modifier = Modifier.size(18.dp),
                strokeWidth = 2.dp,
                color = MaterialTheme.colorScheme.onPrimary,
            )
            Spacer(Modifier.width(10.dp))
            Text(busyLabel)
        } else {
            Text(label)
        }
    }
}

@Composable
private fun HideIfBlank(text: String, modifier: Modifier = Modifier) {
    if (text.isNotBlank()) {
        Text(text, style = MaterialTheme.typography.bodySmall, textAlign = TextAlign.Center, modifier = modifier)
    }
}
