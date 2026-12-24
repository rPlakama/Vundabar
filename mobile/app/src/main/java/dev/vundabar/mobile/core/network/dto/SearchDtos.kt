package dev.vundabar.mobile.core.network.dto

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable

@Serializable
enum class SearchMode {
    @SerialName("nucleo")
    Nucleo,

    @SerialName("fts")
    Fts,
}

@Serializable
data class SearchHit(
    val space: MediaSpace = MediaSpace.Watch,
    @SerialName("entry_id")
    val entryId: Long = 0,
    val kind: String = "",
    val title: String = "",
    val subtitle: String? = null,
    val year: Int? = null,
    val overview: String? = null,
    @SerialName("poster_url")
    val posterUrl: String? = null,
    @SerialName("palette_seed")
    val paletteSeed: Long? = null,
    @SerialName("library_id")
    val libraryId: Long = 0,
    @SerialName("library_name")
    val libraryName: String = "",
    val route: String = "",
    val score: Float = 0f,
    @SerialName("matched_tags")
    val matchedTags: List<String> = emptyList(),
) {
    val isSeries: Boolean get() = kind == "series"
}

@Serializable
data class SearchResponse(
    val space: MediaSpace = MediaSpace.Watch,
    val query: String = "",
    val mode: SearchMode = SearchMode.Nucleo,
    @SerialName("include_tags")
    val includeTags: List<String> = emptyList(),
    @SerialName("exclude_tags")
    val excludeTags: List<String> = emptyList(),
    val results: List<SearchHit> = emptyList(),
    val total: Long = 0,
    val fallback: Boolean = false,
    val warning: String? = null,
)

/**
 * Client-side `@tag` / `!@tag` query parser matching the server's search
 * syntax so the search screen can render include/exclude chips from the raw
 * input before (and while) the server responds.
 *
 * Tokens are whitespace separated: `@tag` includes, `!@tag` excludes; the
 * remaining words form the free-text query. Tags are lowercased and deduped;
 * include wins over exclude when both are present.
 */
object SearchQueryParser {
    data class Parsed(
        val text: String,
        val includeTags: List<String>,
        val excludeTags: List<String>,
    ) {
        val isEmpty: Boolean get() = text.isBlank() && includeTags.isEmpty() && excludeTags.isEmpty()
    }

    fun parse(raw: String): Parsed {
        val include = LinkedHashSet<String>()
        val exclude = LinkedHashSet<String>()
        val text = StringBuilder()
        for (token in raw.trim().split(Regex("\\s+"))) {
            if (token.isEmpty()) continue
            when {
                token.startsWith("!@") && token.length > 2 -> {
                    val tag = token.substring(2).lowercase()
                    if (tag !in include) exclude.add(tag)
                }
                token.startsWith("@") && token.length > 1 -> {
                    val tag = token.substring(1).lowercase()
                    include.add(tag)
                    exclude.remove(tag)
                }
                else -> {
                    if (text.isNotEmpty()) text.append(' ')
                    text.append(token)
                }
            }
        }
        return Parsed(text.toString(), include.toList(), exclude.toList())
    }

    /** Re-serialize a parsed query (used to sync the input with chips). */
    fun format(parsed: Parsed): String = buildList {
        addAll(parsed.includeTags.map { "@$it" })
        addAll(parsed.excludeTags.map { "!@$it" })
        if (parsed.text.isNotBlank()) add(parsed.text)
    }.joinToString(" ")
}
