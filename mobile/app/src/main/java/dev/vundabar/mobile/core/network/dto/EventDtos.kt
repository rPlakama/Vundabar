package dev.vundabar.mobile.core.network.dto

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.ExperimentalSerializationApi
import kotlinx.serialization.json.JsonClassDiscriminator

/** Phase of a library scan (SSE `scan_progress`). */
@Serializable
enum class ScanPhase {
    @SerialName("queued")
    Queued,

    @SerialName("discovering")
    Discovering,

    @SerialName("probing")
    Probing,

    @SerialName("persisting")
    Persisting,

    @SerialName("pruning")
    Pruning,

    @SerialName("completed")
    Completed,

    @SerialName("failed")
    Failed,

    @SerialName("cancelled")
    Cancelled,
}

@Serializable
enum class JobStatus {
    @SerialName("queued")
    Queued,

    @SerialName("running")
    Running,

    @SerialName("completed")
    Completed,

    @SerialName("failed")
    Failed,

    @SerialName("cancelled")
    Cancelled,
}

/**
 * Server-sent event union (`GET /api/v1/events`), tagged by `"type"`.
 * Mirrors `vundabar_types::events::SseEvent`.
 */
@OptIn(ExperimentalSerializationApi::class)
@Serializable
@JsonClassDiscriminator("type")
sealed interface SseEvent {
    @Serializable
    @SerialName("hello")
    data class Hello(
        val version: String = "",
        @SerialName("git_rev")
        val gitRev: String = "",
        val capabilities: List<String> = emptyList(),
        @SerialName("server_time_ms")
        val serverTimeMs: Long = 0,
    ) : SseEvent

    @Serializable
    @SerialName("scan_progress")
    data class ScanProgress(
        @SerialName("library_id")
        val libraryId: Long,
        @SerialName("library_name")
        val libraryName: String = "",
        val space: MediaSpace = MediaSpace.Watch,
        val phase: ScanPhase = ScanPhase.Queued,
        @SerialName("files_total")
        val filesTotal: Long = 0,
        @SerialName("files_done")
        val filesDone: Long = 0,
        @SerialName("items_created")
        val itemsCreated: Long = 0,
        @SerialName("items_updated")
        val itemsUpdated: Long = 0,
        @SerialName("items_skipped")
        val itemsSkipped: Long = 0,
        val errors: Long = 0,
        val done: Boolean = false,
    ) : SseEvent

    @Serializable
    @SerialName("job_progress")
    data class JobProgress(
        @SerialName("job_id")
        val jobId: String,
        val kind: String = "",
        val label: String = "",
        val status: JobStatus = JobStatus.Queued,
        val pct: Float? = null,
        val message: String? = null,
        val done: Boolean = false,
    ) : SseEvent

    @Serializable
    @SerialName("library_updated")
    data class LibraryUpdated(
        @SerialName("library_id")
        val libraryId: Long,
        val space: MediaSpace = MediaSpace.Watch,
    ) : SseEvent

    @Serializable
    @SerialName("heartbeat")
    data class Heartbeat(
        @SerialName("server_time_ms")
        val serverTimeMs: Long = 0,
    ) : SseEvent
}

/** Capability identifiers advertised by `/api/v1/health` and SSE `hello`. */
object Capabilities {
    const val WATCH = "watch"
    const val READ = "read"
    const val READERS_FIXED = "readers.fixed"
    const val READERS_REFLOWABLE = "readers.reflowable"
    const val AO3 = "ao3"
    const val TRANSLATION = "translation"
    const val PLAYBACK_HLS = "playback.hls"
    const val TRICKPLAY = "trickplay"
    const val ADMIN = "admin"
    const val OFFLINE_LEDGER = "offline_ledger"
    const val SEARCH = "search"
}
