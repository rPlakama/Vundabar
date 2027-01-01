package dev.vundabar.mobile.ui.theme

import android.content.Context
import android.content.ContextWrapper
import android.content.SharedPreferences
import android.content.res.AssetManager
import android.content.res.Configuration
import android.content.res.Resources
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import java.util.Locale
import androidx.compose.foundation.LocalIndication
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.ColorScheme
import androidx.compose.material3.MaterialExpressiveTheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.MotionScheme
import androidx.compose.material3.Shapes
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.material3.ripple
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.dp
import com.materialkolor.PaletteStyle
import com.materialkolor.rememberDynamicColorScheme
import dagger.hilt.android.qualifiers.ApplicationContext
import dev.vundabar.mobile.core.network.dto.PaletteRolesDto
import dev.vundabar.mobile.core.network.dto.PaletteSchemeDto
import dev.vundabar.mobile.ui.components.FocusHighlightIndication
import javax.inject.Inject
import javax.inject.Singleton
import kotlinx.coroutines.channels.BufferOverflow
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.flow.asStateFlow

/** Reader/M3 appearance mode (mirrors the Web Shell's `vundabar.theme`). */
enum class AppThemeMode(val label: String) {
    SYSTEM("Auto"),
    LIGHT("Light"),
    DARK("Dark"),
}

/** Curated Material 3 Expressive HCT accent color presets for user settings. */
data class AccentPreset(val label: String, val hex: String?)

val VundabarAccentPresets: List<AccentPreset> = listOf(
    AccentPreset("Default", null),
    AccentPreset("Violet", "#6750A4"),
    AccentPreset("Ocean", "#0061A4"),
    AccentPreset("Teal", "#006A60"),
    AccentPreset("Sage", "#386A20"),
    AccentPreset("Amber", "#825500"),
    AccentPreset("Rose", "#984061"),
    AccentPreset("Crimson", "#B3261E"),
)

/** Audio decode negotiation preference sent in `PlaybackInfoRequest`. */
enum class AudioDecodePreference(val wire: String, val label: String) {
    Auto("auto", "Auto"),
    PreferClientSw("prefer_client_sw", "Client SW"),
    ForceServerTranscode("force_server_transcode", "Server transcode"),
}

/** Interface language override (initial i18n groundwork). */
enum class AppLanguage(val tag: String, val label: String) {
    SYSTEM("", "System"),
    EN("en", "English"),
    PT_BR("pt-BR", "Português (Brasil)"),
}

/** Watch player orientation policy (defaults to forcing horizontal/landscape on mobile). */
enum class PlayerOrientationMode(val wire: String) {
    Landscape("landscape"),
    Auto("auto"),
    ;

    fun toggled(): PlayerOrientationMode = if (this == Landscape) Auto else Landscape
}

/** Persisted appearance & playback preferences (plain SharedPreferences; never secrets). */
@Immutable
data class AppearancePrefs(
    val themeMode: AppThemeMode = AppThemeMode.SYSTEM,
    /** Derive detail/reader/player color roles from cover artwork when available. */
    val dynamicCoverPalette: Boolean = true,
    /** Use true black surfaces in dark mode. */
    val amoledDark: Boolean = false,
    /** User-selected M3 HCT accent hex (e.g. `#0061A4`), overriding the resting scheme. */
    val userAccentHex: String? = null,
    /** Preferred audio decode path sent to the playback planner. */
    val audioDecodePreference: AudioDecodePreference = AudioDecodePreference.Auto,
    /** Request dynamic range compression (night mode) when transcoding audio. */
    val audioNightMode: Boolean = false,
    /** Interface language override (`""` follows system locale). */
    val language: AppLanguage = AppLanguage.SYSTEM,
    /** Watch player orientation policy (defaults to forced landscape/horizontal). */
    val playerOrientationMode: PlayerOrientationMode = PlayerOrientationMode.Landscape,
)

