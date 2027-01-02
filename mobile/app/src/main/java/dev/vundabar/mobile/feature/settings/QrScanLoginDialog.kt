package dev.vundabar.mobile.feature.settings

import android.Manifest
import android.content.pm.PackageManager
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.camera.core.CameraSelector
import androidx.camera.core.ImageAnalysis
import androidx.camera.core.ImageProxy
import androidx.camera.core.Preview
import androidx.camera.lifecycle.ProcessCameraProvider
import androidx.camera.view.PreviewView
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.CameraAlt
import androidx.compose.material.icons.rounded.CheckCircle
import androidx.compose.material.icons.rounded.QrCodeScanner
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.Checkbox
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.core.content.ContextCompat
import androidx.lifecycle.compose.LocalLifecycleOwner
import com.google.zxing.BarcodeFormat
import com.google.zxing.BinaryBitmap
import com.google.zxing.DecodeHintType
import com.google.zxing.MultiFormatReader
import com.google.zxing.PlanarYUVLuminanceSource
import com.google.zxing.common.HybridBinarizer
import dev.vundabar.mobile.core.auth.QrPairingCodec
import dev.vundabar.mobile.core.network.dto.ApiKeyScope
import dev.vundabar.mobile.ui.components.ErrorBanner
import dev.vundabar.mobile.ui.components.FocusHighlightDefaults
import dev.vundabar.mobile.ui.components.StatusChip
import dev.vundabar.mobile.ui.components.focusHighlight
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicBoolean
import kotlinx.coroutines.delay

