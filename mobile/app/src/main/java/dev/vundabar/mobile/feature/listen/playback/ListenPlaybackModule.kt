package dev.vundabar.mobile.feature.listen.playback

import android.content.Context
import dagger.Module
import dagger.Provides
import dagger.hilt.InstallIn
import dagger.hilt.android.qualifiers.ApplicationContext
import dagger.hilt.components.SingletonComponent
import dev.vundabar.mobile.core.auth.ServerCredentialsStore
import java.util.concurrent.Executors
import javax.inject.Qualifier
import javax.inject.Singleton
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.asCoroutineDispatcher

/** Marks the serial dispatcher that runs Listen playback commands and snapshot polling. */
@Qualifier
@Retention(AnnotationRetention.RUNTIME)
annotation class ListenPlaybackDispatcher

/**
 * Hilt graph for Listen native playback: the native engine adapter, credential
 * source, foreground-service launcher and the single-thread playback
 * dispatcher (keeps JNI commands and snapshot polling strictly ordered and off
 * the main thread).
 */
@Module
@InstallIn(SingletonComponent::class)
object ListenPlaybackModule {
    @Provides
    @Singleton
    fun provideEngine(): ListenPlaybackEngine = NativeListenPlaybackEngine

    @Provides
    @Singleton
    fun provideCredentialsSource(store: ServerCredentialsStore): ListenCredentialsSource =
        ListenCredentialsSource { store.current() }

    @Provides
    @Singleton
    fun provideServiceLauncher(@ApplicationContext context: Context): ListenPlaybackServiceLauncher =
        AndroidListenPlaybackServiceLauncher(context)

    @Provides
    @Singleton
    @ListenPlaybackDispatcher
    fun provideDispatcher(): CoroutineDispatcher =
        Executors.newSingleThreadExecutor { runnable ->
            Thread(runnable, "listen-playback").apply { isDaemon = true }
        }.asCoroutineDispatcher()
}
