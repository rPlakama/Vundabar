package dev.vundabar.mobile

import android.app.Application
import dagger.hilt.android.HiltAndroidApp
import dev.vundabar.mobile.core.image.ImagePipeline
import javax.inject.Inject

/**
 * Application entry point: Hilt DI root + Coil 3 image pipeline + app-lifetime
 * connectivity/event wiring is started from the shell once credentials exist.
 */
@HiltAndroidApp
class VundabarApp : Application() {
    @Inject
    lateinit var imagePipeline: ImagePipeline

    override fun onCreate() {
        super.onCreate()
        imagePipeline.install(this)
    }
}