@Singleton
class AppearanceStore @Inject constructor(
    @ApplicationContext context: Context,
) {
    private val prefs: SharedPreferences = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
    private val lock = Any()
    private val _state = MutableStateFlow(load())
    val state: StateFlow<AppearancePrefs> = _state.asStateFlow()

    private val _localChanges = MutableSharedFlow<Pair<AppearancePrefs, AppearancePrefs>>(
        extraBufferCapacity = 32,
        onBufferOverflow = BufferOverflow.DROP_OLDEST,
    )
    /** Emits `(previous, next)` only for local edits, never for [applyRemote]. */
    val localChanges: SharedFlow<Pair<AppearancePrefs, AppearancePrefs>> = _localChanges.asSharedFlow()

    fun setThemeMode(mode: AppThemeMode) = update { it.copy(themeMode = mode) }

    fun setDynamicCoverPalette(enabled: Boolean) = update { it.copy(dynamicCoverPalette = enabled) }

    fun setAmoledDark(enabled: Boolean) = update { it.copy(amoledDark = enabled) }

    fun setUserAccentHex(hex: String?) = update { it.copy(userAccentHex = hex?.trim()?.takeIf { h -> h.isNotBlank() }) }

    fun setAudioDecodePreference(pref: AudioDecodePreference) = update { it.copy(audioDecodePreference = pref) }

    fun setAudioNightMode(enabled: Boolean) = update { it.copy(audioNightMode = enabled) }

    fun setLanguage(language: AppLanguage) = update { it.copy(language = language) }

    fun setPlayerOrientationMode(mode: PlayerOrientationMode) = update { it.copy(playerOrientationMode = mode) }

    /**
     * Silently apply synchronized remote fields without emitting on [localChanges]
     * (prevents echo uploads). Device-local fields (`audioDecodePreference`,
     * `audioNightMode`, `playerOrientationMode`) are intentionally preserved.
     */
    fun applyRemote(
        themeMode: AppThemeMode? = null,
        dynamicCoverPalette: Boolean? = null,
        amoledDark: Boolean? = null,
        userAccentHex: String? = null,
        updateAccentHex: Boolean = false,
        language: AppLanguage? = null,
    ) {
        synchronized(lock) {
            val prev = _state.value
            val next = prev.copy(
                themeMode = themeMode ?: prev.themeMode,
                dynamicCoverPalette = dynamicCoverPalette ?: prev.dynamicCoverPalette,
                amoledDark = amoledDark ?: prev.amoledDark,
                userAccentHex = if (updateAccentHex) {
                    userAccentHex?.trim()?.takeIf { h -> h.isNotBlank() }
                } else {
                    prev.userAccentHex
                },
                language = language ?: prev.language,
            )
            if (next == prev) return
            persist(next)
            _state.value = next
        }
    }

    private fun update(transform: (AppearancePrefs) -> AppearancePrefs) {
        val pair = synchronized(lock) {
            val prev = _state.value
            val next = transform(prev)
            if (next == prev) return
            persist(next)
            _state.value = next
            prev to next
        }
        _localChanges.tryEmit(pair)
    }

    private fun persist(next: AppearancePrefs) {
        prefs.edit()
            .putString(KEY_THEME, next.themeMode.name)
            .putBoolean(KEY_DYNAMIC, next.dynamicCoverPalette)
            .putBoolean(KEY_AMOLED, next.amoledDark)
            .putString(KEY_ACCENT, next.userAccentHex)
            .putString(KEY_AUDIO_DECODE, next.audioDecodePreference.wire)
            .putBoolean(KEY_AUDIO_NIGHT_MODE, next.audioNightMode)
            .putString(KEY_LANGUAGE, next.language.tag)
            .putString(KEY_PLAYER_ORIENTATION, next.playerOrientationMode.wire)
            .apply()
    }

    private fun load(): AppearancePrefs {
        val mode = runCatching { AppThemeMode.valueOf(prefs.getString(KEY_THEME, AppThemeMode.SYSTEM.name) ?: "SYSTEM") }
            .getOrDefault(AppThemeMode.SYSTEM)
        val audioDecodeWire = prefs.getString(KEY_AUDIO_DECODE, AudioDecodePreference.Auto.wire)
        val audioDecode = AudioDecodePreference.entries.firstOrNull { it.wire == audioDecodeWire }
            ?: AudioDecodePreference.Auto
        val languageTag = prefs.getString(KEY_LANGUAGE, "").orEmpty()
        val language = AppLanguage.entries.firstOrNull { it.tag.equals(languageTag, ignoreCase = true) }
            ?: AppLanguage.SYSTEM
        val orientationWire = prefs.getString(KEY_PLAYER_ORIENTATION, PlayerOrientationMode.Landscape.wire)
        val orientation = PlayerOrientationMode.entries.firstOrNull { it.wire == orientationWire }
            ?: PlayerOrientationMode.Landscape
        return AppearancePrefs(
            themeMode = mode,
            dynamicCoverPalette = prefs.getBoolean(KEY_DYNAMIC, true),
            amoledDark = prefs.getBoolean(KEY_AMOLED, false),
            userAccentHex = prefs.getString(KEY_ACCENT, null)?.takeIf { it.isNotBlank() },
            audioDecodePreference = audioDecode,
            audioNightMode = prefs.getBoolean(KEY_AUDIO_NIGHT_MODE, false),
            language = language,
            playerOrientationMode = orientation,
        )
    }

    private companion object {
        const val PREFS = "vundabar_appearance"
        const val KEY_THEME = "theme_mode"
        const val KEY_DYNAMIC = "dynamic_cover_palette"
        const val KEY_AMOLED = "amoled_dark"
        const val KEY_ACCENT = "user_accent_hex"
        const val KEY_AUDIO_DECODE = "audio_decode_preference"
        const val KEY_AUDIO_NIGHT_MODE = "audio_night_mode"
        const val KEY_LANGUAGE = "app_language"
        const val KEY_PLAYER_ORIENTATION = "player_orientation_mode"
    }
}

