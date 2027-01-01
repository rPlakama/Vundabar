package dev.vundabar.mobile.core.network.dto

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.longOrNull
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.RequestBody
import okhttp3.RequestBody.Companion.toRequestBody

/**
 * Synchronized per-account user preferences DTOs
 * (`GET|PATCH /api/v1/account/preferences`).
 *
 * Mirrors `server/crates/vundabar-types/src/preferences.rs` 1:1.
 */
const val PREFERENCES_SCHEMA_VERSION: Int = 1

private val PreferencesPatchJson: Json = Json {
    ignoreUnknownKeys = true
    isLenient = true
    explicitNulls = true
    encodeDefaults = false
}

private val JsonMediaType = "application/json; charset=utf-8".toMediaType()
private val StrictHexAccentRegex = Regex("^#[0-9a-f]{6}$")

@Serializable
enum class ThemeMode(val wire: String) {
    @SerialName("auto")
    Auto("auto"),

    @SerialName("dark")
    Dark("dark"),

    @SerialName("light")
    Light("light"),
    ;

    companion object {
        fun fromWire(value: String?): ThemeMode? =
            entries.firstOrNull { it.wire == value }
    }
}

@Serializable
data class ThemePreferencesDto(
    val mode: ThemeMode = ThemeMode.Auto,
    @SerialName("amoled_dark")
    val amoledDark: Boolean = false,
    @SerialName("accent_hex")
    val accentHex: String? = null,
    @SerialName("dynamic_cover_palette")
    val dynamicCoverPalette: Boolean = true,
)

@Serializable
data class PlaybackPreferencesDto(
    @SerialName("audio_language")
    val audioLanguage: String? = null,
    @SerialName("subtitle_language")
    val subtitleLanguage: String? = null,
    @SerialName("subtitle_mode")
    val subtitleMode: SubtitleMode = SubtitleMode.Auto,
    @SerialName("auto_play_next")
    val autoPlayNext: Boolean = true,
)

@Serializable
enum class SubtitleStyleModeDto(val wire: String) {
    @SerialName("system")
    System("system"),

    @SerialName("custom")
    Custom("custom"),

    @SerialName("large")
    Large("large"),

    @SerialName("contrast")
    Contrast("contrast"),
    ;

    companion object {
        fun fromWire(value: String?): SubtitleStyleModeDto? =
            entries.firstOrNull { it.wire == value }
    }
}

@Serializable
enum class SubtitleTextSizeDto(val wire: String) {
    @SerialName("smaller")
    Smaller("smaller"),

    @SerialName("small")
    Small("small"),

    @SerialName("normal")
    Normal("normal"),

    @SerialName("large")
    Large("large"),

    @SerialName("extra_large")
    ExtraLarge("extra_large"),
    ;

    companion object {
        fun fromWire(value: String?): SubtitleTextSizeDto? =
            entries.firstOrNull { it.wire == value }
    }
}

@Serializable
enum class SubtitleFontFamilyDto(val wire: String) {
    @SerialName("default")
    Default("default"),

    @SerialName("serif")
    Serif("serif"),

    @SerialName("mono")
    Mono("mono"),

    @SerialName("casual")
    Casual("casual"),
    ;

    companion object {
        fun fromWire(value: String?): SubtitleFontFamilyDto? =
            entries.firstOrNull { it.wire == value }
    }
}

@Serializable
enum class SubtitleTextWeightDto(val wire: String) {
    @SerialName("normal")
    Normal("normal"),

    @SerialName("bold")
    Bold("bold"),
    ;

    companion object {
        fun fromWire(value: String?): SubtitleTextWeightDto? =
            entries.firstOrNull { it.wire == value }
    }
}

@Serializable
enum class SubtitleTextColorDto(val wire: String) {
    @SerialName("white")
    White("white"),

    @SerialName("yellow")
    Yellow("yellow"),

    @SerialName("cyan")
    Cyan("cyan"),

    @SerialName("silver")
    Silver("silver"),

    @SerialName("green")
    Green("green"),
    ;

    companion object {
        fun fromWire(value: String?): SubtitleTextColorDto? =
            entries.firstOrNull { it.wire == value }
    }
}

@Serializable
enum class SubtitleEdgeStyleDto(val wire: String) {
    @SerialName("drop_shadow")
    DropShadow("drop_shadow"),

    @SerialName("outline")
    Outline("outline"),

    @SerialName("raised")
    Raised("raised"),

