package dev.vundabar.mobile.feature.watch.player

import android.content.Context
import androidx.lifecycle.SavedStateHandle
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import dagger.hilt.android.lifecycle.HiltViewModel
import dagger.hilt.android.qualifiers.ApplicationContext
import dev.vundabar.mobile.core.auth.ServerCredentials
import dev.vundabar.mobile.core.auth.ServerCredentialsStore
import dev.vundabar.mobile.core.network.ApiException
import dev.vundabar.mobile.core.network.VundabarApi
import dev.vundabar.mobile.core.network.dto.PlaybackInfo
import dev.vundabar.mobile.core.network.dto.PlaybackInfoRequest
import dev.vundabar.mobile.core.network.dto.PlaybackTier
import dev.vundabar.mobile.core.network.dto.SubtitleTrackDto
import dev.vundabar.mobile.core.network.dto.TrickplayManifestDto
import dev.vundabar.mobile.core.network.dto.WatchItemDetail
import dev.vundabar.mobile.core.sync.OfflineStore
import dev.vundabar.mobile.core.sync.ProgressBatchPolicy
import dev.vundabar.mobile.core.sync.ProgressReconciler
import dev.vundabar.mobile.core.sync.ProgressResolution
import dev.vundabar.mobile.core.sync.ProgressSyncManager
import dev.vundabar.mobile.core.sync.QueuedProgressCodec
import dev.vundabar.mobile.core.sync.SyncDecision
import dev.vundabar.mobile.core.sync.SyncSpace
import dev.vundabar.mobile.core.sync.WatchDownloadManager
import dev.vundabar.mobile.ui.theme.AppearanceStore
import dev.vundabar.mobile.ui.theme.AudioDecodePreference
import dev.vundabar.mobile.ui.theme.PlayerOrientationMode
import javax.inject.Inject
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

data class PlayerUiState(
    val loading: Boolean = true,
    val error: String? = null,
    val detail: WatchItemDetail? = null,
    val playback: PlaybackInfo? = null,
    val localFilePath: String? = null,
    val trickplay: TrickplayManifestDto? = null,
    val selectedAudioIndex: Int? = null,
    val selectedSubtitle: SubtitleTrackDto? = null,
    /** Initial/resume absolute position for the current playback plan. */
    val startPositionMs: Long = 0L,
    /** Non-zero when the current HLS playlist started mid-file on the server. */
    val hlsStartMs: Long = 0L,
    val authHeaders: Map<String, String> = emptyMap(),
    val credentials: ServerCredentials? = null,
    val baseUrl: String = "",
    val tierLabel: String = "",
    val fallbackRung: PlaybackFallbackRung = PlaybackFallbackRung.DirectPlayHw,
    val qualityCap: PlayerQualityCap = PlayerQualityCap.Original,
    val audioDecodePreference: AudioDecodePreference = AudioDecodePreference.Auto,
    val audioNightMode: Boolean = false,
    val subtitlePrefs: SubtitlePrefs = SubtitlePrefs(),
    val playbackSpeed: Float = 1.0f,
    val aspectMode: PlayerAspectMode = PlayerAspectMode.Fit,
    val orientationMode: PlayerOrientationMode = PlayerOrientationMode.Landscape,
    val showStats: Boolean = false,
    val message: String? = null,
    val ended: Boolean = false,
    /** Increments whenever the player must reload its media source cleanly. */
    val loadGeneration: Int = 0,
) {
    val isOfflinePlayback: Boolean get() = !localFilePath.isNullOrBlank()
    val preferSoftwareDecode: Boolean
        get() = fallbackRung == PlaybackFallbackRung.DirectPlaySw || fallbackRung == PlaybackFallbackRung.HlsSwTranscode
}

/**
 * NativeMaxxing Watch playback coordinator:
 * - Probes hardware/OS codecs, containers, multi-audio & HDR via [DeviceMediaCapabilities]
 * - Checks [WatchDownloadManager] for a completed local offline file before hitting the network
 * - Drives HLS `/heartbeat` every 15s and cleans up superseded sessions
 * - Walks the deterministic fallback ladder on decoder/network errors
 * - Fetches Trickplay sprite manifests and protects resume progress against 0ms error wipes
 */
