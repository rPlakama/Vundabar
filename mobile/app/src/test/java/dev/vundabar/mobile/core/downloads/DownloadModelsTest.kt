package dev.vundabar.mobile.core.downloads

import dev.vundabar.mobile.core.network.dto.VundabarJson
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class DownloadModelsTest {

    @Test
    fun configRoundTripsAndNestsScopeLimitsInsideGlobal() {
        val cfg = DownloadConfig(
            globalMaxConcurrent = 3,
            globalSpeedLimitBytesPerSec = 5L * 1024L * 1024L,
            wifiOnly = true,
            autoRetryCount = 1,
            scopes = mapOf(
                DownloadScope.Listen.wire to ScopeDownloadConfig(
                    storageKind = DownloadStorageKind.SafTree,
                    customTreeUri = "content://com.android.externalstorage.documents/tree/primary%3AMusic",
                    customDisplayName = "Music",
                    maxConcurrentOverride = 5, // exceeds global 3 -> clamped to 3
                    speedLimitBytesPerSecOverride = 2L * 1024L * 1024L,
                ),
                DownloadScope.Watch.wire to ScopeDownloadConfig(
                    maxConcurrentOverride = 1,
                    speedLimitBytesPerSecOverride = 10L * 1024L * 1024L, // exceeds global 5 -> clamped to 5
                ),
            ),
        )
        val encoded = VundabarJson.encodeToString(DownloadConfig.serializer(), cfg)
        val decoded = VundabarJson.decodeFromString(DownloadConfig.serializer(), encoded)
        assertEquals(cfg, decoded)
        assertEquals(3, decoded.effectiveMaxConcurrent(DownloadScope.Listen))
        assertEquals(2L * 1024L * 1024L, decoded.effectiveSpeedLimit(DownloadScope.Listen))
        assertEquals(1, decoded.effectiveMaxConcurrent(DownloadScope.Watch))
        assertEquals(5L * 1024L * 1024L, decoded.effectiveSpeedLimit(DownloadScope.Watch))
        assertEquals(3, decoded.effectiveMaxConcurrent(DownloadScope.Read))
    }

    @Test
    fun queuePolicyEnforcesGlobalAndNestedScopeConcurrency() {
        val cfg = DownloadConfig(
            globalMaxConcurrent = 2,
            scopes = mapOf(
                DownloadScope.Listen.wire to ScopeDownloadConfig(maxConcurrentOverride = 1),
            ),
        )
        val tasks = listOf(
            DownloadTaskRecord(id = "listen:1", scope = DownloadScope.Listen, itemId = 1, title = "A", status = DownloadStatus.Queued, createdAt = 1),
            DownloadTaskRecord(id = "listen:2", scope = DownloadScope.Listen, itemId = 2, title = "B", status = DownloadStatus.Queued, createdAt = 2),
            DownloadTaskRecord(id = "watch:1", scope = DownloadScope.Watch, itemId = 1, title = "Movie", status = DownloadStatus.Queued, createdAt = 3),
        )
        val selected = DownloadQueuePolicy.selectNextToStart(tasks, cfg)
        assertEquals(listOf("listen:1", "watch:1"), selected.map { it.id })
    }

    @Test
    fun sanitizeFileNameRemovesUnsafeCharacters() {
        assertEquals("Artist_Track _ 1_.audio", DownloadQueuePolicy.sanitizeFileName("Artist/Track : 1?.audio", "fallback"))
        assertEquals("fallback", DownloadQueuePolicy.sanitizeFileName("///...", "fallback"))
        assertTrue(DownloadQueuePolicy.retryBackoffMs(2) > DownloadQueuePolicy.retryBackoffMs(1))
    }
}
