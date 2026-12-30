package dev.vundabar.mobile.core.image

import android.content.Context
import coil3.annotation.ExperimentalCoilApi
import coil3.ImageLoader
import coil3.SingletonImageLoader
import coil3.disk.DiskCache
import coil3.memory.MemoryCache
import coil3.network.CacheStrategy
import coil3.network.okhttp.OkHttpNetworkFetcherFactory
import coil3.request.crossfade
import dev.vundabar.mobile.core.auth.ServerCredentialsStore
import dev.vundabar.mobile.core.auth.ServerOrigin
import javax.inject.Inject
import javax.inject.Singleton
import okhttp3.OkHttpClient
import okio.Path.Companion.toOkioPath

/**
 * Coil 3 image pipeline for artwork (`/api/v1/watch/artwork/...`,
 * `/api/v1/read/artwork/...`, cover URLs).
 *
 * - Shares the app's OkHttp connection pool and credential interceptor, so
 *   private-library artwork authenticates on the configured origin only.
 * - Requests go through Coil's memory + disk cache; `AsyncImage` measures the
 *   target composable and Coil downsamples the decoded bitmap to the requested
 *   size, keeping phone memory bounded for large cover grids.
 * - Relative artwork paths are resolved against the configured server origin;
 *   foreign absolute URLs (e.g. AO3 candidate covers) are kept as-is and never
 *   receive credentials (see `AuthInterceptor`).
 */
@OptIn(ExperimentalCoilApi::class)
@Singleton
class ImagePipeline @Inject constructor(
    private val credentials: ServerCredentialsStore,
    private val okHttpClient: OkHttpClient,
) {
    /** Install the singleton Coil ImageLoader on the application. */
    fun install(context: Context) {
        SingletonImageLoader.setSafe { platformContext ->
            ImageLoader.Builder(platformContext)
                .components {
                    add(
                        OkHttpNetworkFetcherFactory(
                            callFactory = { okHttpClient },
                            cacheStrategy = { CacheStrategy.DEFAULT },
                        ),
                    )
                }
                .memoryCache {
                    MemoryCache.Builder()
                        .maxSizePercent(platformContext, MEMORY_CACHE_MAX_PERCENT)
                        .build()
                }
                .diskCache {
                    DiskCache.Builder()
                        .directory(platformContext.cacheDir.resolve(DISK_CACHE_DIR).toOkioPath())
                        .maxSizeBytes(DISK_CACHE_MAX_BYTES)
                        .build()
                }
                .crossfade(true)
                .build()
        }
    }

    /** Resolve an artwork path (relative or absolute) for Coil. */
    fun resolveArtworkUrl(path: String?): String? =
        resolveArtworkUrl(path, credentials.current()?.activeBaseUrl)

    /** Resolve any same-origin URL (e.g. a page manifest entry) to an absolute URL. */
    fun resolveUrl(path: String): String {
        if (path.startsWith("http://") || path.startsWith("https://")) return path
        val base = credentials.current()?.activeBaseUrl?.takeIf { it.isNotBlank() } ?: return path
        return ServerOrigin.resolve(base, path)
    }

    /**
     * Origin-independent cache key for same-server artwork/pages so switching
     * Main ↔ Secondary reuses Coil's memory and disk cache without redownloading.
     */
    fun cacheKeyFor(path: String?): String? = Companion.cacheKeyFor(path)

    /** Clear Coil's memory and disk caches (e.g. when switching servers). */
    fun clearCache(context: Context) {
        val loader = SingletonImageLoader.get(context.applicationContext)
        loader.memoryCache?.clear()
        loader.diskCache?.clear()
    }

    companion object {
        private const val MEMORY_CACHE_MAX_PERCENT = 0.20
        private const val DISK_CACHE_DIR = "image_cache"
        private const val DISK_CACHE_MAX_BYTES = 128L * 1024L * 1024L

        /** Resolve a server-relative artwork/page path against [baseUrl] (foreign URLs pass through). */
        fun resolveArtworkUrl(path: String?, baseUrl: String?): String? {
            val p = path?.trim().orEmpty()
            if (p.isEmpty()) return null
            if (p.startsWith("http://") || p.startsWith("https://")) return p
            val base = baseUrl?.trim().takeIf { !it.isNullOrEmpty() } ?: return null
            return ServerOrigin.resolve(base, p)
        }

        /** Origin-independent cache key for same-server artwork/pages. */
        fun cacheKeyFor(path: String?): String? {
            val p = path?.trim().orEmpty()
            if (p.isEmpty()) return null
            if (p.startsWith("http://") || p.startsWith("https://")) return p
            return "vundabar:$p"
        }
    }
}