/**
 * Applies an in-app [AppLanguage] override via a wrapped [Context] +
 * [Configuration] so `stringResource()` updates immediately without restarting
 * the Activity or disturbing Hilt's Activity unwrapping.
 */
@Composable
fun ProvideAppLocale(
    language: AppLanguage,
    content: @Composable () -> Unit,
) {
    val baseContext = LocalContext.current
    val baseConfig = LocalConfiguration.current
    val localized = remember(baseContext, baseConfig, language) {
        if (language.tag.isBlank()) {
            baseContext to baseConfig
        } else {
            val locale = Locale.forLanguageTag(language.tag)
            val config = Configuration(baseConfig).apply { setLocale(locale) }
            val configContext = baseContext.createConfigurationContext(config)
            val wrapper = object : ContextWrapper(baseContext) {
                override fun getResources(): Resources = configContext.resources
                override fun getAssets(): AssetManager = configContext.assets
            }
            wrapper to config
        }
    }
    CompositionLocalProvider(
        LocalContext provides localized.first,
        LocalConfiguration provides localized.second,
        content = content,
    )
}

/** Whether the resolved app theme is dark (set by [VundabarTheme], read by cover scopes). */
val LocalIsDarkTheme = compositionLocalOf { true }

/** Whether cover-derived palettes are enabled (user preference; read by detail/reader scopes). */
val LocalDynamicCoverPalette = compositionLocalOf { true }

// ---------------------------------------------------------------------------
// Vundabar resting palettes ("Ink" dark / "Paper" light) aligned with the Web
// Shell's M3 token roles; cover-derived palettes override them on detail/reader
// boundaries.
// ---------------------------------------------------------------------------