    @SerialName("depressed")
    Depressed("depressed"),

    @SerialName("none")
    None("none"),
    ;

    companion object {
        fun fromWire(value: String?): SubtitleEdgeStyleDto? =
            entries.firstOrNull { it.wire == value }
    }
}

@Serializable
enum class SubtitleBackgroundDto(val wire: String) {
    @SerialName("none")
    None("none"),

    @SerialName("semi")
    Semi("semi"),

    @SerialName("black")
    Black("black"),

    @SerialName("gray")
    Gray("gray"),
    ;

    companion object {
        fun fromWire(value: String?): SubtitleBackgroundDto? =
            entries.firstOrNull { it.wire == value }
    }
}

@Serializable
enum class SubtitlePositionDto(val wire: String) {
    @SerialName("bottom")
    Bottom("bottom"),

    @SerialName("lower")
    Lower("lower"),

    @SerialName("top")
    Top("top"),
    ;

    companion object {
        fun fromWire(value: String?): SubtitlePositionDto? =
            entries.firstOrNull { it.wire == value }
    }
}

@Serializable
data class SubtitleStylePreferencesDto(
    val mode: SubtitleStyleModeDto = SubtitleStyleModeDto.System,
    @SerialName("text_size")
    val textSize: SubtitleTextSizeDto = SubtitleTextSizeDto.Normal,
    @SerialName("font_family")
    val fontFamily: SubtitleFontFamilyDto = SubtitleFontFamilyDto.Default,
    @SerialName("text_weight")
    val textWeight: SubtitleTextWeightDto = SubtitleTextWeightDto.Normal,
    @SerialName("text_color")
    val textColor: SubtitleTextColorDto = SubtitleTextColorDto.White,
    @SerialName("edge_style")
    val edgeStyle: SubtitleEdgeStyleDto = SubtitleEdgeStyleDto.DropShadow,
    val background: SubtitleBackgroundDto = SubtitleBackgroundDto.None,
    val position: SubtitlePositionDto = SubtitlePositionDto.Bottom,
    @SerialName("prefer_plain_subtitles")
    val preferPlainSubtitles: Boolean = false,
)

@Serializable
data class UserPreferencesDto(
    @SerialName("schema_version")
    val schemaVersion: Int = PREFERENCES_SCHEMA_VERSION,
    val revision: Long = 0,
    @SerialName("updated_at")
    val updatedAt: Long = 0,
    @SerialName("ui_language")
    val uiLanguage: String? = null,
    val theme: ThemePreferencesDto = ThemePreferencesDto(),
    val playback: PlaybackPreferencesDto = PlaybackPreferencesDto(),
    val subtitles: SubtitleStylePreferencesDto = SubtitleStylePreferencesDto(),
)

/**
 * Three-state patch field distinguishing omitted ([Unchanged]), explicit JSON
 * `null` ([Clear]), and a concrete replacement ([Set]).
 */
sealed interface PatchField<out T> {
    data object Unchanged : PatchField<Nothing>
    data object Clear : PatchField<Nothing>
    data class Set<T>(val value: T) : PatchField<T>

    val isSet: Boolean get() = this !is Unchanged
}

fun <T> PatchField<T>.mergeWith(newer: PatchField<T>): PatchField<T> =
    if (newer is PatchField.Unchanged) this else newer

