package dev.vundabar.mobile.feature.reader.novel

import android.content.Context
import android.content.SharedPreferences
import androidx.compose.runtime.Immutable

/**
 * Reading surface presets (Luthesca + Web parity). `Default` follows the active
 * M3 theme (light / dark / AMOLED / cover palette); explicit presets override
 * the reading surface with high-contrast (>= 7:1) color pairs.
 */
enum class ReadingPreset(
    val wire: String,
    val label: String,
    val backgroundArgb: Long?,
    val foregroundArgb: Long?,
    val mutedArgb: Long?,
) {
    Default("default", "App theme", null, null, null),
    WarmPaper("warm-paper", "Warm Paper", 0xFFF9F5EBL, 0xFF241E16L, 0xFF5F5547L),
    Sepia("sepia", "Sepia", 0xFFF1E5CDL, 0xFF352718L, 0xFF6B553DL),
    SoftSage("soft-sage", "Soft Sage", 0xFFEBF1EAL, 0xFF1D2A21L, 0xFF4A5D50L),
    DeepSlate("deep-slate", "Deep Slate", 0xFF181D24L, 0xFFDDE4EEL, 0xFF9AA8BAL),
    OledBlack("oled-black", "OLED Black", 0xFF000000L, 0xFFE6E6E6L, 0xFF9E9E9EL),
    ;

    companion object {
        fun fromWire(value: String?): ReadingPreset =
            entries.firstOrNull { it.wire == value } ?: Default
    }
}

/** Reader typeface options (Web + Luthesca parity, including dyslexia-friendly). */
enum class ReadingFont(
    val wire: String,
    val label: String,
    val letterSpacingSp: Float = 0f,
) {
    Serif("serif", "Serif"),
    Sans("sans", "Sans"),
    Humanist("humanist", "Humanist", letterSpacingSp = 0.25f),
    Slab("slab", "Literary", letterSpacingSp = 0.15f),
    Mono("mono", "Mono"),
    Dyslexic("dyslexic", "Dyslexic", letterSpacingSp = 0.75f),
    ;

    companion object {
        fun fromWire(value: String?): ReadingFont =
            entries.firstOrNull { it.wire == value } ?: Serif
    }
}

/** Horizontal page margin presets for mobile reflowable reading. */
enum class ReadingMargin(
    val wire: String,
    val label: String,
    val horizontalDp: Float,
) {
    Wide("wide", "Wide", 12f),
    Medium("medium", "Medium", 22f),
    Narrow("narrow", "Narrow", 36f),
    ;

    companion object {
        fun fromWire(value: String?): ReadingMargin =
            entries.firstOrNull { it.wire == value } ?: Medium
    }
}

/** Persisted novel reader appearance & typography settings. */
@Immutable
data class NovelReaderPrefs(
    val preset: ReadingPreset = ReadingPreset.Default,
    val font: ReadingFont = ReadingFont.Serif,
    val fontSizeSp: Float = DEFAULT_FONT_SIZE_SP,
    val lineHeightMultiplier: Float = DEFAULT_LINE_HEIGHT,
    val margin: ReadingMargin = ReadingMargin.Medium,
    val scrollMode: Boolean = false,
) {
    fun clamped(): NovelReaderPrefs = copy(
        fontSizeSp = fontSizeSp.coerceIn(MIN_FONT_SIZE_SP, MAX_FONT_SIZE_SP),
        lineHeightMultiplier = lineHeightMultiplier.coerceIn(MIN_LINE_HEIGHT, MAX_LINE_HEIGHT),
    )

    companion object {
        const val MIN_FONT_SIZE_SP = 14f
        const val MAX_FONT_SIZE_SP = 28f
        const val DEFAULT_FONT_SIZE_SP = 18f

        const val MIN_LINE_HEIGHT = 1.35f
        const val MAX_LINE_HEIGHT = 2.0f
        const val DEFAULT_LINE_HEIGHT = 1.6f
    }
}

/** Plain SharedPreferences store for novel reader preferences (no secrets). */
object NovelReaderPrefsStore {
    private const val PREFS = "vundabar_novel_reader"
    private const val KEY_PRESET = "preset"
    private const val KEY_FONT = "font"
    private const val KEY_FONT_SIZE = "font_size_sp"
    private const val KEY_LINE_HEIGHT = "line_height"
    private const val KEY_MARGIN = "margin"
    private const val KEY_SCROLL_MODE = "scroll_mode"

    fun load(context: Context): NovelReaderPrefs {
        val sp: SharedPreferences = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        return NovelReaderPrefs(
            preset = ReadingPreset.fromWire(sp.getString(KEY_PRESET, null)),
            font = ReadingFont.fromWire(sp.getString(KEY_FONT, null)),
            fontSizeSp = sp.getFloat(KEY_FONT_SIZE, NovelReaderPrefs.DEFAULT_FONT_SIZE_SP),
            lineHeightMultiplier = sp.getFloat(KEY_LINE_HEIGHT, NovelReaderPrefs.DEFAULT_LINE_HEIGHT),
            margin = ReadingMargin.fromWire(sp.getString(KEY_MARGIN, null)),
            scrollMode = sp.getBoolean(KEY_SCROLL_MODE, false),
        ).clamped()
    }

    fun save(context: Context, prefs: NovelReaderPrefs) {
        val clean = prefs.clamped()
        context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit()
            .putString(KEY_PRESET, clean.preset.wire)
            .putString(KEY_FONT, clean.font.wire)
            .putFloat(KEY_FONT_SIZE, clean.fontSizeSp)
            .putFloat(KEY_LINE_HEIGHT, clean.lineHeightMultiplier)
            .putString(KEY_MARGIN, clean.margin.wire)
            .putBoolean(KEY_SCROLL_MODE, clean.scrollMode)
            .apply()
    }
}