val VundabarDarkScheme: ColorScheme = darkColorScheme(
    primary = Color(0xFFD0BCFF),
    onPrimary = Color(0xFF381E72),
    primaryContainer = Color(0xFF4F378B),
    onPrimaryContainer = Color(0xFFEADDFF),
    secondary = Color(0xFFCCC2DC),
    onSecondary = Color(0xFF332D41),
    secondaryContainer = Color(0xFF4A4458),
    onSecondaryContainer = Color(0xFFE8DEF8),
    tertiary = Color(0xFFEFB8C8),
    onTertiary = Color(0xFF492532),
    tertiaryContainer = Color(0xFF633B48),
    onTertiaryContainer = Color(0xFFFFD8E4),
    error = Color(0xFFF2B8B5),
    onError = Color(0xFF601410),
    errorContainer = Color(0xFF8C1D18),
    onErrorContainer = Color(0xFFF9DEDC),
    background = Color(0xFF141218),
    onBackground = Color(0xFFE6E0E9),
    surface = Color(0xFF141218),
    onSurface = Color(0xFFE6E0E9),
    surfaceVariant = Color(0xFF49454F),
    onSurfaceVariant = Color(0xFFCAC4D0),
    surfaceDim = Color(0xFF141218),
    surfaceBright = Color(0xFF3B383E),
    surfaceContainerLowest = Color(0xFF0F0D13),
    surfaceContainerLow = Color(0xFF1D1B20),
    surfaceContainer = Color(0xFF211F26),
    surfaceContainerHigh = Color(0xFF2B2930),
    surfaceContainerHighest = Color(0xFF36343B),
    inverseSurface = Color(0xFFE6E0E9),
    inverseOnSurface = Color(0xFF322F35),
    inversePrimary = Color(0xFF6750A4),
    outline = Color(0xFF938F99),
    outlineVariant = Color(0xFF49454F),
    scrim = Color(0xFF000000),
    surfaceTint = Color(0xFFD0BCFF),
)

val VundabarLightScheme: ColorScheme = lightColorScheme(
    primary = Color(0xFF6750A4),
    onPrimary = Color(0xFFFFFFFF),
    primaryContainer = Color(0xFFEADDFF),
    onPrimaryContainer = Color(0xFF21005D),
    secondary = Color(0xFF625B71),
    onSecondary = Color(0xFFFFFFFF),
    secondaryContainer = Color(0xFFE8DEF8),
    onSecondaryContainer = Color(0xFF1D192B),
    tertiary = Color(0xFF7D5260),
    onTertiary = Color(0xFFFFFFFF),
    tertiaryContainer = Color(0xFFFFD8E4),
    onTertiaryContainer = Color(0xFF31111D),
    error = Color(0xFFB3261E),
    onError = Color(0xFFFFFFFF),
    errorContainer = Color(0xFFF9DEDC),
    onErrorContainer = Color(0xFF410E0B),
    background = Color(0xFFFDF8F6),
    onBackground = Color(0xFF1C1B1F),
    surface = Color(0xFFFDF8F6),
    onSurface = Color(0xFF1C1B1F),
    surfaceVariant = Color(0xFFE7E0EC),
    onSurfaceVariant = Color(0xFF49454F),
    surfaceDim = Color(0xFFE0DBD6),
    surfaceBright = Color(0xFFFFFBF8),
    surfaceContainerLowest = Color(0xFFFFFFFF),
    surfaceContainerLow = Color(0xFFF8F2EF),
    surfaceContainer = Color(0xFFF2ECE9),
    surfaceContainerHigh = Color(0xFFECE6E3),
    surfaceContainerHighest = Color(0xFFE6E0DD),
    inverseSurface = Color(0xFF313033),
    inverseOnSurface = Color(0xFFF4EFF4),
    inversePrimary = Color(0xFFD0BCFF),
    outline = Color(0xFF79747E),
    outlineVariant = Color(0xFFCAC4D0),
    scrim = Color(0xFF000000),
    surfaceTint = Color(0xFF6750A4),
)

/** M3 Expressive shapes shared across the app (aligned with Web `--md-sys-shape-*`). */
val VundabarShapes = Shapes(
    extraSmall = RoundedCornerShape(4.dp),
    small = RoundedCornerShape(8.dp),
    medium = RoundedCornerShape(12.dp),
    large = RoundedCornerShape(16.dp),
    extraLarge = RoundedCornerShape(28.dp),
)

