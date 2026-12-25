package dev.vundabar.mobile.core.network

/**
 * Reusable keyset-pagination UI state for catalog grids (Watch items, Read
 * works). Simple and deterministic: the screen triggers [loadMore] when the
 * last visible grid item is near the end; the server cursor drives the rest.
 */
data class PagedUiState<T>(
    val loading: Boolean = true,
    val loadingMore: Boolean = false,
    val items: List<T> = emptyList(),
    val nextCursor: String? = null,
    val error: String? = null,
    val endReached: Boolean = false,
) {
    val isEmpty: Boolean get() = !loading && error == null && items.isEmpty()
    val canLoadMore: Boolean get() = nextCursor != null && !loadingMore && !loading
}

/** Simple one-shot screen state for detail/home screens. */
data class LoadUiState<T>(
    val loading: Boolean = true,
    val data: T? = null,
    val error: String? = null,
) {
    val ready: Boolean get() = !loading && error == null && data != null
}
