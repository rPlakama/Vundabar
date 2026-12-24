package dev.vundabar.mobile.core.network

import dev.vundabar.mobile.core.network.dto.SseEvent
import dev.vundabar.mobile.core.network.dto.VundabarJson

/**
 * Incremental Server-Sent Events frame parser (WHATWG `text/event-stream`).
 *
 * Feed one decoded line at a time; [feedLine] returns the accumulated `data:`
 * payload when a blank line terminates an event, otherwise `null`. Comment
 * lines (`:keep-alive`), `event:`, `id:` and `retry:` fields are ignored
 * because Vundabar carries the event name inside the JSON payload (`"type"`).
 * Multiple `data:` lines are joined with `\n`. Pure Kotlin: JVM-testable.
 */
class SseFrameParser {
    private val data = StringBuilder()

    fun feedLine(rawLine: String): String? {
        val line = rawLine.trimEnd('\r')
        if (line.isEmpty()) {
            if (data.isEmpty()) return null
            val payload = data.toString()
            data.setLength(0)
            return payload
        }
        if (line.startsWith(":")) return null
        val colon = line.indexOf(':')
        val field = if (colon < 0) line else line.substring(0, colon)
        var value = if (colon < 0) "" else line.substring(colon + 1)
        if (value.startsWith(" ")) value = value.substring(1)
        when (field) {
            "data" -> {
                if (data.isNotEmpty()) data.append('\n')
                data.append(value)
            }
            else -> Unit
        }
        return null
    }

    fun reset() {
        data.setLength(0)
    }

    companion object {
        /** Decode one SSE `data:` payload into a typed event; unknown types are ignored. */
        fun decode(payload: String): SseEvent? = runCatching {
            VundabarJson.decodeFromString(SseEvent.serializer(), payload)
        }.getOrNull()
    }
}
