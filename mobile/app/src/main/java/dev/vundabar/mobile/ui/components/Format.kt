package dev.vundabar.mobile.ui.components

/** Shared completion thresholds matching server/web progress semantics. */
object ProgressThresholds {
    const val COMPLETE_PCT: Double = 99.5
    const val COMPLETE_FRACTION: Double = COMPLETE_PCT / 100.0
}

/** Format milliseconds as `m:ss` or `h:mm:ss` (playback timelines, durations). */
fun formatDuration(ms: Long): String {
    val totalSeconds = (ms.coerceAtLeast(0) / 1000)
    val seconds = totalSeconds % 60
    val minutes = (totalSeconds / 60) % 60
    val hours = totalSeconds / 3600
    return if (hours > 0) {
        "%d:%02d:%02d".format(hours, minutes, seconds)
    } else {
        "%d:%02d".format(minutes, seconds)
    }
}

/** Compact human duration for cards (`1h 24m`, `42m`). */
fun formatRuntime(ms: Long): String {
    val totalMinutes = (ms.coerceAtLeast(0) / 60_000)
    val hours = totalMinutes / 60
    val minutes = totalMinutes % 60
    return when {
        hours > 0 && minutes > 0 -> "${hours}h ${minutes}m"
        hours > 0 -> "${hours}h"
        else -> "${minutes}m"
    }
}

/** Format a byte count (`12.4 MiB`). */
fun formatBytes(bytes: Long): String {
    if (bytes < 1024) return "$bytes B"
    val units = listOf("KiB", "MiB", "GiB", "TiB")
    var value = bytes.toDouble() / 1024.0
    var index = 0
    while (value >= 1024.0 && index < units.lastIndex) {
        value /= 1024.0
        index += 1
    }
    return "%.1f %s".format(value, units[index])
}

/** Format a percentage (0..100) as integer text. */
fun formatPct(pct: Double): String = "${pct.coerceIn(0.0, 100.0).toInt()}%"

/** Format a Unix-ms timestamp as a short elapsed-time label relative to now. */
fun formatRelativeAge(ms: Long, nowMs: Long = System.currentTimeMillis(), zeroLabel: String = "never"): String {
    if (ms <= 0L) return zeroLabel
    val elapsedSeconds = ((nowMs - ms).coerceAtLeast(0L)) / 1000L
    val days = elapsedSeconds / 86_400L
    return when {
        days > 0L -> "${days}d ago"
        elapsedSeconds >= 3_600L -> "${elapsedSeconds / 3_600L}h ago"
        elapsedSeconds >= 60L -> "${elapsedSeconds / 60L}m ago"
        else -> "just now"
    }
}
