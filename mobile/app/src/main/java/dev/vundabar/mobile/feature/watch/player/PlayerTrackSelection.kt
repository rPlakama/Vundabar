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
        val builder = player.trackSelectionParameters
            .buildUpon()
            .clearOverridesOfType(C.TRACK_TYPE_TEXT)
        if (subtitle == null) {
            player.trackSelectionParameters = builder
                .setTrackTypeDisabled(C.TRACK_TYPE_TEXT, true)
                .build()
            return
        }
        val group = findSideLoadedGroup(
            tracks = tracks,
            trackId = PlayerMediaFactory.sideLoadedSubtitleId(subtitle.index),
        )
        player.trackSelectionParameters = if (group != null) {
            builder
                .setTrackTypeDisabled(C.TRACK_TYPE_TEXT, false)
                .setOverrideForType(TrackSelectionOverride(group.mediaTrackGroup, 0))
                .build()
        } else {
            // Image-based burn-in tracks are rendered by the server
            // transcode; keep any container text tracks disabled. The selected
            // side-loaded group may also simply not be published yet, in which
            // case onTracksChanged retries this once it is.
            builder
                .setTrackTypeDisabled(C.TRACK_TYPE_TEXT, true)
                .build()
        }
    }

    private fun findSideLoadedGroup(tracks: Tracks, trackId: String): Tracks.Group? =
        tracks.groups.firstOrNull { group ->
            group.type == C.TRACK_TYPE_TEXT &&
                (0 until group.length).any { index -> group.getTrackFormat(index).id == trackId }
        }
}
