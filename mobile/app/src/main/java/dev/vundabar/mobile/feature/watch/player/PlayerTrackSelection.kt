package dev.vundabar.mobile.feature.watch.player

import androidx.media3.common.C
import androidx.media3.common.TrackSelectionOverride
import androidx.media3.common.Tracks
import androidx.media3.exoplayer.ExoPlayer
import dev.vundabar.mobile.core.network.dto.SubtitleTrackDto

/**
 * Explicit Media3 text-track selection for Vundabar's side-loaded subtitles.
 *
 * Direct Play containers (MKV/MP4) also expose their embedded subtitle tracks.
 * Media3's default selector only auto-enables default/forced/container-matched
 * text tracks, so a user-chosen side-loaded WebVTT track without a default flag
 * would lose to an embedded default track (or show nothing when Off). Disable
 * embedded text tracks for the load and force the selected side-loaded group by
 * its stable [PlayerMediaFactory.sideLoadedSubtitleId] once tracks arrive.
 */
internal object PlayerTrackSelection {
    /**
     * Prepare text-track selection before a media source load. Online plans
     * manage side-loaded subtitles explicitly so embedded container defaults
     * cannot beat the user's pick; offline downloads have no side-loaded track
     * list and keep Media3's embedded default/forced auto-selection.
     */
    fun prepareForMediaLoad(player: ExoPlayer, manageTextTracks: Boolean) {
        player.trackSelectionParameters = player.trackSelectionParameters
            .buildUpon()
            .clearOverridesOfType(C.TRACK_TYPE_TEXT)
            .setTrackTypeDisabled(C.TRACK_TYPE_TEXT, manageTextTracks)
            .build()
    }

    fun applySubtitle(
        player: ExoPlayer,
        subtitle: SubtitleTrackDto?,
        tracks: Tracks = player.currentTracks,
    ) {
        val current = player.trackSelectionParameters
        val existingTextOverrides = current.overrides.values.filter { it.type == C.TRACK_TYPE_TEXT }
        val textDisabled = current.disabledTrackTypes.contains(C.TRACK_TYPE_TEXT)
        val group = subtitle?.let {
            findSideLoadedGroup(
                tracks = tracks,
                trackId = PlayerMediaFactory.sideLoadedSubtitleId(it.index),
            )
        }
        if (group == null) {
            // Image-based burn-in tracks are rendered by the server transcode,
            // Off disables all text tracks, and side-loaded groups not yet
            // published will be retried when onTracksChanged fires again.
            if (textDisabled && existingTextOverrides.isEmpty()) return
            player.trackSelectionParameters = current
                .buildUpon()
                .clearOverridesOfType(C.TRACK_TYPE_TEXT)
                .setTrackTypeDisabled(C.TRACK_TYPE_TEXT, true)
                .build()
            return
        }
        val desiredOverride = TrackSelectionOverride(group.mediaTrackGroup, 0)
        if (!textDisabled && existingTextOverrides == listOf(desiredOverride)) return
        player.trackSelectionParameters = current
            .buildUpon()
            .clearOverridesOfType(C.TRACK_TYPE_TEXT)
            .setTrackTypeDisabled(C.TRACK_TYPE_TEXT, false)
            .setOverrideForType(desiredOverride)
            .build()
    }

    /**
     * Match a side-loaded subtitle format ID across Media3's `MergingMediaPeriod`.
     *
     * `DefaultMediaSourceFactory` merges side-loaded subtitle sources as child
     * periods `1..N` alongside the main media period (`0`) and rewrites every
     * child format ID to `"<childPeriodIndex>:<originalId>"`. Requiring either
     * an exact match or a positive (`>= 1`) decimal period prefix prevents
     * embedded container tracks in period `0` from ever matching.
     */
    internal fun matchesSideLoadedSubtitleId(formatId: String?, trackId: String): Boolean {
        if (formatId.isNullOrEmpty()) return false
        if (formatId == trackId) return true
        val suffix = ":$trackId"
        if (!formatId.endsWith(suffix)) return false
        val prefix = formatId.substring(0, formatId.length - suffix.length)
        val periodIndex = prefix.toIntOrNull() ?: return false
        return periodIndex >= 1 && periodIndex.toString() == prefix
    }

    private fun findSideLoadedGroup(tracks: Tracks, trackId: String): Tracks.Group? =
        tracks.groups.firstOrNull { group ->
            group.type == C.TRACK_TYPE_TEXT &&
                (0 until group.length).any { index ->
                    matchesSideLoadedSubtitleId(group.getTrackFormat(index).id, trackId)
                }
        }
}
