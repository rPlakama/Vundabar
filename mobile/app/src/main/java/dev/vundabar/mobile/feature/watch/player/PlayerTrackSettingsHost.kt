package dev.vundabar.mobile.feature.watch.player

import androidx.compose.runtime.Composable
import dev.vundabar.mobile.core.network.dto.PlaybackInfo

/**
 * Binds the current Watch player state and ViewModel actions to
 * [TrackAndSettingsSheet]. All visual styling stays inside
 * [TrackAndSettingsSheet]; this host only wires callbacks and keeps
 * `PlayerScreen.kt` within the modularity line budget.
 */
@Composable
internal fun PlayerTrackSettingsSheetHost(
    state: PlayerUiState,
    plan: PlaybackInfo,
    positionMs: Long,
    initialTab: PlayerSettingsTab,
    showOrientationOption: Boolean,
    viewModel: PlayerViewModel,
    onToggleOrientation: () -> Unit,
    onDismiss: () -> Unit,
) {
    TrackAndSettingsSheet(
        playback = plan,
        isOffline = state.isOfflinePlayback,
        initialTab = initialTab,
        selectedAudio = state.selectedAudioIndex,
        selectedSubtitleIndex = state.selectedSubtitle?.index,
        qualityCap = state.qualityCap,
        audioDecodePreference = state.audioDecodePreference,
        audioNightMode = state.audioNightMode,
        playbackSpeed = state.playbackSpeed,
        aspectMode = state.aspectMode,
        orientationMode = state.orientationMode,
        showOrientationOption = showOrientationOption,
        showStats = state.showStats,
        onSelectAudio = { idx ->
            viewModel.chooseAudio(idx, positionMs)
            onDismiss()
        },
        onSelectSubtitle = { track ->
            viewModel.chooseSubtitle(track, positionMs)
            onDismiss()
        },
        onSelectQuality = { cap ->
            viewModel.setQualityCap(cap, positionMs)
            onDismiss()
        },
        onSelectAudioDecode = { pref -> viewModel.setAudioDecodePreference(pref, positionMs) },
        onToggleAudioNightMode = { enabled -> viewModel.setAudioNightMode(enabled, positionMs) },
        onSelectSpeed = { speed -> viewModel.setPlaybackSpeed(speed) },
        onCycleAspect = viewModel::cycleAspectMode,
        onToggleOrientation = onToggleOrientation,
        onToggleStats = viewModel::toggleStats,
        onDismiss = onDismiss,
    )
}
