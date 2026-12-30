package dev.vundabar.mobile.feature.connect

import android.graphics.Bitmap
import androidx.compose.foundation.Image
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.QrCode2
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.produceState
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.google.zxing.BarcodeFormat
import com.google.zxing.EncodeHintType
import com.google.zxing.qrcode.QRCodeWriter
import dev.vundabar.mobile.core.auth.QrPairingCodec
import dev.vundabar.mobile.ui.components.FocusHighlightDefaults
import dev.vundabar.mobile.ui.components.StatusChip
import dev.vundabar.mobile.ui.components.focusHighlight
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/**
 * QR Quick Connect step on the unauthenticated Connect screen.
 *
 * Displays a scannable QR code (`vundabar-qr://pair?...`), the human-readable
 * 6-character fallback code, live expiry countdown, and a refresh action.
 */
@Composable
internal fun QrLoginStep(
    state: ConnectUiState,
    viewModel: ConnectViewModel,
) {
    val qrBitmap by produceState<ImageBitmap?>(
        initialValue = null,
        key1 = state.qrUri,
        key2 = state.qrExpired,
    ) {
        value = if (state.qrUri.isBlank() || state.qrExpired) {
            null
        } else {
            withContext(Dispatchers.Default) {
                renderQrBitmap(state.qrUri, sizePx = 640)
            }
        }
    }
    val bitmap = qrBitmap
    val hasValidBitmap = bitmap != null && !state.qrLoading && !state.qrExpired

    Column(
        modifier = Modifier.fillMaxWidth(),
        verticalArrangement = Arrangement.spacedBy(12.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Column(modifier = Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(4.dp)) {
            Text("Sign in with QR code", style = MaterialTheme.typography.titleLarge, fontWeight = FontWeight.SemiBold)
            Text(
                text = "Open Vundabar on a signed-in device → Settings → Account → Scan QR code to log in.",
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            if (state.serverUrl.isNotBlank()) {
                Text(
                    text = state.serverUrl,
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            } else if (state.qrUri.startsWith("vundabar-qr://handoff", ignoreCase = true)) {
                Text(
                    text = "Same Wi-Fi or Tailscale — server URL will be copied automatically.",
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }

        Surface(
            shape = RoundedCornerShape(20.dp),
            color = if (hasValidBitmap) Color.White else MaterialTheme.colorScheme.surfaceContainerHigh,
            modifier = Modifier.size(236.dp),
        ) {
            Box(contentAlignment = Alignment.Center, modifier = Modifier.padding(12.dp)) {
                if (hasValidBitmap) {
                    Image(
                        bitmap = bitmap,
                        contentDescription = if (state.qrUserCode.isNotBlank()) {
                            "Pairing QR code for ${QrPairingCodec.formatCodeDisplay(state.qrUserCode)}"
                        } else {
                            "Direct sign-in QR code"
                        },
                        contentScale = ContentScale.Fit,
                        modifier = Modifier.size(212.dp),
                    )
                } else if (state.qrExpired) {
                    Icon(
                        imageVector = Icons.Rounded.QrCode2,
                        contentDescription = null,
                        tint = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.5f),
                        modifier = Modifier.size(64.dp),
                    )
                } else {
                    CircularProgressIndicator(color = MaterialTheme.colorScheme.primary)
                }
            }
        }

        if (state.qrExpired) {
            StatusChip(
                text = "Expired",
                container = MaterialTheme.colorScheme.errorContainer,
                content = MaterialTheme.colorScheme.onErrorContainer,
            )
        } else if (state.qrUserCode.isNotBlank()) {
            Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(6.dp)) {
                Text(
                    text = QrPairingCodec.formatCodeDisplay(state.qrUserCode),
                    style = MaterialTheme.typography.headlineMedium.copy(
                        fontFamily = FontFamily.Monospace,
                        letterSpacing = 4.sp,
                        fontWeight = FontWeight.Bold,
                    ),
                )
                if (state.qrRemainingSecs > 0) {
                    val mins = state.qrRemainingSecs / 60
                    val secs = state.qrRemainingSecs % 60
                    StatusChip(text = "Expires in %d:%02d".format(mins, secs))
                }
            }
        } else if (state.qrRemainingSecs > 0) {
            val mins = state.qrRemainingSecs / 60
            val secs = state.qrRemainingSecs % 60
            StatusChip(text = "Expires in %d:%02d".format(mins, secs))
        }

        if (state.qrExpired) {
            Button(
                onClick = viewModel::startQrLogin,
                enabled = !state.qrLoading,
                modifier = Modifier
                    .fillMaxWidth()
                    .focusHighlight(FocusHighlightDefaults.ButtonShape),
            ) {
                Icon(Icons.Rounded.Refresh, contentDescription = null, modifier = Modifier.size(18.dp))
                Spacer(Modifier.width(8.dp))
                Text("Generate new code")
            }
        } else {
            FilledTonalButton(
                onClick = viewModel::startQrLogin,
                enabled = !state.qrLoading,
                modifier = Modifier
                    .fillMaxWidth()
                    .focusHighlight(FocusHighlightDefaults.ButtonShape),
            ) {
                Icon(Icons.Rounded.Refresh, contentDescription = null, modifier = Modifier.size(18.dp))
                Spacer(Modifier.width(8.dp))
                Text("Generate new code")
            }
        }

        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.Center,
        ) {
            if (state.meta != null) {
                TextButton(
                    onClick = viewModel::switchToLogin,
                    modifier = Modifier.focusHighlight(FocusHighlightDefaults.ButtonShape),
                ) { Text("Back to sign in") }
            }
            TextButton(
                onClick = viewModel::backToServer,
                modifier = Modifier.focusHighlight(FocusHighlightDefaults.ButtonShape),
            ) { Text("Change server") }
        }
    }
}

private fun renderQrBitmap(content: String, sizePx: Int): ImageBitmap? = runCatching {
    val hints = mapOf(EncodeHintType.MARGIN to 4)
    val matrix = QRCodeWriter().encode(content, BarcodeFormat.QR_CODE, sizePx, sizePx, hints)
    val width = matrix.width
    val height = matrix.height
    val pixels = IntArray(width * height)
    val black = 0xFF000000.toInt()
    val white = 0xFFFFFFFF.toInt()
    for (y in 0 until height) {
        val rowOffset = y * width
        for (x in 0 until width) {
            pixels[rowOffset + x] = if (matrix.get(x, y)) black else white
        }
    }
    Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888).apply {
        setPixels(pixels, 0, width, 0, 0, width, height)
    }.asImageBitmap()
}.getOrNull()