@HiltViewModel
class PlayerViewModel @Inject constructor(
    savedStateHandle: SavedStateHandle,
    @ApplicationContext private val context: Context,
    private val api: VundabarApi,
    private val credentialsStore: ServerCredentialsStore,
    private val sync: ProgressSyncManager,
    private val offlineStore: OfflineStore,
    private val watchDownloads: WatchDownloadManager,
    private val appearance: AppearanceStore,
    private val subtitlePrefsStore: SubtitlePrefsStore,
) : ViewModel() {
    val itemId: Long = savedStateHandle.get<Long>("itemId") ?: 0L

    private val _state = MutableStateFlow(PlayerUiState())
    val state: StateFlow<PlayerUiState> = _state.asStateFlow()

    private val _serverSeekEvents = MutableSharedFlow<Long>(extraBufferCapacity = 4)
    val serverSeekEvents: SharedFlow<Long> = _serverSeekEvents.asSharedFlow()

    private var lastReportedPositionMs: Long = -1L
    private var lastReportedAtMs: Long = 0L
    private var lastKnownGoodPositionMs: Long = 0L
    private var hadPlaybackError: Boolean = false
    private var heartbeatJob: Job? = null
    private var planJob: Job? = null
    private var trickplayJob: Job? = null
    private var activeSessionId: String? = null
    /** Cached device codec/HDR/passthrough snapshot (probed once off the main thread). */
    private val deviceCapabilities: DeviceCapabilities by lazy {
        DeviceMediaCapabilities.probe(context)
    }
    /** True once the user picked a subtitle (including Off) in this player. */
    private var subtitleChoiceExplicit: Boolean = false

    init {
        viewModelScope.launch {
            appearance.state.collect { prefs ->
                _state.value = _state.value.copy(
                    audioDecodePreference = prefs.audioDecodePreference,
                    audioNightMode = prefs.audioNightMode,
                    orientationMode = prefs.playerOrientationMode,
                )
            }
        }
        viewModelScope.launch {
            sync.resolutions.collect { resolution ->
                if (resolution is ProgressResolution.WatchServerOverwrote && resolution.entryId == itemId) {
                    val duration = resolution.progress.durationMs.takeIf { it > 0L }
                        ?: _state.value.playback?.durationMs
                        ?: _state.value.detail?.item?.durationMs
                        ?: 0L
                    val targetMs = if (duration > 0L) {
                        resolution.progress.positionMs.coerceIn(0L, duration)
                    } else {
                        resolution.progress.positionMs.coerceAtLeast(0L)
                    }
                    lastReportedPositionMs = targetMs
                    lastReportedAtMs = System.currentTimeMillis()
                    lastKnownGoodPositionMs = targetMs
                    hadPlaybackError = false
                    val isEnded = resolution.progress.watched || (duration > 0L && targetMs >= duration)
                    _state.value = _state.value.copy(
                        startPositionMs = targetMs,
                        ended = isEnded,
                    )
                    _serverSeekEvents.tryEmit(targetMs)
                }
            }
        }
        load()
    }

    fun load() {
        planJob?.cancel()
        trickplayJob?.cancel()
        _state.value = _state.value.copy(loading = true, error = null, message = null)
        hadPlaybackError = false
        subtitleChoiceExplicit = false
        planJob = viewModelScope.launch {
            val creds = credentialsStore.current()
            val localFile = runCatching { watchDownloads.localPlayableFile(itemId) }.getOrNull()
            if (!isActive) return@launch
            val detail = runCatching { api.watchItem(itemId) }.getOrNull()
            if (!isActive) return@launch
            val serverProgress = detail?.item?.progress
            val pendingEntry = runCatching { offlineStore.latestQueuedWatchEntry(itemId) }.getOrNull()
            val pending = pendingEntry?.let { QueuedProgressCodec.decodeWatch(it.payloadJson) }
            val pendingIsNewer = pendingEntry != null && pending != null &&
                ProgressReconciler.decide(
                    queuedAtMs = pendingEntry.queuedAt,
                    serverUpdatedAtMs = serverProgress?.updatedAt ?: 0L,
                ) == SyncDecision.PostQueued
            if (pendingEntry != null && pending != null && !pendingIsNewer) {
                runCatching {
                    offlineStore.removePendingIfNotNewer(SyncSpace.Watch, itemId, pendingEntry.queuedAt)
                    sync.refreshPendingCount()
                }
            }
            val effectiveDuration = (if (pendingIsNewer) pending.durationMs else null)
                ?.takeIf { it > 0L }
                ?: serverProgress?.durationMs?.takeIf { it > 0L }
                ?: detail?.item?.durationMs
                ?: 0L
            val effectiveWatched = if (pendingIsNewer) pending.watched == true else serverProgress?.watched == true
            val effectivePosition = (if (pendingIsNewer) pending.positionMs else serverProgress?.positionMs) ?: 0L
            val effectivePct = if (effectiveDuration > 0L) {
                (effectivePosition.toDouble() / effectiveDuration.toDouble()) * 100.0
            } else {
                detail?.item?.progressPct ?: 0.0
            }
            val resumeAt = if (!effectiveWatched && effectivePosition > 5_000L && effectivePct < 95.0) {
                effectivePosition
            } else {
                0L
            }
            lastKnownGoodPositionMs = resumeAt
            lastReportedPositionMs = resumeAt
            lastReportedAtMs = System.currentTimeMillis()

            if (localFile != null) {
                stopActiveSession()
                val offlinePlan = PlaybackInfo(
                    itemId = itemId,
                    mediaFileId = detail?.mediaFile?.id ?: 0L,
                    tier = PlaybackTier.DirectPlay,
                    reason = "Playing downloaded offline file",
                    durationMs = detail?.item?.durationMs ?: 0L,
                    chapters = detail?.chapters.orEmpty(),
                    segments = detail?.segments.orEmpty(),
                )
                _state.value = _state.value.copy(
                    loading = false,
                    error = null,
                    detail = detail,
                    playback = offlinePlan,
                    localFilePath = localFile.absolutePath,
                    startPositionMs = resumeAt,
                    hlsStartMs = 0L,
                    authHeaders = PlayerMediaFactory.authHeaders(creds),
                    credentials = creds,
                    baseUrl = creds?.baseUrl.orEmpty(),
                    tierLabel = "Offline · Direct Play",
                    fallbackRung = PlaybackFallbackRung.DirectPlayHw,
                    ended = false,
                    loadGeneration = _state.value.loadGeneration + 1,
                )
                fetchTrickplayAsync()
                return@launch
            }

            try {
                val plan = requestPlan(
                    startPositionMs = resumeAt,
                    audioIndex = null,
                    subtitleIndex = null,
                    rung = PlaybackFallbackRung.DirectPlayHw,
                    qualityCap = _state.value.qualityCap,
                )
                if (!isActive) return@launch
                applyNewPlan(plan, detail, creds, resumeAt, PlaybackFallbackRung.DirectPlayHw, null)
                fetchTrickplayAsync()
            } catch (e: ApiException) {
                if (!isActive) return@launch
                _state.value = _state.value.copy(
                    loading = false,
                    error = e.userMessage(),
                    authHeaders = PlayerMediaFactory.authHeaders(creds),
                    credentials = creds,
                    baseUrl = creds?.baseUrl.orEmpty(),
                )
            }
        }
    }

    /** Switch audio stream; on Direct Play this switches natively without restarting the stream. */
    fun chooseAudio(streamIndex: Int?, atPositionMs: Long) {
        val current = _state.value
        val plan = current.playback ?: return
        if (current.selectedAudioIndex == streamIndex) return
        if (plan.tier == PlaybackTier.DirectPlay || current.isOfflinePlayback) {
            planJob?.cancel()
            _state.value = current.copy(selectedAudioIndex = streamIndex, message = null)
            return
        }
        planJob?.cancel()
        _state.value = current.copy(message = "Switching audio…")
        planJob = viewModelScope.launch {
            try {
                val next = requestPlan(
                    startPositionMs = atPositionMs,
                    audioIndex = streamIndex,
                    subtitleIndex = current.selectedSubtitle?.index,
                    rung = current.fallbackRung,
                    qualityCap = current.qualityCap,
                )
                if (!isActive) return@launch
                applyNewPlan(next, current.detail, current.credentials, atPositionMs, current.fallbackRung, current.selectedSubtitle)
            } catch (e: ApiException) {
                if (!isActive) return@launch
                _state.value = _state.value.copy(message = e.userMessage())
            }
        }
    }

    /**
     * Pick a side-loaded WebVTT/ASS subtitle track, or null for off.
     * Text tracks switch locally; image-based tracks require a server burn-in
     * plan (and leaving one requires renegotiating the stream).
     */
    fun chooseSubtitle(subtitle: SubtitleTrackDto?, atPositionMs: Long) {
        val current = _state.value
        if (current.selectedSubtitle == subtitle) return
        subtitleChoiceExplicit = true
        val plan = current.playback
        val needsServerPlan = plan != null && !current.isOfflinePlayback &&
            PlayerMediaFactory.requiresBurnInPlanChange(current.selectedSubtitle, subtitle)
        if (!needsServerPlan) {
            planJob?.cancel()
            _state.value = current.copy(selectedSubtitle = subtitle, message = null)
            return
        }
        planJob?.cancel()
        _state.value = current.copy(message = "Switching subtitles…")
        planJob = viewModelScope.launch {
            try {
                val next = requestPlan(
                    startPositionMs = atPositionMs,
                    audioIndex = current.selectedAudioIndex,
                    subtitleIndex = subtitle?.index ?: PlayerMediaFactory.SUBTITLE_OFF_INDEX,
                    rung = current.fallbackRung,
                    qualityCap = current.qualityCap,
                )
                if (!isActive) return@launch
                applyNewPlan(next, current.detail, current.credentials, atPositionMs, current.fallbackRung, subtitle)
            } catch (e: ApiException) {
                if (!isActive) return@launch
                _state.value = _state.value.copy(message = e.userMessage())
            }
        }
    }

    /** Change manual quality cap (`Original / 1080p / 720p / 480p`) at the current position. */
    fun setQualityCap(cap: PlayerQualityCap, atPositionMs: Long) {
        val current = _state.value
        if (current.qualityCap == cap || current.isOfflinePlayback) return
        planJob?.cancel()
        _state.value = current.copy(qualityCap = cap, message = "Switching quality to ${cap.label}…")
        planJob = viewModelScope.launch {
            try {
                val rung = if (cap == PlayerQualityCap.Original) PlaybackFallbackRung.DirectPlayHw else PlaybackFallbackRung.HlsHwTranscode
                val next = requestPlan(
                    startPositionMs = atPositionMs,
                    audioIndex = current.selectedAudioIndex,
                    subtitleIndex = current.selectedSubtitle?.index,
                    rung = rung,
                    qualityCap = cap,
                )
                if (!isActive) return@launch
                applyNewPlan(next, current.detail, current.credentials, atPositionMs, rung, current.selectedSubtitle)
            } catch (e: ApiException) {
                if (!isActive) return@launch
                _state.value = _state.value.copy(message = e.userMessage())
            }
        }
    }

    fun setPlaybackSpeed(speed: Float) {
        _state.value = _state.value.copy(playbackSpeed = speed.coerceIn(0.5f, 2.0f))
    }

    /** Persist audio decode preference and renegotiate online playback if active. */
    fun setAudioDecodePreference(pref: AudioDecodePreference, atPositionMs: Long) {
        val current = _state.value
        if (current.audioDecodePreference == pref) return
        appearance.setAudioDecodePreference(pref)
        if (current.playback == null || current.isOfflinePlayback) {
            _state.value = current.copy(audioDecodePreference = pref)
            return
        }
        planJob?.cancel()
        _state.value = current.copy(audioDecodePreference = pref, message = "Updating audio decode…")
        planJob = viewModelScope.launch {
            try {
                val next = requestPlan(
                    startPositionMs = atPositionMs,
                    audioIndex = current.selectedAudioIndex,
                    subtitleIndex = current.selectedSubtitle?.index,
                    rung = current.fallbackRung,
                    qualityCap = current.qualityCap,
                )
                if (!isActive) return@launch
                applyNewPlan(next, current.detail, current.credentials, atPositionMs, current.fallbackRung, current.selectedSubtitle)
            } catch (e: ApiException) {
                if (!isActive) return@launch
                _state.value = _state.value.copy(message = e.userMessage())
            }
        }
    }

    /** Persist audio night mode (DRC) and renegotiate online playback if active. */
    fun setAudioNightMode(enabled: Boolean, atPositionMs: Long) {
        val current = _state.value
        if (current.audioNightMode == enabled) return
        appearance.setAudioNightMode(enabled)
        if (current.playback == null || current.isOfflinePlayback) {
            _state.value = current.copy(audioNightMode = enabled)
            return
        }
        planJob?.cancel()
        _state.value = current.copy(audioNightMode = enabled, message = if (enabled) "Enabling night mode…" else "Disabling night mode…")
        planJob = viewModelScope.launch {
            try {
                val next = requestPlan(
                    startPositionMs = atPositionMs,
                    audioIndex = current.selectedAudioIndex,
                    subtitleIndex = current.selectedSubtitle?.index,
                    rung = current.fallbackRung,
                    qualityCap = current.qualityCap,
                )
                if (!isActive) return@launch
                applyNewPlan(next, current.detail, current.credentials, atPositionMs, current.fallbackRung, current.selectedSubtitle)
            } catch (e: ApiException) {
                if (!isActive) return@launch
                _state.value = _state.value.copy(message = e.userMessage())
            }
        }
    }

    fun cycleAspectMode() {
        _state.value = _state.value.copy(aspectMode = _state.value.aspectMode.next())
    }

    fun toggleOrientationMode() {
        val next = _state.value.orientationMode.toggled()
        appearance.setPlayerOrientationMode(next)
        _state.value = _state.value.copy(orientationMode = next)
    }

    fun toggleStats() {
        _state.value = _state.value.copy(showStats = !_state.value.showStats)
    }

    /**
     * Handle a decoder/network playback failure by stepping to the next rung on
     * the deterministic fallback ladder. Returns `true` if a recovery attempt was
     * started, or `false` if the ladder is exhausted.
     */
    fun onPlaybackFailure(atPositionMs: Long, errorMessage: String): Boolean {
        hadPlaybackError = true
        val current = _state.value
        val nextRung = PlayerMediaFactory.nextFallbackRung(current.fallbackRung, current.isOfflinePlayback)
            ?: return false
        val resumeAt = atPositionMs.takeIf { it > 0L } ?: lastKnownGoodPositionMs
        if (current.isOfflinePlayback || nextRung == PlaybackFallbackRung.DirectPlaySw) {
            planJob?.cancel()
            _state.value = current.copy(
                fallbackRung = nextRung,
                startPositionMs = resumeAt,
                tierLabel = nextRung.label,
                message = "Switched to ${nextRung.label}",
                loadGeneration = current.loadGeneration + 1,
            )
            return true
        }
        planJob?.cancel()
        planJob = viewModelScope.launch {
            _state.value = _state.value.copy(message = "Falling back to ${nextRung.label}…")
            try {
                val next = requestPlan(
                    startPositionMs = resumeAt,
                    audioIndex = current.selectedAudioIndex,
                    subtitleIndex = current.selectedSubtitle?.index,
                    rung = nextRung,
                    qualityCap = current.qualityCap,
                )
                if (!isActive) return@launch
                applyNewPlan(next, current.detail, current.credentials, resumeAt, nextRung, current.selectedSubtitle)
                _state.value = _state.value.copy(message = "Recovered with ${nextRung.label}")
            } catch (_: ApiException) {
                if (!isActive) return@launch
                _state.value = _state.value.copy(message = errorMessage)
            }
        }
        return true
    }

    /** Called by the player whenever playhead advances normally without error. */
    fun noteHealthyPosition(absolutePositionMs: Long) {
        if (absolutePositionMs > 0L) {
            lastKnownGoodPositionMs = absolutePositionMs
            hadPlaybackError = false
        }
    }

    /** Throttled progress report (strictly every 15s while playing, and forced on pause/seek/exit). */
    fun reportProgress(positionMs: Long, durationMs: Long, force: Boolean = false) {
        if (!PlayerMediaFactory.shouldReportProgress(positionMs, durationMs, hadPlaybackError, lastKnownGoodPositionMs)) {
            return
        }
        val now = System.currentTimeMillis()
        if (!ProgressBatchPolicy.shouldFlushWatch(nowMs = now, lastFlushAtMs = lastReportedAtMs, force = force)) {
            return
        }
        if (!force && positionMs == lastReportedPositionMs) return
        lastReportedPositionMs = positionMs
        lastReportedAtMs = now
        sync.submitWatchProgressAsync(itemId, positionMs, durationMs, watched = null)
    }

    /** Playback reached the end: mark watched and offer the next episode. */
    fun reportEnded(positionMs: Long, durationMs: Long) {
        if (_state.value.ended || durationMs <= 0L) return
        _state.value = _state.value.copy(ended = true)
        lastReportedPositionMs = durationMs
        lastReportedAtMs = System.currentTimeMillis()
        sync.submitWatchProgressAsync(itemId, durationMs, durationMs, watched = true)
    }

    fun clearMessage() {
        _state.value = _state.value.copy(message = null)
    }

    fun dismissEnded() {
        _state.value = _state.value.copy(ended = false)
    }

    /** Best-effort HLS session cleanup when leaving the player. */
    fun stopSession() {
        stopActiveSession()
    }

    override fun onCleared() {
        planJob?.cancel()
        trickplayJob?.cancel()
        stopActiveSession()
        super.onCleared()
    }

    private suspend fun requestPlan(
        startPositionMs: Long,
        audioIndex: Int?,
        subtitleIndex: Int?,
        rung: PlaybackFallbackRung,
        qualityCap: PlayerQualityCap,
    ): PlaybackInfo {
        val forceTranscode = rung == PlaybackFallbackRung.HlsHwTranscode || rung == PlaybackFallbackRung.HlsSwTranscode
        val forceSoftware = rung == PlaybackFallbackRung.HlsSwTranscode
        val caps = withContext(Dispatchers.Default) { deviceCapabilities }
        val containers = if (rung == PlaybackFallbackRung.HlsRemux) {
            listOf("mp4") // force server remux out of MKV
        } else {
            caps.containers
        }
        val audioPrefs = appearance.state.value
        return api.playbackInfo(
            itemId,
            PlaybackInfoRequest(
                audioStreamIndex = audioIndex,
                subtitleStreamIndex = subtitleIndex,
                startPositionMs = startPositionMs.takeIf { it > 0L },
                maxHeight = qualityCap.maxHeight,
                supportedVideoCodecs = caps.videoCodecs,
                supportedAudioCodecs = caps.audioCodecs,
                supportedContainers = containers,
                supportsMultiAudioDirect = caps.supportsMultiAudioDirect,
                supportedHdrFormats = caps.hdrFormats,
                supportedDvProfiles = caps.dvProfiles.takeIf { it.isNotEmpty() },
                audioPassthroughCodecs = caps.audioPassthroughCodecs.takeIf { it.isNotEmpty() },
                maxAudioChannels = caps.maxAudioChannels,
                supportsDvHdr10Fallback = true,
                deviceClass = caps.deviceClass,
                audioDecodePreference = audioPrefs.audioDecodePreference.wire,
                audioNightMode = audioPrefs.audioNightMode,
                forceTranscode = forceTranscode.takeIf { it },
                forceSoftwareTranscode = forceSoftware.takeIf { it },
            ),
        )
    }

    private fun applyNewPlan(
        plan: PlaybackInfo,
        detail: WatchItemDetail?,
        creds: ServerCredentials?,
        resumeAt: Long,
        rung: PlaybackFallbackRung,
        keepSubtitle: SubtitleTrackDto?,
    ) {
        val newSessionId = plan.sessionId ?: plan.hls?.sessionId
        if (activeSessionId != null && activeSessionId != newSessionId) {
            stopActiveSession()
        }
        activeSessionId = newSessionId
        startHeartbeatIfNeeded(newSessionId)

        val resolvedSub = if (subtitleChoiceExplicit) {
            keepSubtitle?.let { sel ->
                plan.subtitleTracks.firstOrNull { it.index == sel.index }
            }
        } else {
            PlayerMediaFactory.defaultSubtitle(plan, subtitlePrefsStore.current())
        }

        _state.value = _state.value.copy(
            loading = false,
            error = null,
            detail = detail,
            playback = plan,
            localFilePath = null,
            selectedAudioIndex = plan.selectedAudioIndex,
            selectedSubtitle = resolvedSub,
            subtitlePrefs = subtitlePrefsStore.current(),
            startPositionMs = resumeAt,
            hlsStartMs = plan.hlsStartMs ?: 0L,
            authHeaders = PlayerMediaFactory.authHeaders(creds),
            credentials = creds,
            baseUrl = creds?.baseUrl.orEmpty(),
            tierLabel = plan.tier.label,
            fallbackRung = rung,
            ended = false,
            message = null,
            loadGeneration = _state.value.loadGeneration + 1,
        )
    }

    private fun startHeartbeatIfNeeded(sessionId: String?) {
        heartbeatJob?.cancel()
        if (sessionId.isNullOrBlank()) return
        heartbeatJob = viewModelScope.launch {
            while (isActive) {
                delay(15_000L)
                runCatching { api.heartbeatPlaybackSession(sessionId) }
            }
        }
    }

    private fun stopActiveSession() {
        heartbeatJob?.cancel()
        heartbeatJob = null
        val sid = activeSessionId
        activeSessionId = null
        if (!sid.isNullOrBlank()) {
            viewModelScope.launch { runCatching { api.stopPlaybackSession(sid) } }
        }
    }

    private fun fetchTrickplayAsync() {
        trickplayJob?.cancel()
        trickplayJob = viewModelScope.launch {
            runCatching { api.trickplay(itemId) }
                .onSuccess { manifest ->
                    if (!isActive) return@onSuccess
                    if (manifest.available && manifest.tiles.isNotEmpty()) {
                        _state.value = _state.value.copy(trickplay = manifest)
                    }
                }
        }
    }
}
