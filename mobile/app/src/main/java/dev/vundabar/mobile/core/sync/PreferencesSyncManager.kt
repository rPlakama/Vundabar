package dev.vundabar.mobile.core.sync

import android.content.Context
import android.content.SharedPreferences
import android.util.Log
import dagger.hilt.android.qualifiers.ApplicationContext
import dev.vundabar.mobile.core.auth.ServerCredentialsStore
import dev.vundabar.mobile.core.network.ConnectivityMonitor
import dev.vundabar.mobile.core.network.VundabarApi
import dev.vundabar.mobile.core.network.dto.PatchField
import dev.vundabar.mobile.core.network.dto.PlaybackPreferencesPatchDto
import dev.vundabar.mobile.core.network.dto.SubtitleStylePreferencesPatchDto
import dev.vundabar.mobile.core.network.dto.ThemeMode
import dev.vundabar.mobile.core.network.dto.ThemePreferencesPatchDto
import dev.vundabar.mobile.core.network.dto.UserPreferencesDto
import dev.vundabar.mobile.core.network.dto.UserPreferencesPatchDto
import dev.vundabar.mobile.core.network.dto.normalizeAccentHex
import dev.vundabar.mobile.core.network.dto.normalizePreferenceTag
import dev.vundabar.mobile.feature.watch.player.SubtitleBackground
import dev.vundabar.mobile.feature.watch.player.SubtitleEdgeStyle
import dev.vundabar.mobile.feature.watch.player.SubtitleFontFamily
import dev.vundabar.mobile.feature.watch.player.SubtitlePrefs
import dev.vundabar.mobile.feature.watch.player.SubtitlePrefsStore
import dev.vundabar.mobile.feature.watch.player.SubtitleSelectionMode
import dev.vundabar.mobile.feature.watch.player.SubtitleStyleMode
import dev.vundabar.mobile.feature.watch.player.SubtitleTextColor
import dev.vundabar.mobile.feature.watch.player.SubtitleTextSize
import dev.vundabar.mobile.ui.theme.AppLanguage
import dev.vundabar.mobile.ui.theme.AppThemeMode
import dev.vundabar.mobile.ui.theme.AppearancePrefs
import dev.vundabar.mobile.ui.theme.AppearanceStore
import java.io.IOException
import java.util.concurrent.atomic.AtomicLong
import javax.inject.Inject
import javax.inject.Singleton
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancelChildren
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.serialization.SerializationException

/**
 * Synchronizes per-account preferences with `GET|PATCH /api/v1/account/preferences`.
 *
 * - Persists `etag`, `base_revision`, and unsent `dirtyPatch` in private SharedPreferences.
 * - Debounces local edits by 400 ms before uploading.
 * - Uses `If-None-Match` (`304`) on pull and `If-Match` + `base_revision` on patch.
 * - On `409 Conflict`, fetches the latest server snapshot, applies non-conflicting
 *   fields silently, rebases the local patch, and replays once.
 * - Offline edits stay durable in `dirtyPatch` and flush automatically on reconnect.
 * - Device-local fields (`audioDecodePreference`, `audioNightMode`, `playerOrientationMode`)
 *   are never uploaded or overwritten by remote snapshots.
 */
