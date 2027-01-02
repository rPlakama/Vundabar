package dev.vundabar.mobile.feature.watch.player

import android.graphics.Canvas
import android.graphics.Rect
import android.view.Surface
import android.view.SurfaceHolder

/**
 * Recording [WatchPlayerActions] fake used by the Watch Media3 adapter tests.
 * Events are appended in call order so command routing and media-key mapping
 * can be asserted without touching the ViewModel, JNI bridge or a real player.
 */
internal class RecordingWatchActions {
    val events: MutableList<String> = mutableListOf()
    val surfaceEvents: MutableList<Surface?> = mutableListOf()

    val actions: WatchPlayerActions = WatchPlayerActions(
        onPlay = { events += "play" },
        onPause = { events += "pause" },
        onTogglePlay = { events += "toggle" },
        onSeekTo = { events += "seek:$it" },
        onStepSeek = { events += "step:$it" },
        onSkipPrevious = { events += "prev" },
        onSkipNext = { events += "next" },
        onSetPlaybackSpeed = { events += "speed:$it" },
        onStop = { events += "stop" },
        onRelease = { events += "release" },
        onSurfaceChanged = { surface ->
            events += if (surface == null) "surface:null" else "surface:set"
            surfaceEvents += surface
        },
    )
}

/**
 * Stub `Surface` instance for JVM tests. Under `unitTests.isReturnDefaultValues`
 * the Android constructors are no-ops, which is enough to assert identity
 * plumbing through [WatchVideoOutputController] (it never touches native state).
 */
internal fun stubSurface(): Surface = Surface(android.graphics.SurfaceTexture(0))

/** Minimal [SurfaceHolder] fake that records callback registration/removal. */
internal class FakeSurfaceHolder(
    surface: Surface? = null,
) : SurfaceHolder {
    var currentSurface: Surface? = surface
    val callbacks: MutableList<SurfaceHolder.Callback> = mutableListOf()
    val removedCallbacks: MutableList<SurfaceHolder.Callback> = mutableListOf()

    override fun addCallback(callback: SurfaceHolder.Callback) {
        callbacks += callback
    }

    override fun removeCallback(callback: SurfaceHolder.Callback) {
        callbacks -= callback
        removedCallbacks += callback
    }

    override fun getSurface(): Surface? = currentSurface

    override fun getSurfaceFrame(): Rect = Rect()

    override fun isCreating(): Boolean = false

    override fun lockCanvas(): Canvas? = null

    override fun lockCanvas(dirty: Rect?): Canvas? = null

    override fun setFixedSize(width: Int, height: Int) = Unit

    override fun setFormat(format: Int) = Unit

    override fun setKeepScreenOn(keepScreenOn: Boolean) = Unit

    override fun setSizeFromLayout() = Unit

    override fun setType(type: Int) = Unit

    override fun unlockCanvasAndPost(canvas: Canvas?) = Unit
}
