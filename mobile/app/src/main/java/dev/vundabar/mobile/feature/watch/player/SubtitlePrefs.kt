package dev.vundabar.mobile.feature.watch.player

import android.content.Context
import android.content.SharedPreferences
import android.graphics.Color
import android.graphics.Typeface
import androidx.compose.runtime.Immutable
import androidx.media3.common.util.UnstableApi
import androidx.media3.ui.CaptionStyleCompat
import androidx.media3.ui.SubtitleView
import dagger.hilt.android.qualifiers.ApplicationContext
import javax.inject.Inject
import javax.inject.Singleton
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

/** Subtitle track auto-selection mode (1:1 with Vundabar Web & server). */
enum class SubtitleSelectionMode(val wire: String, val label: String) {
    Default("default", "Default"),
    Smart("smart", "Smart"),
    Always("always", "Always"),
    ForcedOnly("forced_only", "Forced only"),
    None("none", "Off"),
    ;

    companion object {
        fun fromWire(value: String?): SubtitleSelectionMode =
            entries.firstOrNull { it.wire == value } ?: Default
    }
}

/** Whether subtitle appearance uses Android system caption settings or Vundabar custom styling. */
enum class SubtitleStyleMode(val wire: String, val label: String) {
    System("system", "System default"),
    Custom("custom", "Custom"),
    ;

    companion object {
        fun fromWire(value: String?): SubtitleStyleMode =
            entries.firstOrNull { it.wire == value } ?: Custom
    }
}

/** Subtitle text scale presets (Web parity). */
enum class SubtitleTextSize(val wire: String, val label: String, val scale: Float, val previewSp: Float) {
    Small("small", "Small", 0.8f, 13f),
    Normal("normal", "Normal", 1.0f, 16f),
    Large("large", "Large", 1.25f, 20f),
    ExtraLarge("xlarge", "Extra large", 1.5f, 24f),
    ;

    companion object {
        fun fromWire(value: String?): SubtitleTextSize =
            entries.firstOrNull { it.wire == value } ?: Normal
    }
}

/** Subtitle typeface presets. */
enum class SubtitleFontFamily(val wire: String, val label: String, val typeface: Typeface) {
    Sans("sans", "Sans", Typeface.SANS_SERIF),
    Serif("serif", "Serif", Typeface.SERIF),
    Mono("mono", "Mono", Typeface.MONOSPACE),
    ;

    companion object {
        fun fromWire(value: String?): SubtitleFontFamily =
            entries.firstOrNull { it.wire == value } ?: Sans
    }
}

/** Subtitle foreground color presets. */
enum class SubtitleTextColor(val wire: String, val label: String, val argb: Int) {
    White("white", "White", Color.WHITE),
    Yellow("yellow", "Yellow", Color.rgb(0xFF, 0xEB, 0x3B)),
    Cyan("cyan", "Cyan", Color.rgb(0x80, 0xDE, 0xEA)),
    Green("green", "Green", Color.rgb(0xA5, 0xD6, 0xA7)),
    ;

    companion object {
        fun fromWire(value: String?): SubtitleTextColor =
            entries.firstOrNull { it.wire == value } ?: White
    }
}

/** Subtitle drop shadow / outline edge style. */
enum class SubtitleEdgeStyle(val wire: String, val label: String, val edgeType: Int) {
    None("none", "None", CaptionStyleCompat.EDGE_TYPE_NONE),
    DropShadow("drop_shadow", "Drop shadow", CaptionStyleCompat.EDGE_TYPE_DROP_SHADOW),
    Outline("outline", "Outline", CaptionStyleCompat.EDGE_TYPE_OUTLINE),
    Raised("raised", "Raised", CaptionStyleCompat.EDGE_TYPE_RAISED),
    ;

    companion object {
        fun fromWire(value: String?): SubtitleEdgeStyle =
            entries.firstOrNull { it.wire == value } ?: DropShadow
    }
}

/** Subtitle caption box background opacity. */
enum class SubtitleBackground(val wire: String, val label: String, val argb: Int) {
    None("none", "None", Color.TRANSPARENT),
    Translucent("translucent", "Semi-transparent", Color.argb(0x99, 0x00, 0x00, 0x00)),
    Solid("solid", "Solid black", Color.BLACK),
    ;

