package dev.vundabar.mobile.core.network.dto

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json

/** Palette role set; keys are kebab-case on the wire (`on-primary`, ...). */
@Serializable
data class PaletteRolesDto(
    val primary: String = "#000000",
    @SerialName("on-primary")
    val onPrimary: String = "#ffffff",
    @SerialName("primary-container")
    val primaryContainer: String = "#000000",
    @SerialName("on-primary-container")
    val onPrimaryContainer: String = "#ffffff",
    val secondary: String = "#000000",
    @SerialName("on-secondary")
    val onSecondary: String = "#ffffff",
    @SerialName("secondary-container")
    val secondaryContainer: String = "#000000",
    @SerialName("on-secondary-container")
    val onSecondaryContainer: String = "#ffffff",
    val tertiary: String = "#000000",
    @SerialName("on-tertiary")
    val onTertiary: String = "#ffffff",
    @SerialName("tertiary-container")
    val tertiaryContainer: String = "#000000",
    @SerialName("on-tertiary-container")
    val onTertiaryContainer: String = "#ffffff",
    val error: String = "#000000",
    @SerialName("on-error")
    val onError: String = "#ffffff",
    @SerialName("error-container")
    val errorContainer: String = "#000000",
    @SerialName("on-error-container")
    val onErrorContainer: String = "#ffffff",
    val background: String = "#000000",
    @SerialName("on-background")
    val onBackground: String = "#ffffff",
    val surface: String = "#000000",
    @SerialName("on-surface")
    val onSurface: String = "#ffffff",
    @SerialName("surface-variant")
    val surfaceVariant: String = "#000000",
    @SerialName("on-surface-variant")
    val onSurfaceVariant: String = "#ffffff",
    @SerialName("surface-container-lowest")
    val surfaceContainerLowest: String = "#000000",
    @SerialName("surface-container-low")
    val surfaceContainerLow: String = "#000000",
    @SerialName("surface-container")
    val surfaceContainer: String = "#000000",
    @SerialName("surface-container-high")
    val surfaceContainerHigh: String = "#000000",
    @SerialName("surface-container-highest")
    val surfaceContainerHighest: String = "#000000",
    @SerialName("surface-dim")
    val surfaceDim: String = "#000000",
    @SerialName("surface-bright")
    val surfaceBright: String = "#ffffff",
    val outline: String = "#000000",
    @SerialName("outline-variant")
    val outlineVariant: String = "#000000",
    @SerialName("inverse-surface")
    val inverseSurface: String = "#000000",
    @SerialName("inverse-on-surface")
    val inverseOnSurface: String = "#ffffff",
    @SerialName("inverse-primary")
    val inversePrimary: String = "#000000",
    val scrim: String = "#000000",
    val shadow: String = "#000000",
)

/**
 * Cover-derived dynamic M3 palette: one HCT seed expanded to dark + light role
 * sets. Rendered by the detail hero / reader / player accent scopes and by the
 * `material-kolor` fallback when only a `palette_seed` is known.
 */
@Serializable
data class PaletteSchemeDto(
    @SerialName("seed_argb")
    val seedArgb: Long = 0,
    @SerialName("source_hex")
    val sourceHex: String = "#6750A4",
    val dark: PaletteRolesDto = PaletteRolesDto(),
    val light: PaletteRolesDto = PaletteRolesDto(),
) {
    /** Parsed `#RRGGBB` seed for material-kolor (`android.graphics.Color` compatible). */
    fun seedColorInt(): Int = seedArgb.toInt()
}

/** Lenient JSON shared by API + SSE decoding (server may add fields). */
val VundabarJson: Json = Json {
    ignoreUnknownKeys = true
    isLenient = true
    explicitNulls = false
    coerceInputValues = true
}
