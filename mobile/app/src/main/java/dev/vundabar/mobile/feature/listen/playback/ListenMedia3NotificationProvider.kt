package dev.vundabar.mobile.feature.listen.playback

import android.content.Context
import androidx.media3.common.MediaMetadata
import androidx.media3.session.DefaultMediaNotificationProvider

/**
 * Media3 default media notification (MediaStyle, prev / play-pause / next,
 * chronometer, artwork, dismissal as stop) with Listen-specific copy.
 *
 * The default provider uses `metadata.title` and `metadata.artist`; Listen
 * previously showed "Artist · Album" with the queue source as subtext, so the
 * content text is composed the same way here, falling back to the context
 * label (mapped into `MediaMetadata.subtitle`).
 */
internal class ListenMedia3NotificationProvider(context: Context) : DefaultMediaNotificationProvider(context) {
    override fun getNotificationContentTitle(metadata: MediaMetadata): CharSequence? =
        metadata.title?.takeIf { it.isNotBlank() } ?: DEFAULT_TITLE

    override fun getNotificationContentText(metadata: MediaMetadata): CharSequence? {
        val artistAlbum = listOfNotNull(
            metadata.artist?.toString()?.takeIf { it.isNotBlank() },
            metadata.albumTitle?.toString()?.takeIf { it.isNotBlank() },
        )
        if (artistAlbum.isNotEmpty()) return artistAlbum.joinToString(" · ")
        return metadata.subtitle?.takeIf { it.isNotBlank() }
            ?: metadata.artist?.takeIf { it.isNotBlank() }
            ?: DEFAULT_TEXT
    }

    companion object {
        const val DEFAULT_TITLE: String = "Vundabar Listen"
        const val DEFAULT_TEXT: String = "Listen"

        /**
         * Media3's default media notification id + channel. The service reuses
         * both for its foreground-start placeholder, so Media3's real media
         * notification replaces the placeholder in place (no double notification).
         */
        val MEDIA_NOTIFICATION_ID: Int = DefaultMediaNotificationProvider.DEFAULT_NOTIFICATION_ID
        val MEDIA_CHANNEL_ID: String = DefaultMediaNotificationProvider.DEFAULT_CHANNEL_ID
    }
}
