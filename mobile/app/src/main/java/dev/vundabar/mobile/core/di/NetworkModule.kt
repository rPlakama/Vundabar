package dev.vundabar.mobile.core.di

import dagger.Module
import dagger.Provides
import dagger.hilt.InstallIn
import dagger.hilt.components.SingletonComponent
import dev.vundabar.mobile.BuildConfig
import dev.vundabar.mobile.core.auth.ServerCredentialsStore
import dev.vundabar.mobile.core.network.ApiExceptionCallAdapterFactory
import dev.vundabar.mobile.core.network.AuthInterceptor
import dev.vundabar.mobile.core.network.BaseUrlInterceptor
import dev.vundabar.mobile.core.network.VundabarApi
import dev.vundabar.mobile.core.network.dto.VundabarJson
import javax.inject.Singleton
import kotlinx.serialization.json.Json
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.logging.HttpLoggingInterceptor
import retrofit2.Retrofit
import retrofit2.converter.kotlinx.serialization.asConverterFactory
import java.util.concurrent.TimeUnit

/**
 * Hilt network graph: one OkHttp client (shared connection pool, auth and
 * cookie capture) + Retrofit with kotlinx.serialization. The placeholder
 * Retrofit base URL is rewritten per-request by [BaseUrlInterceptor], so a
 * runtime server-origin change never requires rebuilding the graph.
 */
@Module
@InstallIn(SingletonComponent::class)
object NetworkModule {
    @Provides
    @Singleton
    fun provideJson(): Json = VundabarJson

    @Provides
    @Singleton
    fun provideOkHttpClient(credentials: ServerCredentialsStore): OkHttpClient {
        val logging = HttpLoggingInterceptor().apply {
            // BASIC logs method/URL/status only — never headers or bodies, so
            // session cookies, CSRF tokens and API keys never reach logcat.
            level = if (BuildConfig.DEBUG) HttpLoggingInterceptor.Level.BASIC else HttpLoggingInterceptor.Level.NONE
        }
        return OkHttpClient.Builder()
            .connectTimeout(10, TimeUnit.SECONDS)
            .readTimeout(45, TimeUnit.SECONDS)
            .writeTimeout(30, TimeUnit.SECONDS)
            .retryOnConnectionFailure(true)
            .addInterceptor(BaseUrlInterceptor(credentials))
            .addInterceptor(AuthInterceptor(credentials))
            .addInterceptor(logging)
            .build()
    }

    @Provides
    @Singleton
    fun provideRetrofit(client: OkHttpClient, json: Json): Retrofit = Retrofit.Builder()
        .baseUrl(PLACEHOLDER_BASE_URL)
        .client(client)
        .addCallAdapterFactory(ApiExceptionCallAdapterFactory())
        .addConverterFactory(json.asConverterFactory("application/json".toMediaType()))
        .build()

    @Provides
    @Singleton
    fun provideApi(retrofit: Retrofit): VundabarApi = retrofit.create(VundabarApi::class.java)

    /** Never resolved: [BaseUrlInterceptor] rewrites it to the configured server. */
    private const val PLACEHOLDER_BASE_URL = "http://vundabar.invalid/"
}
