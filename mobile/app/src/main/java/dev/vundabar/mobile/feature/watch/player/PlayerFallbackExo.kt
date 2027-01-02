package dev.vundabar.mobile.feature.watch.player

import android.content.Context
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.rememberUpdatedState
import androidx.media3.common.AudioAttributes
import androidx.media3.common.C
import androidx.media3.common.PlaybackException
import androidx.media3.common.Player
import androidx.media3.common.Tracks
import androidx.media3.datasource.DefaultDataSource
import androidx.media3.datasource.DefaultHttpDataSource
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.exoplayer.source.DefaultMediaSourceFactory
import dev.vundabar.mobile.core.network.AuthHeaders

/**
 * Tuned Media3 [ExoPlayer] fallback lifecycle.
 *
 * Only created when the in-house Rust/NDK player shared library is not
 * bundled (`useRustNative == false`); it preserves the existing fallback
 * behaviour: 20s/60s load control, Direct Play MKV + embedded audio tracks,
 * offline `file://` playback, audio focus and becoming-noisy handling, plus
 * error/track hooks forwarding to the ViewModel fallback ladder and subtitle
 * selection. On the native path the Watch playback backend remains
 * `RustPlayerBridge` and ExoPlayer is never instantiated.
 */
@Composable
internal fun PlayerFallbackExoEffect(
    enabled: Boolean,
    context: Context,
    authHeaders: Map<String, String>,
    baseUrl: String,
    onPlayerChanged: (ExoPlayer?) -> Unit,
    onPlayerError: (PlaybackException) -> Unit,
    onTracksChanged: (ExoPlayer, Tracks) -> Unit,
) {
    val currentOnPlayerChanged by rememberUpdatedState(onPlayerChanged)
    val currentOnPlayerError by rememberUpdatedState(onPlayerError)
    val currentOnTracksChanged by rememberUpdatedState(onTracksChanged)
    DisposableEffect(enabled, authHeaders, baseUrl) {
        if (!enabled) {
            onDispose { }
        } else {
            val headers = mapOf("User-Agent" to AuthHeaders.USER_AGENT) + authHeaders
            val httpFactory = DefaultHttpDataSource.Factory()
                .setDefaultRequestProperties(headers)
                .setConnectTimeoutMs(10_000)
                .setReadTimeoutMs(120_000)
                .setAllowCrossProtocolRedirects(false)
            val dataSourceFactory = DefaultDataSource.Factory(context, httpFactory)
            val audioAttrs = AudioAttributes.Builder()
                .setUsage(C.USAGE_MEDIA)
                .setContentType(C.AUDIO_CONTENT_TYPE_MOVIE)
                .build()
            val exo = ExoPlayer.Builder(context)
                .setLoadControl(PlayerMediaFactory.buildLoadControl())
                .setMediaSourceFactory(DefaultMediaSourceFactory(dataSourceFactory))
                .setAudioAttributes(audioAttrs, /* handleAudioFocus = */ true)
                .setHandleAudioBecomingNoisy(true)
                .build()
            exo.addListener(object : Player.Listener {
                override fun onPlayerError(error: PlaybackException) {
                    currentOnPlayerError(error)
                }

                override fun onTracksChanged(tracks: Tracks) {
                    currentOnTracksChanged(exo, tracks)
                }
            })
            currentOnPlayerChanged(exo)
            onDispose {
                runCatching { exo.release() }
                currentOnPlayerChanged(null)
            }
        }
    }
}
