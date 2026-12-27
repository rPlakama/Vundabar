package dev.vundabar.mobile.feature.ao3

/**
 * Pure normalization helpers for the AO3 tag filter input.
 *
 * Tags are serialized as AO3's comma-separated `work_search[other_tag_names]`
 * value while the UI renders each selected tag as a removable chip and keeps
 * the input empty for the next entry. Mirrors web `ao3_tag_list.js`.
 */
object Ao3TagList {
    fun parse(raw: String?): List<String> = parse(listOfNotNull(raw))

    fun parse(values: List<String>): List<String> {
        val seen = HashSet<String>()
        val out = ArrayList<String>()
        for (value in values) {
            for (part in value.split(',')) {
                val tag = part.trim()
                if (tag.isEmpty()) continue
                if (!seen.add(tag.lowercase())) continue
                out.add(tag)
            }
        }
        return out
    }

    fun join(tags: List<String>): String = parse(tags).joinToString(", ")

    fun add(tags: List<String>, raw: String?): List<String> = parse(parse(tags) + listOfNotNull(raw))

    fun remove(tags: List<String>, tag: String): List<String> {
        val needle = tag.trim()
        if (needle.isEmpty()) return parse(tags)
        return parse(tags).filterNot { it.equals(needle, ignoreCase = true) }
    }
}
