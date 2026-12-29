package dev.vundabar.mobile.feature.reader

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.ui.Modifier
import androidx.hilt.navigation.compose.hiltViewModel
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.vundabar.mobile.feature.reader.manga.MangaReaderScreen
import dev.vundabar.mobile.feature.reader.novel.NovelReaderScreen
import dev.vundabar.mobile.ui.components.ErrorState
import dev.vundabar.mobile.ui.components.LoadingState
import dev.vundabar.mobile.ui.components.PageHeading

/**
 * Route-backed immersive reader host (`/read/open/:workId`):
 * loads the work/manifest/chapters, then hosts either the fixed-page manga
 * viewer or the reflowable novel reader. Multi-volume chaining navigates to the
 * neighbor work (previous work opens at its END; next work opens at its START).
 */
@Composable
fun ReaderHostScreen(
    onBack: () -> Unit,
    onNavigateNeighbor: (workId: Long, atEnd: Boolean) -> Unit,
    viewModel: ReaderViewModel = hiltViewModel(),
) {
    val handleBack: () -> Unit = {
        viewModel.flushProgress()
        onBack()
    }
    BackHandler(onBack = handleBack)
    val state by viewModel.state.collectAsStateWithLifecycle()
    val lifecycleOwner = LocalLifecycleOwner.current

    DisposableEffect(lifecycleOwner, viewModel) {
        val observer = LifecycleEventObserver { _, event ->
            if (event == Lifecycle.Event.ON_PAUSE || event == Lifecycle.Event.ON_STOP) {
                viewModel.flushProgress()
            }
        }
        lifecycleOwner.lifecycle.addObserver(observer)
        onDispose { lifecycleOwner.lifecycle.removeObserver(observer) }
    }

    LaunchedEffect(state.navigateTarget) {
        val target = state.navigateTarget
        if (target != null) {
            viewModel.consumeNavigateTarget()
            viewModel.flushProgress()
            onNavigateNeighbor(target.workId, target.atEnd)
        }
    }

    when {
        state.loading -> Surface(modifier = Modifier.fillMaxSize(), color = MaterialTheme.colorScheme.background) {
            Column(modifier = Modifier.fillMaxSize().statusBarsPadding()) {
                PageHeading(title = "Opening…", onBack = handleBack)
                LoadingState("Opening reader…")
            }
        }
        state.error != null -> Surface(modifier = Modifier.fillMaxSize(), color = MaterialTheme.colorScheme.background) {
            Column(modifier = Modifier.fillMaxSize().statusBarsPadding()) {
                PageHeading(title = "Reader", onBack = handleBack)
                ErrorState(
                    title = "Couldn't open this work",
                    message = state.error.orEmpty(),
                    onRetry = viewModel::load,
                )
            }
        }
        state.isFixedPage -> MangaReaderScreen(
            state = state,
            onBack = handleBack,
            onPageChanged = viewModel::reportFixedPage,
            onPrevEdge = viewModel::onPrevEdge,
            onNextEdge = viewModel::onNextEdge,
            onRetry = viewModel::load,
        )
        else -> NovelReaderScreen(
            state = state,
            onBack = handleBack,
            onPageChanged = { page, pages -> viewModel.reportNovelPage(page, pages) },
            onScrollBlock = { blockIdx -> viewModel.reportNovelScroll(blockIdx, state.blocks.size) },
            onPrevEdge = viewModel::onPrevEdge,
            onNextEdge = viewModel::onNextEdge,
            onAddBookmark = { anchor, pageIdx, pages -> viewModel.addBookmark(anchor, pageIdx, pages) },
            onDeleteBookmark = viewModel::deleteBookmark,
            onJumpBookmark = viewModel::jumpToBookmark,
            onToggleTranslation = viewModel::toggleTranslation,
            onSelectChapter = { chapterIdx -> viewModel.openChapter(chapterIdx) },
            onRetry = viewModel::retryChapter,
        )
    }
}