data class ThemePreferencesPatchDto(
    val mode: ThemeMode? = null,
    val amoledDark: Boolean? = null,
    val accentHex: PatchField<String> = PatchField.Unchanged,
    val dynamicCoverPalette: Boolean? = null,
) {
    fun isEmpty(): Boolean {
        val hasValidAccent = when (accentHex) {
            PatchField.Unchanged -> false
            PatchField.Clear -> true
            is PatchField.Set -> normalizeAccentHex(accentHex.value) != null
        }
        return mode == null && amoledDark == null && !hasValidAccent && dynamicCoverPalette == null
    }

    fun mergeWith(newer: ThemePreferencesPatchDto): ThemePreferencesPatchDto = ThemePreferencesPatchDto(
        mode = newer.mode ?: mode,
        amoledDark = newer.amoledDark ?: amoledDark,
        accentHex = accentHex.mergeWith(newer.accentHex),
        dynamicCoverPalette = newer.dynamicCoverPalette ?: dynamicCoverPalette,
    )

    fun toJsonObject(): JsonObject = buildJsonObject {
        mode?.let { put("mode", JsonPrimitive(it.wire)) }
        amoledDark?.let { put("amoled_dark", JsonPrimitive(it)) }
        when (accentHex) {
            PatchField.Unchanged -> Unit
            PatchField.Clear -> put("accent_hex", JsonNull)
            is PatchField.Set -> normalizeAccentHex(accentHex.value)?.let {
                put("accent_hex", JsonPrimitive(it))
            }
        }
        dynamicCoverPalette?.let { put("dynamic_cover_palette", JsonPrimitive(it)) }
    }

    companion object {
        fun fromJsonObject(obj: JsonObject): ThemePreferencesPatchDto {
            val accent: PatchField<String> = if ("accent_hex" !in obj) {
                PatchField.Unchanged
            } else {
                when (val el = obj["accent_hex"]) {
                    null, JsonNull -> PatchField.Clear
                    is JsonPrimitive -> {
                        if (!el.isString) {
                            PatchField.Unchanged
                        } else {
                            val raw = el.content.trim()
                            if (raw.isEmpty()) {
                                PatchField.Clear
                            } else {
                                normalizeAccentHex(raw)?.let { PatchField.Set(it) }
                                    ?: PatchField.Unchanged
                            }
                        }
                    }
                    else -> PatchField.Unchanged
                }
            }
            return ThemePreferencesPatchDto(
                mode = obj["mode"]?.asStringOrNull()?.let(ThemeMode::fromWire),
                amoledDark = obj["amoled_dark"]?.asBooleanOrNull(),
                accentHex = accent,
                dynamicCoverPalette = obj["dynamic_cover_palette"]?.asBooleanOrNull(),
            )
        }
    }
}

data class PlaybackPreferencesPatchDto(
    val audioLanguage: PatchField<String> = PatchField.Unchanged,
    val subtitleLanguage: PatchField<String> = PatchField.Unchanged,
    val subtitleMode: SubtitleMode? = null,
    val autoPlayNext: Boolean? = null,
) {
    fun isEmpty(): Boolean =
        !audioLanguage.isSet && !subtitleLanguage.isSet && subtitleMode == null && autoPlayNext == null

    fun mergeWith(newer: PlaybackPreferencesPatchDto): PlaybackPreferencesPatchDto = PlaybackPreferencesPatchDto(
        audioLanguage = audioLanguage.mergeWith(newer.audioLanguage),
        subtitleLanguage = subtitleLanguage.mergeWith(newer.subtitleLanguage),
        subtitleMode = newer.subtitleMode ?: subtitleMode,
        autoPlayNext = newer.autoPlayNext ?: autoPlayNext,
    )

    fun toJsonObject(): JsonObject = buildJsonObject {
        putNullableTag("audio_language", audioLanguage)
        putNullableTag("subtitle_language", subtitleLanguage)
        subtitleMode?.let { put("subtitle_mode", JsonPrimitive(it.wire)) }
        autoPlayNext?.let { put("auto_play_next", JsonPrimitive(it)) }
    }

    companion object {
        fun fromJsonObject(obj: JsonObject): PlaybackPreferencesPatchDto = PlaybackPreferencesPatchDto(
            audioLanguage = parseNullableTag(obj, "audio_language"),
            subtitleLanguage = parseNullableTag(obj, "subtitle_language"),
            subtitleMode = obj["subtitle_mode"]?.asStringOrNull()?.let { wire ->
                SubtitleMode.entries.firstOrNull { it.wire == wire }
            },
            autoPlayNext = obj["auto_play_next"]?.asBooleanOrNull(),
        )
    }
}