/**
 * M3 dialog allowing a signed-in device to approve another client's QR Quick
 * Connect login via CameraX + ZXing scanning or manual 6-character code entry.
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun QrScanLoginDialog(
    state: SettingsUiState,
    viewModel: SettingsViewModel,
    onDismiss: () -> Unit,
) {
    val qr = state.qrApprove
    val creds = state.credentials
    val isAdmin = creds?.role.equals("admin", ignoreCase = true)

    val isApproving = qr.stage == QrApproveStage.APPROVING

    AlertDialog(
        onDismissRequest = { if (!isApproving) onDismiss() },
        icon = {
            Icon(
                imageVector = if (qr.stage == QrApproveStage.DONE) Icons.Rounded.CheckCircle else Icons.Rounded.QrCodeScanner,
                contentDescription = null,
            )
        },
        title = {
            Text(
                when (qr.stage) {
                    QrApproveStage.SCAN -> "Scan QR code to log in"
                    QrApproveStage.LOOKUP -> "Checking code…"
                    QrApproveStage.CONFIRM, QrApproveStage.APPROVING -> "Approve sign-in"
                    QrApproveStage.DONE -> "Device approved"
                },
            )
        },
        text = {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                qr.error?.let { ErrorBanner(message = it) }

                when (qr.stage) {
                    QrApproveStage.SCAN -> QrScanStageBody(qr, viewModel)
                    QrApproveStage.LOOKUP -> {
                        Column(
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(vertical = 24.dp)
                                .semantics { liveRegion = LiveRegionMode.Polite },
                            horizontalAlignment = Alignment.CenterHorizontally,
                            verticalArrangement = Arrangement.spacedBy(12.dp),
                        ) {
                            CircularProgressIndicator()
                            Text(
                                text = "Looking up pairing request…",
                                style = MaterialTheme.typography.bodyMedium,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                    }
                    QrApproveStage.CONFIRM, QrApproveStage.APPROVING -> {
                        val lookup = qr.lookup
                        if (lookup != null) {
                            Surface(
                                color = MaterialTheme.colorScheme.surfaceContainerHighest,
                                shape = MaterialTheme.shapes.medium,
                                modifier = Modifier.fillMaxWidth(),
                            ) {
                                Column(
                                    modifier = Modifier.padding(12.dp),
                                    verticalArrangement = Arrangement.spacedBy(6.dp),
                                ) {
                                    Row(
                                        verticalAlignment = Alignment.CenterVertically,
                                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                                    ) {
                                        Text(
                                            text = lookup.deviceLabel.ifBlank { "Unknown device" },
                                            style = MaterialTheme.typography.titleSmall,
                                            fontWeight = FontWeight.SemiBold,
                                        )
                                        StatusChip(text = lookup.clientKindLabel)
                                    }
                                    Text(
                                        text = "Account: ${creds?.username ?: "Current user"}",
                                        style = MaterialTheme.typography.bodyMedium,
                                    )
                                    Text(
                                        text = "Code: ${QrPairingCodec.formatCodeDisplay(lookup.userCode)}",
                                        style = MaterialTheme.typography.labelMedium,
                                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                                    )
                                }
                            }
                            Text("Scopes", style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                            FlowRow(
                                horizontalArrangement = Arrangement.spacedBy(6.dp),
                                verticalArrangement = Arrangement.spacedBy(6.dp),
                            ) {
                                StatusChip(text = ApiKeyScope.ReadWatch.wire)
                                StatusChip(text = ApiKeyScope.ReadRead.wire)
                                StatusChip(text = ApiKeyScope.ReadListen.wire)
                                StatusChip(text = ApiKeyScope.WriteProgress.wire)
                                if (isAdmin && qr.includeAdmin) {
                                    StatusChip(text = ApiKeyScope.Admin.wire)
                                }
                            }
                            if (isAdmin) {
                                Row(
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .heightIn(min = 48.dp)
                                        .clip(MaterialTheme.shapes.small)
                                        .toggleable(
                                            value = qr.includeAdmin,
                                            enabled = !isApproving,
                                            role = Role.Checkbox,
                                            onValueChange = viewModel::setQrIncludeAdmin,
                                        )
                                        .padding(horizontal = 4.dp),
                                    verticalAlignment = Alignment.CenterVertically,
                                ) {
                                    Checkbox(
                                        checked = qr.includeAdmin,
                                        onCheckedChange = null,
                                        enabled = !isApproving,
                                    )
                                    Spacer(Modifier.width(8.dp))
                                    Text("Include admin access", style = MaterialTheme.typography.bodyMedium)
                                }
                            }
                            if (creds != null) {
                                Text(
                                    text = buildString {
                                        append("Shares server URLs: ").append(creds.baseUrl)
                                        creds.secondaryBaseUrl?.takeIf { it.isNotBlank() }?.let {
                                            append(" · Secondary: ").append(it)
                                        }
                                    },
                                    style = MaterialTheme.typography.bodySmall,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                )
                            }
                            TextButton(
                                onClick = viewModel::resetQrToScan,
                                enabled = !isApproving,
                                modifier = Modifier
                                    .align(Alignment.Start)
                                    .focusHighlight(FocusHighlightDefaults.ButtonShape),
                            ) { Text("Scan again") }
                        }
                    }
                    QrApproveStage.DONE -> {
                        Text(
                            text = "The requesting device will finish signing in and inherit this server's URL configuration.",
                            style = MaterialTheme.typography.bodyMedium,
                        )
                    }
                }
            }
        },
        confirmButton = {
            when (qr.stage) {
                QrApproveStage.SCAN -> {
                    Button(
                        onClick = viewModel::submitManualQrCode,
                        enabled = qr.manualCode.isNotBlank(),
                    ) { Text("Look up code") }
                }
                QrApproveStage.LOOKUP -> Unit
                QrApproveStage.CONFIRM, QrApproveStage.APPROVING -> {
                    Button(
                        onClick = viewModel::approveQrLogin,
                        enabled = qr.stage != QrApproveStage.APPROVING,
                    ) {
                        if (qr.stage == QrApproveStage.APPROVING) {
                            CircularProgressIndicator(
                                modifier = Modifier.size(16.dp),
                                strokeWidth = 2.dp,
                                color = MaterialTheme.colorScheme.onPrimary,
                            )
                            Spacer(Modifier.width(8.dp))
                            Text("Approving…")
                        } else {
                            Text("Approve")
                        }
                    }
                }
                QrApproveStage.DONE -> {
                    Button(onClick = onDismiss) { Text("Done") }
                }
            }
        },
        dismissButton = {
            if (qr.stage != QrApproveStage.DONE) {
                TextButton(
                    onClick = onDismiss,
                    enabled = !isApproving,
                    modifier = Modifier.focusHighlight(FocusHighlightDefaults.ButtonShape),
                ) { Text("Cancel") }
            }
        },
    )
}

@Composable
private fun QrScanStageBody(
    qr: QrApproveUiState,
    viewModel: SettingsViewModel,
) {
    val context = LocalContext.current
    var hasCameraPermission by remember {
        mutableStateOf(
            ContextCompat.checkSelfPermission(context, Manifest.permission.CAMERA) ==
                PackageManager.PERMISSION_GRANTED,
        )
    }
    var cameraError by remember(qr.scanResetToken) { mutableStateOf<String?>(null) }
    val permissionLauncher = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.RequestPermission(),
    ) { granted ->
        hasCameraPermission = granted
        if (granted) cameraError = null
    }

    if (hasCameraPermission && cameraError == null) {
        QrCameraPreview(
            resetToken = qr.scanResetToken,
            onDecoded = viewModel::lookupQr,
            onError = { cameraError = it },
            modifier = Modifier
                .fillMaxWidth()
                .aspectRatio(1f)
                .clip(RoundedCornerShape(16.dp)),
        )
    } else if (hasCameraPermission && cameraError != null) {
        Surface(
            color = MaterialTheme.colorScheme.surfaceContainerHighest,
            shape = MaterialTheme.shapes.medium,
            modifier = Modifier.fillMaxWidth(),
        ) {
            Column(
                modifier = Modifier.padding(14.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                ErrorBanner(message = cameraError.orEmpty())
                FilledTonalButton(
                    onClick = { cameraError = null },
                    modifier = Modifier.focusHighlight(FocusHighlightDefaults.ButtonShape),
                ) {
                    Text("Retry camera")
                }
            }
        }
    } else {
        Surface(
            color = MaterialTheme.colorScheme.surfaceContainerHighest,
            shape = MaterialTheme.shapes.medium,
            modifier = Modifier.fillMaxWidth(),
        ) {
            Column(
                modifier = Modifier.padding(14.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                Icon(
                    imageVector = Icons.Rounded.CameraAlt,
                    contentDescription = null,
                    tint = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                Text(
                    text = "Grant camera access to scan a QR code, or enter the 6-character code below.",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                FilledTonalButton(
                    onClick = { permissionLauncher.launch(Manifest.permission.CAMERA) },
                    modifier = Modifier.focusHighlight(FocusHighlightDefaults.ButtonShape),
                ) {
                    Text("Allow camera")
                }
            }
        }
    }

    HorizontalDivider()

    OutlinedTextField(
        value = qr.manualCode,
        onValueChange = viewModel::onQrManualCodeChange,
        label = { Text("6-character pairing code") },
        placeholder = { Text("ABC DEF") },
        singleLine = true,
        isError = qr.error != null,
        supportingText = {
            Text(
                if (qr.error != null) {
                    "Check the 6 characters shown on the other device."
                } else {
                    "Enter the code shown below the QR."
                },
            )
        },
        keyboardOptions = KeyboardOptions(
            capitalization = KeyboardCapitalization.Characters,
            imeAction = ImeAction.Done,
        ),
        keyboardActions = KeyboardActions(onDone = { viewModel.submitManualQrCode() }),
        modifier = Modifier.fillMaxWidth(),
    )
}

private class QrCameraHandles {
    var provider: ProcessCameraProvider? = null
    var preview: Preview? = null
    var analysis: ImageAnalysis? = null
}

private class QrFrameBuffers {
    var luminance: ByteArray = ByteArray(0)
    var rowBuffer: ByteArray = ByteArray(0)

    fun ensureLuminance(size: Int): ByteArray {
        if (luminance.size < size) luminance = ByteArray(size)
        return luminance
    }

    fun ensureRow(size: Int): ByteArray {
        if (rowBuffer.size < size) rowBuffer = ByteArray(size)
        return rowBuffer
    }
}

private const val MAX_QR_FRAME_PIXELS = 8L * 1024L * 1024L
private const val QR_RESCAN_COOLDOWN_MS = 2_000L

@Composable
private fun QrCameraPreview(
    resetToken: Int,
    onDecoded: (String) -> Unit,
    onError: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    val context = LocalContext.current
    val lifecycleOwner = LocalLifecycleOwner.current
    val latestOnDecoded by rememberUpdatedState(onDecoded)
    val latestOnError by rememberUpdatedState(onError)
    val decodedOnce = remember { AtomicBoolean(false) }
    val disposed = remember { AtomicBoolean(false) }
    val executor = remember { Executors.newSingleThreadExecutor() }
    val mainExecutor = remember(context) { ContextCompat.getMainExecutor(context) }
    val handles = remember { QrCameraHandles() }
    val frameBuffers = remember { QrFrameBuffers() }

    LaunchedEffect(resetToken) {
        if (resetToken > 0) {
            delay(QR_RESCAN_COOLDOWN_MS)
            decodedOnce.set(false)
        }
    }

    val reader = remember {
        MultiFormatReader().apply {
            setHints(
                mapOf(
                    DecodeHintType.POSSIBLE_FORMATS to listOf(BarcodeFormat.QR_CODE),
                    DecodeHintType.TRY_HARDER to true,
                ),
            )
        }
    }

    DisposableEffect(Unit) {
        onDispose {
            disposed.set(true)
            val prevPreview = handles.preview
            val prevAnalysis = handles.analysis
            handles.preview = null
            handles.analysis = null
            val toUnbind = listOfNotNull(prevPreview, prevAnalysis).toTypedArray()
            if (toUnbind.isNotEmpty()) {
                runCatching { handles.provider?.unbind(*toUnbind) }
            }
            handles.provider = null
            executor.shutdownNow()
        }
    }

    Box(modifier = modifier) {
        AndroidView(
            modifier = Modifier
                .fillMaxSize()
                .semantics { contentDescription = "Camera preview for scanning a Vundabar QR code" },
            factory = { ctx ->
                val previewView = PreviewView(ctx).apply {
                    scaleType = PreviewView.ScaleType.FILL_CENTER
                    contentDescription = "Camera preview for scanning a Vundabar QR code"
                }
                val future = ProcessCameraProvider.getInstance(ctx)
                future.addListener(
                    {
                        if (disposed.get()) return@addListener
                        val provider = try {
                            future.get()
                        } catch (_: Exception) {
                            if (!disposed.get()) {
                                latestOnError("Could not start the camera preview. Enter the 6-character code below.")
                            }
                            return@addListener
                        }
                        if (disposed.get()) return@addListener
                        val preview = Preview.Builder().build().also {
                            it.surfaceProvider = previewView.surfaceProvider
                        }
                        val analysis = ImageAnalysis.Builder()
                            .setBackpressureStrategy(ImageAnalysis.STRATEGY_KEEP_ONLY_LATEST)
                            .build()
                            .also { useCase ->
                                useCase.setAnalyzer(executor) { image ->
                                    try {
                                        if (disposed.get() || decodedOnce.get()) return@setAnalyzer
                                        val text = decodeQrFrame(image, reader, frameBuffers) ?: return@setAnalyzer
                                        if (QrPairingCodec.parse(text) != null && decodedOnce.compareAndSet(false, true)) {
                                            mainExecutor.execute {
                                                if (!disposed.get()) latestOnDecoded(text)
                                            }
                                        }
                                    } finally {
                                        image.close()
                                    }
                                }
                            }
                        if (disposed.get()) return@addListener
                        val oldToUnbind = listOfNotNull(handles.preview, handles.analysis).toTypedArray()
                        if (oldToUnbind.isNotEmpty()) {
                            runCatching { provider.unbind(*oldToUnbind) }
                        }
                        handles.provider = provider
                        handles.preview = preview
                        handles.analysis = analysis
                        try {
                            provider.bindToLifecycle(
                                lifecycleOwner,
                                CameraSelector.DEFAULT_BACK_CAMERA,
                                preview,
                                analysis,
                            )
                        } catch (_: Exception) {
                            if (!disposed.get()) {
                                latestOnError("Could not bind the back camera. Enter the 6-character code below.")
                            }
                        }
                    },
                    mainExecutor,
                )
                previewView
            },
        )
        Surface(
            color = androidx.compose.ui.graphics.Color.Transparent,
            border = BorderStroke(2.dp, MaterialTheme.colorScheme.primary),
            shape = RoundedCornerShape(16.dp),
            modifier = Modifier
                .size(180.dp)
                .align(Alignment.Center),
        ) {}
    }
}

private fun decodeQrFrame(
    image: ImageProxy,
    reader: MultiFormatReader,
    buffers: QrFrameBuffers,
): String? {
    val plane = image.planes.firstOrNull() ?: return null
    val buffer = plane.buffer
    val width = image.width
    val height = image.height
    val rowStride = plane.rowStride
    val pixelStride = plane.pixelStride
    if (width <= 0 || height <= 0 || rowStride <= 0 || pixelStride <= 0) return null
    val pixelCount = width.toLong() * height.toLong()
    if (pixelCount <= 0L || pixelCount > MAX_QR_FRAME_PIXELS) return null
    val needed = pixelCount.toInt()

    val luminance = buffers.ensureLuminance(needed)
    val duplicate = buffer.duplicate()
    duplicate.rewind()
    if (rowStride == width && pixelStride == 1 && duplicate.remaining() >= needed) {
        duplicate.get(luminance, 0, needed)
    } else {
        val rowBuffer = buffers.ensureRow(rowStride)
        for (row in 0 until height) {
            val bytesToRead = minOf(rowStride, duplicate.remaining())
            if (bytesToRead <= 0) break
            duplicate.get(rowBuffer, 0, bytesToRead)
            val dstOffset = row * width
            for (col in 0 until width) {
                val srcIndex = col * pixelStride
                if (srcIndex < bytesToRead) {
                    luminance[dstOffset + col] = rowBuffer[srcIndex]
                }
            }
        }
    }

    val source = PlanarYUVLuminanceSource(
        luminance,
        width,
        height,
        0,
        0,
        width,
        height,
        false,
    )
    return try {
        reader.decodeWithState(BinaryBitmap(HybridBinarizer(source)))?.text
    } catch (_: Exception) {
        null
    } finally {
        reader.reset()
    }
}
