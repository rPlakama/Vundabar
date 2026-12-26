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
 * Client-side `@tag` / `!@tag` / `@Library` / `!@Library` query parser matching
 * the server's `parse_query` syntax so the search screen can render
 * include/exclude chips from the raw input before (and while) the server
 * responds.
 *
 * Directives start at a token boundary with `@` (include) or `!@` (exclude) and
 * run until unquoted whitespace; double quotes group multi-word names and are
 * stripped (`@"Watch A"`, `!@"slow burn"`). An unclosed quote consumes the rest
 * of the query. A bare `@` / `!@` is an empty directive and is dropped from
 * both tags and text, while `foo@bar`, `email@example.com` and `!important`
 * stay free text. Free text is whitespace separated (quoted spans keep spaces).
 *
 * Tags are trimmed, lowercased and deduplicated within each list. A tag may
 * appear in both lists (`@tag !@tag`, as on the server); exclusion wins when
 * the server filters. Toggles edit only their own list.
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
        val textParts = ArrayList<String>()
        var index = 0
        while (index < raw.length) {
            if (raw[index].isWhitespace()) {
                index += 1
                continue
            }
            var isTag = false
            var isExclude = false
            if (raw[index] == '!' && index + 1 < raw.length && raw[index + 1] == '@') {
                isTag = true
                isExclude = true
                index += 2
            } else if (raw[index] == '@') {
                isTag = true
                index += 1
            }
            val buffer = StringBuilder()
            var quoted = false
            if (isTag) {
                while (index < raw.length) {
                    val ch = raw[index]
                    index += 1
                    if (ch == '"') {
                        quoted = !quoted
                        continue
                    }
                    if (ch.isWhitespace() && !quoted) break
                    buffer.append(ch)
                }
                val tag = buffer.toString().trim().lowercase()
                if (tag.isNotEmpty()) {
                    if (isExclude) exclude.add(tag) else include.add(tag)
                }
            } else {
                while (index < raw.length) {
                    val ch = raw[index]
                    if (ch.isWhitespace() && !quoted) break
                    index += 1
                    if (ch == '"') {
                        quoted = !quoted
                        continue
                    }
                    buffer.append(ch)
                }
                val part = buffer.toString().trim()
                if (part.isNotEmpty()) textParts.add(part)
            }
        }
        return Parsed(textParts.joinToString(" "), include.toList(), exclude.toList())
    }

    /**
     * Toggle an include chip: drop the directive when present, otherwise append
     * it. Only [Parsed.includeTags] changes; an identical exclusion is kept
     * (`@tag !@tag` stays both until each chip is removed).
     */
    fun toggleInclude(parsed: Parsed, tag: String): Parsed {
        val key = tag.trim().lowercase()
        if (key.isEmpty()) return parsed
        val next = if (key in parsed.includeTags) {
            parsed.includeTags.filterNot { it == key }
        } else {
            (parsed.includeTags + key).distinct()
        }
        return parsed.copy(includeTags = next)
    }

    /** Toggle an exclude chip; only [Parsed.excludeTags] changes. */
    fun toggleExclude(parsed: Parsed, tag: String): Parsed {
        val key = tag.trim().lowercase()
        if (key.isEmpty()) return parsed
        val next = if (key in parsed.excludeTags) {
            parsed.excludeTags.filterNot { it == key }
        } else {
            (parsed.excludeTags + key).distinct()
        }
        return parsed.copy(excludeTags = next)
    }

    /**
     * Render a chip / matched-tag label: multi-word names are quoted so the
     * label parses back to the same tag (`@"Watch A"`, `!@"Read B"`).
     */
    fun formatTag(tag: String, exclude: Boolean = false): String {
        val value = tag.trim()
        val body = if (value.any { it.isWhitespace() }) "\"$value\"" else value
        return if (exclude) "!@$body" else "@$body"
    }

    /**
     * Re-serialize a parsed query (used to sync the input with chips): include
     * directives first, then excludes, then free text. Multi-word tags are
     * quoted; free text is quoted only when re-parsing it verbatim would change
     * the result (e.g. a text token starting with `@` came from a quoted span),
     * so `parse(format(parsed)) == parsed`.
     */
    fun format(parsed: Parsed): String = buildList {
        addAll(parsed.includeTags.map { formatTag(it, exclude = false) })
        addAll(parsed.excludeTags.map { formatTag(it, exclude = true) })
        if (parsed.text.isNotBlank()) add(formatText(parsed.text))
    }.joinToString(" ")

    private fun formatText(text: String): String {
        val reparsed = parse(text)
        val staysText = reparsed.text == text &&
            reparsed.includeTags.isEmpty() &&
            reparsed.excludeTags.isEmpty()
        return if (staysText) text else "\"$text\""
    }
}