@Singleton
class PreferencesSyncManager @Inject constructor(
    @ApplicationContext context: Context,
    private val api: VundabarApi,
    private val credentials: ServerCredentialsStore,
    private val connectivity: ConnectivityMonitor,
    private val appearanceStore: AppearanceStore,
    private val subtitlePrefsStore: SubtitlePrefsStore,
) {
    private val sp: SharedPreferences = context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val networkMutex = Mutex()
    private val stateLock = Any()
    private val generation = AtomicLong(0L)

    private var etag: String? = null
    private var baseRevision: Long? = null
    private var dirtyPatch: UserPreferencesPatchDto = UserPreferencesPatchDto.Empty
    private var pendingWhileInFlight: UserPreferencesPatchDto = UserPreferencesPatchDto.Empty
    private var inFlightPatch: UserPreferencesPatchDto = UserPreferencesPatchDto.Empty
    private var debounceJob: Job? = null

    private val _lastSyncedRevision = MutableStateFlow(0L)
    val lastSyncedRevision: StateFlow<Long> = _lastSyncedRevision.asStateFlow()

    private val _hasPendingChanges = MutableStateFlow(false)
    val hasPendingChanges: StateFlow<Boolean> = _hasPendingChanges.asStateFlow()

    private val _syncing = MutableStateFlow(false)
    val syncing: StateFlow<Boolean> = _syncing.asStateFlow()

    init {
        synchronized(stateLock) {
            etag = sp.getString(KEY_ETAG, null)?.takeIf { it.isNotBlank() }
            baseRevision = if (sp.getBoolean(KEY_HAS_REVISION, false)) {
                sp.getLong(KEY_BASE_REVISION, 0L)
            } else {
                null
            }
            dirtyPatch = sp.getString(KEY_DIRTY_PATCH, null)
                ?.let(UserPreferencesPatchDto::decodeFromJsonString)
                ?: UserPreferencesPatchDto.Empty
            _lastSyncedRevision.value = baseRevision ?: 0L
            _hasPendingChanges.value = !dirtyPatch.isEmpty()
        }
        scope.launch {
            appearanceStore.localChanges.collect { (prev, next) ->
                val delta = diffAppearance(prev, next)
                if (!delta.isEmpty()) enqueueLocalPatch(delta)
            }
        }
        scope.launch {
            subtitlePrefsStore.localChanges.collect { (prev, next) ->
                val delta = diffSubtitles(prev, next)
                if (!delta.isEmpty()) enqueueLocalPatch(delta)
            }
        }
    }

    /** Pull remote preferences or flush pending local edits first. */
    suspend fun pullAndFlush() {
        val startGen = generation.get()
        if (!hasActiveCredential()) return
        networkMutex.withLock {
            if (startGen != generation.get() || !hasActiveCredential()) return
            _syncing.value = true
            try {
                val hasDirty = synchronized(stateLock) { !dirtyPatch.isEmpty() }
                if (hasDirty) {
                    flushLocked(startGen)
                } else {
                    pullLocked(startGen, conditional = true)
                }
            } finally {
                if (startGen == generation.get()) {
                    _syncing.value = false
                }
            }
        }
    }

    /** Wipe cached sync metadata and pending patch (sign-out / switch-server). */
    fun clearSyncState() {
        generation.incrementAndGet()
        synchronized(stateLock) {
            debounceJob?.cancel()
            debounceJob = null
            etag = null
            baseRevision = null
            dirtyPatch = UserPreferencesPatchDto.Empty
            pendingWhileInFlight = UserPreferencesPatchDto.Empty
            inFlightPatch = UserPreferencesPatchDto.Empty
            sp.edit().clear().apply()
        }
        scope.coroutineContext.cancelChildren()
        restartLocalCollectors()
        _lastSyncedRevision.value = 0L
        _hasPendingChanges.value = false
        _syncing.value = false
    }

    private fun restartLocalCollectors() {
        scope.launch {
            appearanceStore.localChanges.collect { (prev, next) ->
                val delta = diffAppearance(prev, next)
                if (!delta.isEmpty()) enqueueLocalPatch(delta)
            }
        }
        scope.launch {
            subtitlePrefsStore.localChanges.collect { (prev, next) ->
                val delta = diffSubtitles(prev, next)
                if (!delta.isEmpty()) enqueueLocalPatch(delta)
            }
        }
    }

    private fun enqueueLocalPatch(delta: UserPreferencesPatchDto) {
        if (!hasActiveCredential()) return
        val startGen = generation.get()
        synchronized(stateLock) {
            if (startGen != generation.get() || !hasActiveCredential()) return
            if (inFlightPatch.isEmpty()) {
                dirtyPatch = dirtyPatch.mergeWith(delta)
                persistDirtyLocked(dirtyPatch)
            } else {
                pendingWhileInFlight = pendingWhileInFlight.mergeWith(delta)
                persistDirtyLocked(inFlightPatch.mergeWith(pendingWhileInFlight))
            }
            _hasPendingChanges.value = true
            debounceJob?.cancel()
            debounceJob = scope.launch {
                delay(DEBOUNCE_MS)
                if (startGen == generation.get() && connectivity.online.value && hasActiveCredential()) {
                    pullAndFlush()
                }
            }
        }
    }

    private suspend fun pullLocked(startGen: Long, conditional: Boolean): UserPreferencesDto? {
        val currentEtag = if (conditional) synchronized(stateLock) { etag } else null
        val response = try {
            api.accountPreferences(ifNoneMatch = currentEtag)
        } catch (e: CancellationException) {
            throw e
        } catch (e: IOException) {
            return null
        } catch (e: SerializationException) {
            Log.w(TAG, "failed to decode preferences snapshot")
            return null
        }
        if (startGen != generation.get()) return null
        return when {
            response.code() == 304 -> null
            response.isSuccessful -> {
                val body = response.body() ?: return null
                val nextEtag = response.headers()["ETag"]?.takeIf { it.isNotBlank() }
                val skip = synchronized(stateLock) {
                    etag = nextEtag ?: etag
                    baseRevision = body.revision
                    persistMetaLocked()
                    inFlightPatch.mergeWith(pendingWhileInFlight).mergeWith(dirtyPatch)
                }
                _lastSyncedRevision.value = body.revision
                applyRemoteSnapshot(body, skip = skip)
                body
            }
            else -> null
        }
    }

    private suspend fun flushLocked(startGen: Long) {
        val (sentPatch, sendEtag, sendRev) = synchronized(stateLock) {
            val p = dirtyPatch
            if (p.isEmpty()) return
            dirtyPatch = UserPreferencesPatchDto.Empty
            pendingWhileInFlight = UserPreferencesPatchDto.Empty
            inFlightPatch = p
            Triple(p, etag, baseRevision)
        }
        when (val outcome = sendPatch(sentPatch, sendEtag, sendRev, startGen)) {
            is PatchOutcome.Success -> {
                if (startGen != generation.get()) return
                val remaining = synchronized(stateLock) {
                    etag = outcome.etag ?: etag
                    baseRevision = outcome.body.revision
                    val pending = pendingWhileInFlight
                    inFlightPatch = UserPreferencesPatchDto.Empty
                    pendingWhileInFlight = UserPreferencesPatchDto.Empty
                    dirtyPatch = pending
                    persistMetaLocked()
                    persistDirtyLocked(pending)
                    pending
                }
                _lastSyncedRevision.value = outcome.body.revision
                _hasPendingChanges.value = !remaining.isEmpty()
                applyRemoteSnapshot(outcome.body, skip = remaining)
                if (!remaining.isEmpty() && connectivity.online.value) {
                    scheduleImmediateFlush(startGen)
                }
            }
            PatchOutcome.Conflict -> {
                if (startGen != generation.get()) return
                val fresh = pullLocked(startGen, conditional = false)
                if (fresh == null || startGen != generation.get()) {
                    restorePatch(sentPatch, startGen)
                    return
                }
                val (rebasedPatch, freshEtag, freshRev) = synchronized(stateLock) {
                    val combined = sentPatch.mergeWith(pendingWhileInFlight)
                    pendingWhileInFlight = UserPreferencesPatchDto.Empty
                    inFlightPatch = combined
                    persistDirtyLocked(combined)
                    Triple(combined, etag, fresh.revision)
                }
                when (val retry = sendPatch(rebasedPatch, freshEtag, freshRev, startGen)) {
                    is PatchOutcome.Success -> {
                        if (startGen != generation.get()) return
                        val remaining = synchronized(stateLock) {
                            etag = retry.etag ?: etag
                            baseRevision = retry.body.revision
                            val pending = pendingWhileInFlight
                            inFlightPatch = UserPreferencesPatchDto.Empty
                            pendingWhileInFlight = UserPreferencesPatchDto.Empty
                            dirtyPatch = pending
                            persistMetaLocked()
                            persistDirtyLocked(pending)
                            pending
                        }
                        _lastSyncedRevision.value = retry.body.revision
                        _hasPendingChanges.value = !remaining.isEmpty()
                        applyRemoteSnapshot(retry.body, skip = remaining)
                        if (!remaining.isEmpty() && connectivity.online.value) {
                            scheduleImmediateFlush(startGen)
                        }
                    }
                    PatchOutcome.DropInvalid -> {
                        dropPatch(startGen)
                        if (startGen == generation.get()) {
                            pullLocked(startGen, conditional = false)
                        }
                    }
                    PatchOutcome.Conflict, PatchOutcome.RetryLater -> restorePatch(rebasedPatch, startGen)
                }
            }
            PatchOutcome.DropInvalid -> {
                dropPatch(startGen)
                if (startGen == generation.get()) {
                    pullLocked(startGen, conditional = false)
                }
            }
            PatchOutcome.RetryLater -> restorePatch(sentPatch, startGen)
        }
    }

    private sealed interface PatchOutcome {
        data class Success(val body: UserPreferencesDto, val etag: String?) : PatchOutcome
        data object Conflict : PatchOutcome
        data object DropInvalid : PatchOutcome
        data object RetryLater : PatchOutcome
    }

    private suspend fun sendPatch(
        patch: UserPreferencesPatchDto,
        ifMatch: String?,
        sendRev: Long?,
        startGen: Long,
    ): PatchOutcome {
        val body = patch
            .withBaseRevision(sendRev)
            .toRequestBody(includeBaseRevision = sendRev != null)
        val response = try {
            api.patchAccountPreferences(ifMatch = ifMatch, body = body)
        } catch (e: CancellationException) {
            throw e
        } catch (_: IOException) {
            return PatchOutcome.RetryLater
        } catch (_: SerializationException) {
            return PatchOutcome.RetryLater
        }
        if (startGen != generation.get()) return PatchOutcome.RetryLater
        return when {
            response.isSuccessful -> {
                val dto = response.body() ?: return PatchOutcome.RetryLater
                PatchOutcome.Success(dto, response.headers()["ETag"]?.takeIf { it.isNotBlank() })
            }
            response.code() == 409 -> PatchOutcome.Conflict
            response.code() == 400 || response.code() == 422 -> {
                Log.w(TAG, "rejected invalid preferences patch (${response.code()})")
                PatchOutcome.DropInvalid
            }
            else -> PatchOutcome.RetryLater
        }
    }

    private fun restorePatch(sent: UserPreferencesPatchDto, startGen: Long) {
        if (startGen != generation.get()) return
        synchronized(stateLock) {
            val restored = sent.mergeWith(pendingWhileInFlight).mergeWith(dirtyPatch)
            inFlightPatch = UserPreferencesPatchDto.Empty
            pendingWhileInFlight = UserPreferencesPatchDto.Empty
            dirtyPatch = restored
            persistDirtyLocked(restored)
            _hasPendingChanges.value = !restored.isEmpty()
        }
    }

    private fun dropPatch(startGen: Long) {
        if (startGen != generation.get()) return
        synchronized(stateLock) {
            val remaining = pendingWhileInFlight
            inFlightPatch = UserPreferencesPatchDto.Empty
            pendingWhileInFlight = UserPreferencesPatchDto.Empty
            dirtyPatch = remaining
            persistDirtyLocked(remaining)
            _hasPendingChanges.value = !remaining.isEmpty()
        }
    }

    private fun scheduleImmediateFlush(startGen: Long) {
        synchronized(stateLock) {
            debounceJob?.cancel()
            debounceJob = scope.launch {
                delay(DEBOUNCE_MS)
                if (startGen == generation.get() && connectivity.online.value && hasActiveCredential()) {
                    pullAndFlush()
                }
            }
        }
    }

    private fun applyRemoteSnapshot(
        snapshot: UserPreferencesDto,
        skip: UserPreferencesPatchDto = UserPreferencesPatchDto.Empty,
    ) {
        val skipTheme = skip.theme
        val remoteLanguage: AppLanguage? = if (skip.uiLanguage.isSet) {
            null
        } else {
            val tag = snapshot.uiLanguage?.trim().orEmpty()
            if (tag.isEmpty()) {
                AppLanguage.SYSTEM
            } else {
                AppLanguage.entries.firstOrNull { it.tag.equals(tag, ignoreCase = true) }
            }
        }
        appearanceStore.applyRemote(
            themeMode = if (skipTheme?.mode != null) null else snapshot.theme.mode.toAppThemeMode(),
            dynamicCoverPalette = if (skipTheme?.dynamicCoverPalette != null) null else snapshot.theme.dynamicCoverPalette,
            amoledDark = if (skipTheme?.amoledDark != null) null else snapshot.theme.amoledDark,
            userAccentHex = snapshot.theme.accentHex,
            updateAccentHex = skipTheme?.accentHex?.isSet != true,
            language = remoteLanguage,
        )

        val skipPlayback = skip.playback
        val skipSubs = skip.subtitles
        subtitlePrefsStore.applyRemote { cur ->
            cur.copy(
                selectionMode = if (skipPlayback?.subtitleMode != null) {
                    cur.selectionMode
                } else {
                    SubtitleSelectionMode.fromServerMode(snapshot.playback.subtitleMode)
                },
                preferredLanguage = if (skipPlayback?.subtitleLanguage?.isSet == true) {
                    cur.preferredLanguage
                } else {
                    snapshot.playback.subtitleLanguage.orEmpty().trim()
                },
                preferredAudioLanguage = if (skipPlayback?.audioLanguage?.isSet == true) {
                    cur.preferredAudioLanguage
                } else {
                    snapshot.playback.audioLanguage.orEmpty().trim()
                },
                autoPlayNext = if (skipPlayback?.autoPlayNext != null) {
                    cur.autoPlayNext
                } else {
                    snapshot.playback.autoPlayNext
                },
                styleMode = if (skipSubs?.mode != null) {
                    cur.styleMode
                } else {
                    SubtitleStyleMode.fromServerDto(snapshot.subtitles.mode)
                },
                textSize = if (skipSubs?.textSize != null) {
                    cur.textSize
                } else {
                    SubtitleTextSize.fromServerDto(snapshot.subtitles.textSize)
                },
                fontFamily = if (skipSubs?.fontFamily != null) {
                    cur.fontFamily
                } else {
                    SubtitleFontFamily.fromServerDto(snapshot.subtitles.fontFamily)
                },
                textColor = if (skipSubs?.textColor != null) {
                    cur.textColor
                } else {
                    SubtitleTextColor.fromServerDto(snapshot.subtitles.textColor)
                },
                edgeStyle = if (skipSubs?.edgeStyle != null) {
                    cur.edgeStyle
                } else {
                    SubtitleEdgeStyle.fromServerDto(snapshot.subtitles.edgeStyle)
                },
                background = if (skipSubs?.background != null) {
                    cur.background
                } else {
                    SubtitleBackground.fromServerDto(snapshot.subtitles.background)
                },
            )
        }
    }

    private fun diffAppearance(prev: AppearancePrefs, next: AppearancePrefs): UserPreferencesPatchDto {
        val uiLang: PatchField<String> = if (prev.language != next.language) {
            val tag = normalizePreferenceTag(next.language.tag)
            if (tag == null) PatchField.Clear else PatchField.Set(tag)
        } else {
            PatchField.Unchanged
        }
        val accent: PatchField<String> = if (prev.userAccentHex != next.userAccentHex) {
            val raw = next.userAccentHex?.trim().orEmpty()
            if (raw.isEmpty()) {
                PatchField.Clear
            } else {
                normalizeAccentHex(raw)?.let { PatchField.Set(it) } ?: PatchField.Unchanged
            }
        } else {
            PatchField.Unchanged
        }
        val themePatch = ThemePreferencesPatchDto(
            mode = if (prev.themeMode != next.themeMode) next.themeMode.toServerMode() else null,
            amoledDark = if (prev.amoledDark != next.amoledDark) next.amoledDark else null,
            accentHex = accent,
            dynamicCoverPalette = if (prev.dynamicCoverPalette != next.dynamicCoverPalette) {
                next.dynamicCoverPalette
            } else {
                null
            },
        ).takeUnless { it.isEmpty() }

        return UserPreferencesPatchDto(
            uiLanguage = uiLang,
            theme = themePatch,
        )
    }

    private fun diffSubtitles(prev: SubtitlePrefs, next: SubtitlePrefs): UserPreferencesPatchDto {
        val audioLang: PatchField<String> = if (prev.preferredAudioLanguage != next.preferredAudioLanguage) {
            val tag = normalizePreferenceTag(next.preferredAudioLanguage)
            if (tag == null) PatchField.Clear else PatchField.Set(tag)
        } else {
            PatchField.Unchanged
        }
        val subLang: PatchField<String> = if (prev.preferredLanguage != next.preferredLanguage) {
            val tag = normalizePreferenceTag(next.preferredLanguage)
            if (tag == null) PatchField.Clear else PatchField.Set(tag)
        } else {
            PatchField.Unchanged
        }
        val playbackPatch = PlaybackPreferencesPatchDto(
            audioLanguage = audioLang,
            subtitleLanguage = subLang,
            subtitleMode = if (prev.selectionMode != next.selectionMode) {
                next.selectionMode.toServerMode()
            } else {
                null
            },
            autoPlayNext = if (prev.autoPlayNext != next.autoPlayNext) next.autoPlayNext else null,
        ).takeUnless { it.isEmpty() }

        val subsPatch = SubtitleStylePreferencesPatchDto(
            mode = if (prev.styleMode != next.styleMode) next.styleMode.toServerDto() else null,
            textSize = if (prev.textSize != next.textSize) next.textSize.toServerDto() else null,
            fontFamily = if (prev.fontFamily != next.fontFamily) next.fontFamily.toServerDto() else null,
            textColor = if (prev.textColor != next.textColor) next.textColor.toServerDto() else null,
            edgeStyle = if (prev.edgeStyle != next.edgeStyle) next.edgeStyle.toServerDto() else null,
            background = if (prev.background != next.background) next.background.toServerDto() else null,
        ).takeUnless { it.isEmpty() }

        return UserPreferencesPatchDto(
            playback = playbackPatch,
            subtitles = subsPatch,
        )
    }

    private fun persistMetaLocked() {
        val editor = sp.edit()
        if (etag.isNullOrBlank()) editor.remove(KEY_ETAG) else editor.putString(KEY_ETAG, etag)
        val rev = baseRevision
        if (rev != null) {
            editor.putBoolean(KEY_HAS_REVISION, true)
            editor.putLong(KEY_BASE_REVISION, rev)
        } else {
            editor.putBoolean(KEY_HAS_REVISION, false)
            editor.remove(KEY_BASE_REVISION)
        }
        editor.putLong(KEY_LAST_SYNC_AT, System.currentTimeMillis())
        editor.apply()
    }

    private fun persistDirtyLocked(patch: UserPreferencesPatchDto) {
        val editor = sp.edit()
        if (patch.isEmpty()) {
            editor.remove(KEY_DIRTY_PATCH)
        } else {
            editor.putString(KEY_DIRTY_PATCH, patch.encodeToJsonString(includeBaseRevision = false))
        }
        editor.apply()
    }

    private fun hasActiveCredential(): Boolean = credentials.current()?.hasCredential == true

    private fun AppThemeMode.toServerMode(): ThemeMode = when (this) {
        AppThemeMode.SYSTEM -> ThemeMode.Auto
        AppThemeMode.LIGHT -> ThemeMode.Light
        AppThemeMode.DARK -> ThemeMode.Dark
    }

    private fun ThemeMode.toAppThemeMode(): AppThemeMode = when (this) {
        ThemeMode.Auto -> AppThemeMode.SYSTEM
        ThemeMode.Light -> AppThemeMode.LIGHT
        ThemeMode.Dark -> AppThemeMode.DARK
    }

    private companion object {
        const val TAG = "VundabarPrefsSync"
        const val PREFS_NAME = "vundabar_preferences_sync"
        const val KEY_ETAG = "etag"
        const val KEY_HAS_REVISION = "has_revision"
        const val KEY_BASE_REVISION = "base_revision"
        const val KEY_DIRTY_PATCH = "dirty_patch"
        const val KEY_LAST_SYNC_AT = "last_sync_at"
        const val DEBOUNCE_MS = 400L
    }
}
