package dev.vundabar.mobile.core.network.dto

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable

/** One AO3 tag entry from the local cache or live AO3 lookup. */
@Serializable
data class Ao3TagEntry(
    val name: String,
    val kind: String = "tag",
    val canonical: Boolean = false,
    @SerialName("canonical_name")
    val canonicalName: String? = null,
    @SerialName("work_count")
    val workCount: Long? = null,
    @SerialName("use_count")
    val useCount: Long = 1L,
    val source: String = "observed",
)

@Serializable
data class Ao3AutocompleteResponse(
    val term: String = "",
    val kind: String = "tag",
    val source: String = "cache",
    val hits: List<Ao3TagEntry> = emptyList(),
    val warning: String? = null,
)

@Serializable
data class Ao3KnownTagsResponse(
    val tags: List<Ao3TagEntry> = emptyList(),
    val total: Long = 0L,
    val counts: Map<String, Long> = emptyMap(),
)

@Serializable
data class Ao3TagSearchResponse(
    val query: String = "",
    val kind: String? = null,
    val source: String = "cache",
    val tags: List<Ao3TagEntry> = emptyList(),
    val warning: String? = null,
)

@Serializable
data class Ao3TagWorksResponse(
    val tag: String = "",
    @SerialName("canonical_tag")
    val canonicalTag: String? = null,
    val results: List<Ao3WorkCard> = emptyList(),
    val page: Int = 1,
    val total: Long? = null,
    val source: String = "remote",
    val warning: String? = null,
)
