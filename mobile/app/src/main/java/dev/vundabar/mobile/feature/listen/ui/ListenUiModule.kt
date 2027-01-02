package dev.vundabar.mobile.feature.listen.ui

import dagger.Module
import dagger.Provides
import dagger.hilt.InstallIn
import dagger.hilt.components.SingletonComponent
import dev.vundabar.mobile.core.network.VundabarApi
import javax.inject.Singleton

/** Hilt bindings for the Listen UI layer (progress write-back sink). */
@Module
@InstallIn(SingletonComponent::class)
object ListenUiModule {
    @Provides
    @Singleton
    fun provideListenProgressSink(api: VundabarApi): ListenProgressSink =
        ListenProgressSink { trackId, body -> api.listenProgress(trackId, body) }
}