/** Parse `#RRGGBB` / `#AARRGGBB` into a Compose color, falling back safely. */
fun parseHexColor(hex: String?, fallback: Color = Color(0xFF6750A4)): Color {
    val raw = hex?.trim()?.removePrefix("#") ?: return fallback
    val value = raw.toLongOrNull(16) ?: return fallback
    return when (raw.length) {
        6 -> Color(0xFF000000L or value)
        8 -> Color(value)
        else -> fallback
    }
}

/** Convert a server-produced palette role set (kebab-case hex roles) to a Compose scheme. */
fun PaletteRolesDto.toColorScheme(dark: Boolean, surfaceTint: Color = parseHexColor(primary)): ColorScheme {
    val base = if (dark) darkColorScheme() else lightColorScheme()
    return base.copy(
        primary = parseHexColor(primary, base.primary),
        onPrimary = parseHexColor(onPrimary, base.onPrimary),
        primaryContainer = parseHexColor(primaryContainer, base.primaryContainer),
        onPrimaryContainer = parseHexColor(onPrimaryContainer, base.onPrimaryContainer),
        secondary = parseHexColor(secondary, base.secondary),
        onSecondary = parseHexColor(onSecondary, base.onSecondary),
        secondaryContainer = parseHexColor(secondaryContainer, base.secondaryContainer),
        onSecondaryContainer = parseHexColor(onSecondaryContainer, base.onSecondaryContainer),
        tertiary = parseHexColor(tertiary, base.tertiary),
        onTertiary = parseHexColor(onTertiary, base.onTertiary),
        tertiaryContainer = parseHexColor(tertiaryContainer, base.tertiaryContainer),
        onTertiaryContainer = parseHexColor(onTertiaryContainer, base.onTertiaryContainer),
        error = parseHexColor(error, base.error),
        onError = parseHexColor(onError, base.onError),
        errorContainer = parseHexColor(errorContainer, base.errorContainer),
        onErrorContainer = parseHexColor(onErrorContainer, base.onErrorContainer),
        background = parseHexColor(background, base.background),
        onBackground = parseHexColor(onBackground, base.onBackground),
        surface = parseHexColor(surface, base.surface),
        onSurface = parseHexColor(onSurface, base.onSurface),
        surfaceVariant = parseHexColor(surfaceVariant, base.surfaceVariant),
        onSurfaceVariant = parseHexColor(onSurfaceVariant, base.onSurfaceVariant),
        surfaceContainerLowest = parseHexColor(surfaceContainerLowest, base.surfaceContainerLowest),
        surfaceContainerLow = parseHexColor(surfaceContainerLow, base.surfaceContainerLow),
        surfaceContainer = parseHexColor(surfaceContainer, base.surfaceContainer),
        surfaceContainerHigh = parseHexColor(surfaceContainerHigh, base.surfaceContainerHigh),
        surfaceContainerHighest = parseHexColor(surfaceContainerHighest, base.surfaceContainerHighest),
        surfaceDim = parseHexColor(surfaceDim, base.surfaceDim),
        surfaceBright = parseHexColor(surfaceBright, base.surfaceBright),
        outline = parseHexColor(outline, base.outline),
        outlineVariant = parseHexColor(outlineVariant, base.outlineVariant),
        inverseSurface = parseHexColor(inverseSurface, base.inverseSurface),
        inverseOnSurface = parseHexColor(inverseOnSurface, base.inverseOnSurface),
        inversePrimary = parseHexColor(inversePrimary, base.inversePrimary),
        scrim = parseHexColor(scrim, base.scrim),
        surfaceTint = surfaceTint,
    )
}

fun PaletteSchemeDto.toColorScheme(dark: Boolean): ColorScheme {
    val roles = if (dark) this.dark else this.light
    return roles.toColorScheme(dark, parseHexColor(roles.primary))
}

