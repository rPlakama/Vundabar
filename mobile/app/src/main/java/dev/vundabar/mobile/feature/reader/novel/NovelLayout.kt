package dev.vundabar.mobile.feature.reader.novel

/**
 * Shared geometry of the reflowable reader canvas.
 *
 * The paginated renderer (`NovelPageBody`), the continuous-scroll list and the
 * paginator all consume these values so text and full-page illustrations are
 * laid out against the same content box. Pure Kotlin so the viewport →
 * [PageGeometry] mapping is JVM-unit-testable.
 */
object NovelLayout {
    /** Horizontal page inset on each side. */
    const val CONTENT_HORIZONTAL_DP = 22f

    /** Top inset that reserves room for the reader's top chrome. */
    const val CONTENT_TOP_DP = 88f

    /**
     * Bottom inset that reserves room for the reader's floating HUD pill:
     * 64dp pill + 12dp bottom margin + 48dp navigation bar = 124dp
     * (see `ReaderHudTokens`; guarded by `NovelHudLogicTest`).
     */
    const val CONTENT_BOTTOM_DP = 124f

    /** Total horizontal inset consumed by the content padding (`2 × 22dp`). */
    const val CONTENT_WIDTH_INSET_DP = CONTENT_HORIZONTAL_DP * 2f

    /** Total vertical inset consumed by the content padding (`88dp + 124dp`). */
    const val CONTENT_HEIGHT_INSET_DP = CONTENT_TOP_DP + CONTENT_BOTTOM_DP

    const val MIN_CONTENT_WIDTH_DP = 160f
    const val MIN_CONTENT_HEIGHT_DP = 120f

    /** Content width in dp for a viewport width, clamped for tiny windows. */
    fun contentWidthDp(viewportWidthDp: Float): Float =
        (viewportWidthDp - CONTENT_WIDTH_INSET_DP).coerceAtLeast(MIN_CONTENT_WIDTH_DP)

    /** Content height in dp for a viewport height, clamped for tiny windows. */
    fun contentHeightDp(viewportHeightDp: Float): Float =
        (viewportHeightDp - CONTENT_HEIGHT_INSET_DP).coerceAtLeast(MIN_CONTENT_HEIGHT_DP)

    /** Pagination geometry matching the reader's default typography and insets. */
    fun pageGeometry(viewportWidthDp: Float, viewportHeightDp: Float): PageGeometry =
        pageGeometry(viewportWidthDp, viewportHeightDp, NovelReaderPrefs())

    /** Pagination geometry derived from active [NovelReaderPrefs]. */
    fun pageGeometry(
        viewportWidthDp: Float,
        viewportHeightDp: Float,
        prefs: NovelReaderPrefs,
    ): PageGeometry {
        val clean = prefs.clamped()
        val horizInset = clean.margin.horizontalDp * 2f
        return PageGeometry(
            contentWidthDp = (viewportWidthDp - horizInset).coerceAtLeast(MIN_CONTENT_WIDTH_DP),
            contentHeightDp = contentHeightDp(viewportHeightDp),
            fontSizeSp = clean.fontSizeSp,
            lineHeightMultiplier = clean.lineHeightMultiplier,
            paragraphSpacingDp = 14f,
        )
    }
}

/**
 * Pure layout math for reflowable novel illustrations. Free of Compose/Coil
 * imports so the sizing rules stay JVM-unit-testable.
 */
object NovelImageLayout {
    /** Aspect ratio (width / height) reserved while an illustration loads or failed. */
    const val PLACEHOLDER_ASPECT_RATIO = 1.5f

    /** Upper bound for the decoded width of a full-width inline illustration. */
    const val MAX_DECODE_WIDTH_PX = 2048

    /**
     * Broad sanity band for display aspect ratios. Real illustrations (including
     * tall strips up to 1:50 and panoramas up to 50:1) keep their exact ratio;
     * only absurd inputs are clamped so Compose's aspect-ratio layout arithmetic
     * stays inside Int bounds. `ContentScale.Fit` keeps clamped images uncropped.
     */
    const val MIN_ASPECT_RATIO = 1f / 50f
    const val MAX_ASPECT_RATIO = 50f

    /** Natural width/height ratio from decoded pixel dimensions, or null when invalid. */
    fun aspectRatio(widthPx: Int, heightPx: Int): Float? {
        if (widthPx <= 0 || heightPx <= 0) return null
        return (widthPx.toFloat() / heightPx.toFloat()).coerceIn(MIN_ASPECT_RATIO, MAX_ASPECT_RATIO)
    }

    /**
     * Decode width for a full-width inline illustration, clamped so a wide
     * window or a zero-width constraint never produces an absurd Coil request.
     */
    fun decodeWidthPx(availableWidthPx: Int, maxDecodeWidthPx: Int = MAX_DECODE_WIDTH_PX): Int {
        val safeMax = maxDecodeWidthPx.coerceAtLeast(1)
        return availableWidthPx.coerceIn(minOf(64, safeMax), safeMax)
    }
}