    companion object {
        fun fromWire(value: String?): SubtitleBackground =
            entries.firstOrNull { it.wire == value } ?: Translucent
    }
}

/** Persisted per-device subtitle selection & appearance settings. */
@Immutable
data class SubtitlePrefs(
    val selectionMode: SubtitleSelectionMode = SubtitleSelectionMode.Default,
    val preferredLanguage: String = "",
    val styleMode: SubtitleStyleMode = SubtitleStyleMode.Custom,
    val textSize: SubtitleTextSize = SubtitleTextSize.Normal,
    val fontFamily: SubtitleFontFamily = SubtitleFontFamily.Sans,
    val textColor: SubtitleTextColor = SubtitleTextColor.White,
    val edgeStyle: SubtitleEdgeStyle = SubtitleEdgeStyle.DropShadow,
    val background: SubtitleBackground = SubtitleBackground.Translucent,
) {
    @UnstableApi
    fun applyTo(subtitleView: SubtitleView?) {
        if (subtitleView == null) return
        if (styleMode == SubtitleStyleMode.System) {
            subtitleView.setUserDefaultStyle()
            subtitleView.setUserDefaultTextSize()
            return
        }
        val style = CaptionStyleCompat(
            textColor.argb,
            background.argb,
            Color.TRANSPARENT,
            edgeStyle.edgeType,
            Color.BLACK,
            fontFamily.typeface,
        )
        subtitleView.setStyle(style)
        subtitleView.setFractionalTextSize(SubtitleView.DEFAULT_TEXT_SIZE_FRACTION * textSize.scale)
    }
}

/** SharedPreferences-backed store for subtitle preferences (no secrets). */
@Singleton
class SubtitlePrefsStore @Inject constructor(
    @ApplicationContext context: Context,
) {
    private val sp: SharedPreferences = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
    private val _state = MutableStateFlow(load())
    val state: StateFlow<SubtitlePrefs> = _state.asStateFlow()

    fun current(): SubtitlePrefs = _state.value

    fun update(transform: (SubtitlePrefs) -> SubtitlePrefs) {
        val next = transform(_state.value)
        if (next == _state.value) return
        sp.edit()
            .putString(KEY_SELECTION_MODE, next.selectionMode.wire)
            .putString(KEY_PREFERRED_LANG, next.preferredLanguage.trim())
            .putString(KEY_STYLE_MODE, next.styleMode.wire)
            .putString(KEY_TEXT_SIZE, next.textSize.wire)
            .putString(KEY_FONT_FAMILY, next.fontFamily.wire)
            .putString(KEY_TEXT_COLOR, next.textColor.wire)
            .putString(KEY_EDGE_STYLE, next.edgeStyle.wire)
            .putString(KEY_BACKGROUND, next.background.wire)
            .apply()
        _state.value = next
    }

    fun reset() = update { SubtitlePrefs() }

    private fun load(): SubtitlePrefs = SubtitlePrefs(
        selectionMode = SubtitleSelectionMode.fromWire(sp.getString(KEY_SELECTION_MODE, null)),
        preferredLanguage = sp.getString(KEY_PREFERRED_LANG, "")?.trim().orEmpty(),
        styleMode = SubtitleStyleMode.fromWire(sp.getString(KEY_STYLE_MODE, null)),
        textSize = SubtitleTextSize.fromWire(sp.getString(KEY_TEXT_SIZE, null)),
        fontFamily = SubtitleFontFamily.fromWire(sp.getString(KEY_FONT_FAMILY, null)),
        textColor = SubtitleTextColor.fromWire(sp.getString(KEY_TEXT_COLOR, null)),
        edgeStyle = SubtitleEdgeStyle.fromWire(sp.getString(KEY_EDGE_STYLE, null)),
        background = SubtitleBackground.fromWire(sp.getString(KEY_BACKGROUND, null)),
    )

    private companion object {
        const val PREFS = "vundabar_subtitle_prefs"
        const val KEY_SELECTION_MODE = "selection_mode"
        const val KEY_PREFERRED_LANG = "preferred_lang"
        const val KEY_STYLE_MODE = "style_mode"
        const val KEY_TEXT_SIZE = "text_size"
        const val KEY_FONT_FAMILY = "font_family"
        const val KEY_TEXT_COLOR = "text_color"
        const val KEY_EDGE_STYLE = "edge_style"
        const val KEY_BACKGROUND = "background"
    }
}