data class SubtitleStylePreferencesPatchDto(
    val mode: SubtitleStyleModeDto? = null,
    val textSize: SubtitleTextSizeDto? = null,
    val fontFamily: SubtitleFontFamilyDto? = null,
    val textWeight: SubtitleTextWeightDto? = null,
    val textColor: SubtitleTextColorDto? = null,
    val edgeStyle: SubtitleEdgeStyleDto? = null,
    val background: SubtitleBackgroundDto? = null,
    val position: SubtitlePositionDto? = null,
    val preferPlainSubtitles: Boolean? = null,
) {
    fun isEmpty(): Boolean =
        mode == null &&
            textSize == null &&
            fontFamily == null &&
            textWeight == null &&
            textColor == null &&
            edgeStyle == null &&
            background == null &&
            position == null &&
            preferPlainSubtitles == null

    fun mergeWith(newer: SubtitleStylePreferencesPatchDto): SubtitleStylePreferencesPatchDto =
        SubtitleStylePreferencesPatchDto(
            mode = newer.mode ?: mode,
            textSize = newer.textSize ?: textSize,
            fontFamily = newer.fontFamily ?: fontFamily,
            textWeight = newer.textWeight ?: textWeight,
            textColor = newer.textColor ?: textColor,
            edgeStyle = newer.edgeStyle ?: edgeStyle,
            background = newer.background ?: background,
            position = newer.position ?: position,
            preferPlainSubtitles = newer.preferPlainSubtitles ?: preferPlainSubtitles,
        )

    fun toJsonObject(): JsonObject = buildJsonObject {
        mode?.let { put("mode", JsonPrimitive(it.wire)) }
        textSize?.let { put("text_size", JsonPrimitive(it.wire)) }
        fontFamily?.let { put("font_family", JsonPrimitive(it.wire)) }
        textWeight?.let { put("text_weight", JsonPrimitive(it.wire)) }
        textColor?.let { put("text_color", JsonPrimitive(it.wire)) }
        edgeStyle?.let { put("edge_style", JsonPrimitive(it.wire)) }
        background?.let { put("background", JsonPrimitive(it.wire)) }
        position?.let { put("position", JsonPrimitive(it.wire)) }
        preferPlainSubtitles?.let { put("prefer_plain_subtitles", JsonPrimitive(it)) }
    }

    companion object {
        fun fromJsonObject(obj: JsonObject): SubtitleStylePreferencesPatchDto =
            SubtitleStylePreferencesPatchDto(
                mode = obj["mode"]?.asStringOrNull()?.let(SubtitleStyleModeDto::fromWire),
                textSize = obj["text_size"]?.asStringOrNull()?.let(SubtitleTextSizeDto::fromWire),
                fontFamily = obj["font_family"]?.asStringOrNull()?.let(SubtitleFontFamilyDto::fromWire),
                textWeight = obj["text_weight"]?.asStringOrNull()?.let(SubtitleTextWeightDto::fromWire),
                textColor = obj["text_color"]?.asStringOrNull()?.let(SubtitleTextColorDto::fromWire),
                edgeStyle = obj["edge_style"]?.asStringOrNull()?.let(SubtitleEdgeStyleDto::fromWire),
                background = obj["background"]?.asStringOrNull()?.let(SubtitleBackgroundDto::fromWire),
                position = obj["position"]?.asStringOrNull()?.let(SubtitlePositionDto::fromWire),
                preferPlainSubtitles = obj["prefer_plain_subtitles"]?.asBooleanOrNull(),
            )
    }
}

/**
 * Partial update body for `PATCH /api/v1/account/preferences`.
 *
 * Uses explicit `JsonObject` serialization with `explicitNulls = true` so
 * `PatchField.Clear` always emits `"field":null` on the wire even though the
 * shared Retrofit `VundabarJson` sets `explicitNulls = false`.
 */
