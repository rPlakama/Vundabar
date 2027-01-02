package dev.vundabar.mobile.feature.listen.playback

import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.net.Uri
import androidx.media3.common.util.BitmapLoader
import coil3.BitmapImage
import coil3.SingletonImageLoader
import coil3.request.ImageRequest
import coil3.request.SuccessResult
import com.google.common.util.concurrent.ListenableFuture
import com.google.common.util.concurrent.ListeningExecutorService
import com.google.common.util.concurrent.MoreExecutors
import dev.vundabar.mobile.core.image.ImagePipeline
import java.io.IOException
import java.util.concurrent.Callable
import java.util.concurrent.Executors
import kotlinx.coroutines.runBlocking

/**
 * Media3 [BitmapLoader] feeding the media notification / lock screen / Android
 * Auto artwork from the app's existing Coil pipeline.
 *
 * Relative cover paths (the usual `/api/v1/listen/cover/...` form) are resolved
 * against the configured server origin and loaded through the shared
 * authenticated OkHttp client + memory/disk caches, exactly like Compose
 * artwork; foreign absolute URLs pass through without credentials. Loading
 * happens on a dedicated daemon thread because Media3 invokes the loader on the
 * application (main) thread; failures are reported as a failed future so the
 * notification simply renders without a large icon.
 */
internal class ListenArtworkBitmapLoader(
    private val context: Context,
    private val imagePipeline: ImagePipeline,
) : BitmapLoader {
    private val executor: ListeningExecutorService = MoreExecutors.listeningDecorator(
        Executors.newSingleThreadExecutor { runnable ->
            Thread(runnable, "listen-artwork").apply { isDaemon = true }
        },
    )

    fun release() {
        executor.shutdown()
    }

    override fun supportsMimeType(mimeType: String): Boolean =
        mimeType.startsWith("image/")

    override fun decodeBitmap(data: ByteArray): ListenableFuture<Bitmap> =
        executor.submit(Callable {
            val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
            BitmapFactory.decodeByteArray(data, 0, data.size, bounds)
            var sample = 1
            val maxDim = maxOf(bounds.outWidth, bounds.outHeight)
            while (maxDim / sample > ARTWORK_SIZE_PX * 2) {
                sample *= 2
            }
            val opts = BitmapFactory.Options().apply { inSampleSize = sample }
            BitmapFactory.decodeByteArray(data, 0, data.size, opts)
                ?: throw IOException("artwork bytes could not be decoded")
        })

    override fun loadBitmap(uri: Uri): ListenableFuture<Bitmap> = executor.submit(Callable {
        val raw = uri.toString()
        val resolved = imagePipeline.resolveArtworkUrl(raw) ?: raw
        val request = ImageRequest.Builder(context)
            .data(resolved)
            .size(ARTWORK_SIZE_PX)
            .build()
        // Coil 3's `execute` is a suspend function; block on the dedicated
        // artwork thread (never the main thread) so Media3's synchronous
        // BitmapLoader contract is satisfied.
        val result = runBlocking { SingletonImageLoader.get(context).execute(request) }
        val bitmap = ((result as? SuccessResult)?.image as? BitmapImage)?.bitmap
            ?: throw IOException("artwork unavailable")
        // Notifications/icons require a software bitmap; Coil may hand back a
        // hardware bitmap, so copy it once into ARGB_8888 when needed.
        if (bitmap.config == Bitmap.Config.HARDWARE) {
            bitmap.copy(Bitmap.Config.ARGB_8888, false) ?: bitmap
        } else {
            bitmap
        }
    })

    private companion object {
        const val ARTWORK_SIZE_PX: Int = 512
    }
}
