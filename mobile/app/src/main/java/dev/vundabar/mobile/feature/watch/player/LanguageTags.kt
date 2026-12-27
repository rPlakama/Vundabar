package dev.vundabar.mobile.feature.watch.player

/**
 * ISO 639 / BCP-47 language matching for Watch track preference selection.
 * Mirrors the server's `watch/playback/language.rs` so mobile and server
 * choose the same track for `eng`/`en`, `por`/`pt`, `pt-BR`, or `English`.
 */
internal object LanguageTags {
    private val ALIASES: Map<String, String> = listOf(
        "af" to "af", "afr" to "af", "sq" to "sq", "sqi" to "sq", "alb" to "sq",
        "ar" to "ar", "ara" to "ar", "hy" to "hy", "hye" to "hy", "arm" to "hy",
        "az" to "az", "aze" to "az", "eu" to "eu", "eus" to "eu", "baq" to "eu",
        "be" to "be", "bel" to "be", "bn" to "bn", "ben" to "bn", "bs" to "bs",
        "bos" to "bs", "bg" to "bg", "bul" to "bg", "my" to "my", "mya" to "my",
        "bur" to "my", "ca" to "ca", "cat" to "ca", "zh" to "zh", "zho" to "zh",
        "chi" to "zh", "hr" to "hr", "hrv" to "hr", "cs" to "cs", "ces" to "cs",
        "cze" to "cs", "da" to "da", "dan" to "da", "nl" to "nl", "nld" to "nl",
        "dut" to "nl", "en" to "en", "eng" to "en", "et" to "et", "est" to "et",
        "fil" to "fil", "fi" to "fi", "fin" to "fi", "fr" to "fr", "fra" to "fr",
        "fre" to "fr", "gl" to "gl", "glg" to "gl", "ka" to "ka", "kat" to "ka",
        "geo" to "ka", "de" to "de", "deu" to "de", "ger" to "de", "el" to "el",
        "ell" to "el", "gre" to "el", "he" to "he", "heb" to "he", "iw" to "he",
        "hi" to "hi", "hin" to "hi", "hu" to "hu", "hun" to "hu", "is" to "is",
        "isl" to "is", "ice" to "is", "id" to "id", "ind" to "id", "ga" to "ga",
        "gle" to "ga", "it" to "it", "ita" to "it", "ja" to "ja", "jpn" to "ja",
        "kk" to "kk", "kaz" to "kk", "km" to "km", "khm" to "km", "ko" to "ko",
        "kor" to "ko", "ky" to "ky", "kir" to "ky", "lo" to "lo", "lao" to "lo",
        "la" to "la", "lat" to "la", "lv" to "lv", "lav" to "lv", "lt" to "lt",
        "lit" to "lt", "mk" to "mk", "mkd" to "mk", "mac" to "mk", "ms" to "ms",
        "msa" to "ms", "may" to "ms", "ml" to "ml", "mal" to "ml", "mt" to "mt",
        "mlt" to "mt", "mi" to "mi", "mri" to "mi", "mao" to "mi", "mr" to "mr",
        "mar" to "mr", "mn" to "mn", "mon" to "mn", "ne" to "ne", "nep" to "ne",
        "no" to "no", "nor" to "no", "nb" to "nb", "nob" to "nb", "nn" to "nn",
        "nno" to "nn", "fa" to "fa", "fas" to "fa", "per" to "fa", "pl" to "pl",
        "pol" to "pl", "pt" to "pt", "por" to "pt", "pa" to "pa", "pan" to "pa",
        "ro" to "ro", "ron" to "ro", "rum" to "ro", "ru" to "ru", "rus" to "ru",
        "sr" to "sr", "srp" to "sr", "si" to "si", "sin" to "si", "sk" to "sk",
        "slk" to "sk", "slo" to "sk", "sl" to "sl", "slv" to "sl", "es" to "es",
        "spa" to "es", "sw" to "sw", "swa" to "sw", "sv" to "sv", "swe" to "sv",
        "tl" to "tl", "tgl" to "tl", "ta" to "ta", "tam" to "ta", "te" to "te",
        "tel" to "te", "th" to "th", "tha" to "th", "tr" to "tr", "tur" to "tr",
        "uk" to "uk", "ukr" to "uk", "ur" to "ur", "urd" to "ur", "uz" to "uz",
        "uzb" to "uz", "vi" to "vi", "vie" to "vi", "cy" to "cy", "cym" to "cy",
        "wel" to "cy",
        // Common English names accepted by the server's matcher as well.
        "afrikaans" to "af", "albanian" to "sq", "arabic" to "ar",
        "armenian" to "hy", "basque" to "eu", "bengali" to "bn",
        "bulgarian" to "bg", "catalan" to "ca", "chinese" to "zh",
        "croatian" to "hr", "czech" to "cs", "danish" to "da",
        "dutch" to "nl", "english" to "en", "estonian" to "et",
        "farsi" to "fa", "filipino" to "fil", "finnish" to "fi",
        "french" to "fr", "galician" to "gl", "georgian" to "ka",
        "german" to "de", "greek" to "el", "hebrew" to "he",
        "hindi" to "hi", "hungarian" to "hu", "icelandic" to "is",
        "indonesian" to "id", "irish" to "ga", "italian" to "it",
        "japanese" to "ja", "kazakh" to "kk", "khmer" to "km",
        "korean" to "ko", "latin" to "la", "latvian" to "lv",
        "lithuanian" to "lt", "macedonian" to "mk", "malay" to "ms",
        "maltese" to "mt", "maori" to "mi", "mongolian" to "mn",
        "nepali" to "ne", "norwegian" to "no", "persian" to "fa",
        "polish" to "pl", "portuguese" to "pt", "punjabi" to "pa",
        "romanian" to "ro", "russian" to "ru", "serbian" to "sr",
        "sinhala" to "si", "slovak" to "sk", "slovenian" to "sl",
        "spanish" to "es", "swahili" to "sw", "swedish" to "sv",
        "tagalog" to "tl", "tamil" to "ta", "telugu" to "te",
        "thai" to "th", "turkish" to "tr", "ukrainian" to "uk",
        "urdu" to "ur", "uzbek" to "uz", "vietnamese" to "vi",
        "welsh" to "cy",
    ).toMap()

    /** Canonical ISO 639-1 primary code, or null for empty/malformed tags. */
    fun canonicalCode(raw: String?): String? {
        val lower = raw?.trim()?.lowercase().orEmpty()
        if (lower.isEmpty()) return null
        val primary = lower.split('-', '_').firstOrNull().orEmpty()
        if (primary.isEmpty()) return null
        ALIASES[primary]?.let { return it }
        return primary.takeIf { tag ->
            tag.length in 2..8 && tag.all { char -> char in 'a'..'z' }
        }
    }

    /** Cross-code match: `eng`/`en`, `por`/`pt`, `pt-BR`/`Portuguese` all match. */
    fun matches(trackLanguage: String?, preferredLanguage: String?): Boolean {
        val preferred = canonicalCode(preferredLanguage) ?: return false
        val track = canonicalCode(trackLanguage) ?: return false
        return track == preferred
    }
}