@Composable
fun VundabarTheme(
    appearance: AppearancePrefs,
    brandAccentHex: String? = null,
    content: @Composable () -> Unit,
) {
    val dark = when (appearance.themeMode) {
        AppThemeMode.SYSTEM -> isSystemInDarkTheme()
        AppThemeMode.LIGHT -> false
        AppThemeMode.DARK -> true
    }
    val tv = rememberIsTelevision()
    // Outside MaterialExpressiveTheme this reads the default Material typography.
    val baseTypography = MaterialTheme.typography
    val typography = remember(tv, baseTypography) { if (tv) tvTypography(baseTypography) else baseTypography }
    val effectiveHex = appearance.userAccentHex?.takeIf { it.isNotBlank() }
        ?: if (appearance.dynamicCoverPalette) brandAccentHex?.takeIf { it.isNotBlank() } else null
    val accentSeed = remember(effectiveHex) {
        effectiveHex?.let { parseHexColor(it) }
    }
    val brandScheme: ColorScheme? = if (accentSeed != null) {
        rememberDynamicColorScheme(
            seedColor = accentSeed,
            isDark = dark,
            isAmoled = appearance.amoledDark && dark,
            style = PaletteStyle.Expressive,
        )
    } else {
        null
    }
    val base = when {
        brandScheme != null -> brandScheme
        dark -> if (appearance.amoledDark) amoled(VundabarDarkScheme) else VundabarDarkScheme
        else -> VundabarLightScheme
    }
    MaterialExpressiveTheme(
        colorScheme = base,
        typography = typography,
        motionScheme = MotionScheme.expressive(),
        shapes = VundabarShapes,
    ) {
        val focusIndication = remember(base.primary, base.surface) {
            FocusHighlightIndication(
                delegate = ripple(),
                ringColor = base.primary,
                haloColor = base.surface,
            )
        }
        CompositionLocalProvider(
            LocalIsDarkTheme provides dark,
            LocalDynamicCoverPalette provides appearance.dynamicCoverPalette,
            LocalIsTelevision provides tv,
            LocalIndication provides focusIndication,
            content = content,
        )
    }
}

/**
 * Scoped cover-derived M3 palette (detail hero, series, reader, player accents).
 * Uses the server's HCT palette when present (exact Web parity), otherwise
 * expands `palette_seed` locally with material-kolor (expressive scheme).
 */
@Composable
fun CoverThemeScope(
    palette: PaletteSchemeDto?,
    seed: Long?,
    enabled: Boolean = true,
    content: @Composable () -> Unit,
) {
    if (!enabled || (palette == null && seed == null)) {
        content()
        return
    }
    val dark = LocalIsDarkTheme.current
    val serverScheme: ColorScheme? = remember(palette, dark) { palette?.toColorScheme(dark) }
    val localScheme: ColorScheme? = if (serverScheme == null && seed != null) {
        rememberDynamicColorScheme(
            seedColor = Color((seed and 0xFFFFFFFFL).toInt()),
            isDark = dark,
            isAmoled = false,
            style = PaletteStyle.Expressive,
        )
    } else {
        null
    }
    val scheme = serverScheme ?: localScheme ?: MaterialTheme.colorScheme
    // MaterialTheme scopes the cover-derived palette to this subtree while
    // preserving the current typography/shapes from the expressive root theme.
    val typography = MaterialTheme.typography
    val shapes = MaterialTheme.shapes
    val focusIndication = remember(scheme.primary, scheme.surface) {
        FocusHighlightIndication(
            delegate = ripple(),
            ringColor = scheme.primary,
            haloColor = scheme.surface,
        )
    }
    MaterialTheme(colorScheme = scheme, typography = typography, shapes = shapes) {
        CompositionLocalProvider(LocalIndication provides focusIndication, content = content)
    }
}

private fun amoled(scheme: ColorScheme): ColorScheme = scheme.copy(
    background = Color.Black,
    surface = Color.Black,
    surfaceDim = Color.Black,
    surfaceContainerLowest = Color.Black,
    surfaceContainerLow = Color(0xFF0A0A0D),
    surfaceContainer = Color(0xFF121216),
    surfaceContainerHigh = Color(0xFF1A1A20),
    surfaceContainerHighest = Color(0xFF22222A),
)
