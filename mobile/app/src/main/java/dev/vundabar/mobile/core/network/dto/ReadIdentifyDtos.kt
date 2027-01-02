package dev.vundabar.mobile.core.network.dto

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable

// ---------------------------------------------------------------------------
// Manual identify / external metadata candidates
// ---------------------------------------------------------------------------

/** Metadata provider identifiers shared across Watch, Read and Listen spaces. */
@Serializable
enum class MetadataProviderId(val wire: String) {
    @SerialName("anilist")
    Anilist("anilist"),

    @SerialName("mangadex")
    Mangadex("mangadex"),

    @SerialName("mangaupdates")
    Mangaupdates("mangaupdates"),

    @SerialName("ranobedb")
    Ranobedb("ranobedb"),

    @SerialName("openlibrary")
    Openlibrary("openlibrary"),

    @SerialName("hardcover")
    Hardcover("hardcover"),

    @SerialName("tmdb")
    Tmdb("tmdb"),

    @SerialName("imdb")
    Imdb("imdb"),

    @SerialName("tvmaze")
    Tvmaze("tvmaze"),

    @SerialName("omdb")
    Omdb("omdb"),

    @SerialName("jikan")
    Jikan("jikan"),

    @SerialName("musicbrainz")
    Musicbrainz("musicbrainz"),

    @SerialName("coverartarchive")
    Coverartarchive("coverartarchive"),

    @SerialName("lrclib")
    Lrclib("lrclib"),

    @SerialName("itunes")
    Itunes("itunes"),

    @SerialName("theaudiodb")
    Theaudiodb("theaudiodb"),

    @SerialName("discogs")
    Discogs("discogs"),

    @SerialName("lastfm")
    Lastfm("lastfm"),
    ;

    val requiresApiKey: Boolean
        get() = this == Hardcover || this == Tmdb || this == Omdb || this == Discogs || this == Lastfm
}

/** A candidate returned by manual Identify search. */
@Serializable
data class IdentifyCandidate(
    val provider: MetadataProviderId = MetadataProviderId.Anilist,
    @SerialName("provider_id")
    val providerId: String = "",
    val title: String = "",
    val authors: List<String> = emptyList(),
    val year: Int? = null,
    val overview: String? = null,
    @SerialName("cover_url")
    val coverUrl: String? = null,
    val score: Float = 0f,
    @SerialName("format_hint")
    val formatHint: String? = null,
    @SerialName("media_fallback")
    val mediaFallback: Boolean = false,
)

/** Per-provider outcome of one Identify search. */
@Serializable
data class IdentifyProviderStatus(
    val provider: MetadataProviderId,
    val candidates: Int = 0,
    val ok: Boolean = false,
    val error: String? = null,
)

/** Response for `GET /api/v1/read/works/{id}/identify?q=...`. */
@Serializable
data class IdentifySearchResponse(
    @SerialName("work_id")
    val workId: Long = 0,
    val query: String = "",
    val candidates: List<IdentifyCandidate> = emptyList(),
    @SerialName("providers_enabled")
    val providersEnabled: Boolean = false,
    @SerialName("failed_providers")
    val failedProviders: List<MetadataProviderId> = emptyList(),
    @SerialName("provider_status")
    val providerStatus: List<IdentifyProviderStatus> = emptyList(),
)

/** Apply an external metadata candidate to a local work. */
@Serializable
data class ApplyIdentifyRequest(
    val provider: MetadataProviderId,
    @SerialName("provider_id")
    val providerId: String,
    val title: String? = null,
    val overview: String? = null,
    val year: Int? = null,
    @SerialName("cover_url")
    val coverUrl: String? = null,
    val tags: List<String>? = null,
    val authors: List<String>? = null,
    @SerialName("apply_immediately")
    val applyImmediately: Boolean = false,
)

/** Result of applying metadata. */
@Serializable
data class ApplyIdentifyResponse(
    val work: ReadWorkCard,
    val applied: Boolean = false,
    @SerialName("queued_for_review")
    val queuedForReview: Boolean = false,
)