data class UserPreferencesPatchDto(
    val baseRevision: Long? = null,
    val uiLanguage: PatchField<String> = PatchField.Unchanged,
    val theme: ThemePreferencesPatchDto? = null,
    val playback: PlaybackPreferencesPatchDto? = null,
    val subtitles: SubtitleStylePreferencesPatchDto? = null,
) {
    fun isEmpty(): Boolean =
        !uiLanguage.isSet &&
            (theme == null || theme.isEmpty()) &&
            (playback == null || playback.isEmpty()) &&
            (subtitles == null || subtitles.isEmpty())

    fun withBaseRevision(revision: Long?): UserPreferencesPatchDto = copy(baseRevision = revision)

    fun mergeWith(newer: UserPreferencesPatchDto): UserPreferencesPatchDto {
        val mergedTheme = when {
            theme == null -> newer.theme?.takeUnless { it.isEmpty() }
            newer.theme == null -> theme.takeUnless { it.isEmpty() }
            else -> theme.mergeWith(newer.theme).takeUnless { it.isEmpty() }
        }
        val mergedPlayback = when {
            playback == null -> newer.playback?.takeUnless { it.isEmpty() }
            newer.playback == null -> playback.takeUnless { it.isEmpty() }
            else -> playback.mergeWith(newer.playback).takeUnless { it.isEmpty() }
        }
        val mergedSubtitles = when {
            subtitles == null -> newer.subtitles?.takeUnless { it.isEmpty() }
            newer.subtitles == null -> subtitles.takeUnless { it.isEmpty() }
            else -> subtitles.mergeWith(newer.subtitles).takeUnless { it.isEmpty() }
        }
        return UserPreferencesPatchDto(
            baseRevision = newer.baseRevision ?: baseRevision,
            uiLanguage = uiLanguage.mergeWith(newer.uiLanguage),
            theme = mergedTheme,
            playback = mergedPlayback,
            subtitles = mergedSubtitles,
        )
    }

    fun toJsonObject(includeBaseRevision: Boolean = true): JsonObject = buildJsonObject {
        if (includeBaseRevision) {
            baseRevision?.let { put("base_revision", JsonPrimitive(it)) }
        }
        putNullableTag("ui_language", uiLanguage)
        theme?.toJsonObject()?.takeIf { it.isNotEmpty() }?.let { put("theme", it) }
        playback?.toJsonObject()?.takeIf { it.isNotEmpty() }?.let { put("playback", it) }
        subtitles?.toJsonObject()?.takeIf { it.isNotEmpty() }?.let { put("subtitles", it) }
    }

    fun encodeToJsonString(includeBaseRevision: Boolean = true): String =
        PreferencesPatchJson.encodeToString(JsonObject.serializer(), toJsonObject(includeBaseRevision))

    fun toRequestBody(includeBaseRevision: Boolean = true): RequestBody =
        encodeToJsonString(includeBaseRevision).toRequestBody(JsonMediaType)

    companion object {
        val Empty: UserPreferencesPatchDto = UserPreferencesPatchDto()

        fun decodeFromJsonString(raw: String): UserPreferencesPatchDto? = runCatching {
            val obj = PreferencesPatchJson.parseToJsonElement(raw).jsonObject
            UserPreferencesPatchDto(
                baseRevision = obj["base_revision"]?.asLongOrNull(),
                uiLanguage = parseNullableTag(obj, "ui_language"),
                theme = (obj["theme"] as? JsonObject)?.let(ThemePreferencesPatchDto::fromJsonObject)
                    ?.takeUnless { it.isEmpty() },
                playback = (obj["playback"] as? JsonObject)?.let(PlaybackPreferencesPatchDto::fromJsonObject)
                    ?.takeUnless { it.isEmpty() },
                subtitles = (obj["subtitles"] as? JsonObject)?.let(SubtitleStylePreferencesPatchDto::fromJsonObject)
                    ?.takeUnless { it.isEmpty() },
            )
        }.getOrNull()
    }
}

fun normalizeAccentHex(raw: String?): String? {
    val normalized = raw?.trim()?.lowercase()?.takeIf { it.isNotEmpty() } ?: return null
    return normalized.takeIf { StrictHexAccentRegex.matches(it) }
}

fun normalizePreferenceTag(raw: String?): String? =
    raw?.trim()?.replace('_', '-')?.lowercase()?.takeIf { it.isNotEmpty() }

private fun kotlinx.serialization.json.JsonObjectBuilder.putNullableTag(
    key: String,
    field: PatchField<String>,
) {
    when (field) {
        PatchField.Unchanged -> Unit
        PatchField.Clear -> put(key, JsonNull)
        is PatchField.Set -> {
            val normalized = normalizePreferenceTag(field.value)
            if (normalized != null) {
                put(key, JsonPrimitive(normalized))
            } else {
                put(key, JsonNull)
            }
        }
    }
}

private fun parseNullableTag(obj: JsonObject, key: String): PatchField<String> {
    if (key !in obj) return PatchField.Unchanged
    return when (val el = obj[key]) {
        null, JsonNull -> PatchField.Clear
        is JsonPrimitive -> {
            if (!el.isString) {
                PatchField.Unchanged
            } else {
                el.contentOrNull?.let(::normalizePreferenceTag)?.let { PatchField.Set(it) }
                    ?: PatchField.Clear
            }
        }
        else -> PatchField.Unchanged
    }
}

private fun JsonElement.asStringOrNull(): String? =
    (this as? JsonPrimitive)?.takeIf { it !is JsonNull }?.contentOrNull

private fun JsonElement.asBooleanOrNull(): Boolean? =
    (this as? JsonPrimitive)?.takeIf { it !is JsonNull }?.booleanOrNull

private fun JsonElement.asLongOrNull(): Long? =
    (this as? JsonPrimitive)?.takeIf { it !is JsonNull }?.longOrNull
