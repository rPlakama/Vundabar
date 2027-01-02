plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.kotlin.compose)
    alias(libs.plugins.kotlin.serialization)
    alias(libs.plugins.hilt)
    alias(libs.plugins.ksp)
}

// ---------------------------------------------------------------------------
// Release signing
// ---------------------------------------------------------------------------
// Release APKs are signed with an operator-supplied keystore; no key material
// or password ever lives in the repository. Configure:
//
//   VUNDABAR_RELEASE_STORE_FILE      path to the keystore (.jks/.keystore)
//   VUNDABAR_RELEASE_STORE_PASSWORD  keystore password
//   VUNDABAR_RELEASE_KEY_ALIAS       signing key alias
//   VUNDABAR_RELEASE_KEY_PASSWORD    key password (defaults to the store password)
//
// When the variables are unset, `assembleRelease` produces an UNSIGNED APK
// (`app-release-unsigned.apk`). Debug signing stays exclusive to the `debug`
// build type. The Nix release package is built unsigned so signing material
// never enters the world-readable store; `nix run .#publish-mobile-release`
// signs the unsigned artifact with the same environment contract.
fun releaseEnv(name: String): String? = System.getenv(name)?.trim()?.takeIf { it.isNotEmpty() }

val releaseStoreFile: String? = releaseEnv("VUNDABAR_RELEASE_STORE_FILE")
val releaseStorePassword: String? = releaseEnv("VUNDABAR_RELEASE_STORE_PASSWORD")
val releaseKeyAlias: String? = releaseEnv("VUNDABAR_RELEASE_KEY_ALIAS")
val releaseKeyPassword: String? = releaseEnv("VUNDABAR_RELEASE_KEY_PASSWORD") ?: releaseStorePassword
val releaseSigningReady: Boolean =
    releaseStoreFile != null && releaseStorePassword != null && releaseKeyAlias != null

if (releaseStoreFile != null && !releaseSigningReady) {
    throw GradleException(
        "Incomplete release signing config: VUNDABAR_RELEASE_STORE_FILE is set but " +
            "VUNDABAR_RELEASE_STORE_PASSWORD and/or VUNDABAR_RELEASE_KEY_ALIAS is missing.",
    )
}

android {
    namespace = "dev.vundabar.mobile"
    compileSdk = 37

    defaultConfig {
        applicationId = "dev.vundabar.mobile"
        minSdk = 26
        targetSdk = 36
        versionCode = 23
        versionName = "0.2.3"

        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
        vectorDrawables.useSupportLibrary = true
    }

    signingConfigs {
        val storePath = releaseStoreFile
        val storePass = releaseStorePassword
        val keyAliasName = releaseKeyAlias
        if (storePath != null && storePass != null && keyAliasName != null) {
            val keystore = file(storePath)
            if (!keystore.isFile) {
                throw GradleException("VUNDABAR_RELEASE_STORE_FILE does not point to a file: $storePath")
            }
            create("release") {
                storeFile = keystore
                storePassword = storePass
                keyAlias = keyAliasName
                keyPassword = releaseKeyPassword
            }
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            isCrunchPngs = true
            // Signed only via the operator keystore env vars above; with no
            // keystore configured the release artifact stays unsigned.
            signingConfig = signingConfigs.findByName("release")
            proguardFiles(
                getDefaultProguardFile("proguard-android-optimize.txt"),
                "proguard-rules.pro",
            )
        }
        debug {
            applicationIdSuffix = ".debug"
            versionNameSuffix = "-debug"
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    buildFeatures {
        compose = true
        buildConfig = true
    }

    packaging {
        resources {
            excludes += "/META-INF/{AL2.0,LGPL2.1}"
        }
    }

    testOptions {
        unitTests.isReturnDefaultValues = true
    }

    sourceSets {
        getByName("main") {
            val jniLibsDir = System.getenv("VUNDABAR_JNI_LIBS")
            if (!jniLibsDir.isNullOrBlank()) {
                jniLibs.srcDir(jniLibsDir)
            }
        }
    }

    lint {
        // Workaround for an AGP 9.5.3 / lint 32.5.3 FIR crash inside
        // androidx.annotation.experimental.lint.ExperimentalDetector while
        // analyzing @OptIn-annotated code. The Kotlin compiler still enforces
        // opt-in usage via the -opt-in compiler args below.
        disable += setOf("UnsafeOptInUsageError", "UnsafeOptInUsageWarning")
    }
}

kotlin {
    compilerOptions {
        jvmTarget.set(org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17)
        freeCompilerArgs.addAll(
            "-opt-in=androidx.compose.material3.ExperimentalMaterial3Api",
            "-opt-in=androidx.compose.material3.ExperimentalMaterial3ExpressiveApi",
            "-opt-in=androidx.compose.foundation.ExperimentalFoundationApi",
            "-opt-in=androidx.compose.foundation.layout.ExperimentalLayoutApi",
            "-opt-in=kotlinx.coroutines.FlowPreview",
            "-opt-in=kotlinx.coroutines.ExperimentalCoroutinesApi",
        )
    }
}

composeCompiler {
    stabilityConfigurationFiles.add(
        rootProject.layout.projectDirectory.file("compose-stability.conf"),
    )
}

configurations.all {
    resolutionStrategy {
        force("org.jetbrains.kotlin:kotlin-metadata-jvm:2.4.21")
    }
}

dependencies {
    implementation(libs.androidx.core.ktx)
    implementation(libs.kotlinx.collections.immutable)
    implementation(libs.androidx.activity.compose)
    // Hilt 2.59.2 declares fragment 1.5.1; bump to the verified cached 1.5.4.
    implementation(libs.androidx.fragment)
    // fragment 1.5.4 requests viewpager 1.0.0; bump to the verified cached 1.1.0.
    implementation(libs.androidx.viewpager)
    // Coil 3.2.0 requests appcompat-resources 1.7.0; bump to the verified cached 1.7.1.
    implementation(libs.androidx.appcompat.resources)
    implementation(libs.androidx.lifecycle.runtime.ktx)
    implementation(libs.androidx.lifecycle.runtime.compose)
    implementation(libs.androidx.lifecycle.viewmodel.compose)

    implementation(platform(libs.androidx.compose.bom))
    implementation(libs.androidx.compose.ui)
    implementation(libs.androidx.compose.ui.graphics)
    implementation(libs.androidx.compose.foundation)
    implementation(libs.androidx.compose.animation)
    implementation(libs.androidx.compose.material.icons.extended)
    implementation(libs.androidx.compose.material3)

    implementation(libs.androidx.navigation.compose)

    implementation(libs.hilt.android)
    ksp(libs.hilt.compiler)
    ksp("org.jetbrains.kotlin:kotlin-metadata-jvm:2.4.21")
    annotationProcessor("org.jetbrains.kotlin:kotlin-metadata-jvm:2.4.21")
    implementation(libs.androidx.hilt.navigation.compose)

    implementation(libs.kotlinx.coroutines.core)
    implementation(libs.kotlinx.coroutines.android)
    implementation(libs.kotlinx.serialization.json)

    implementation(libs.okhttp)
    implementation(libs.okhttp.logging)
    implementation(libs.retrofit)
    implementation(libs.retrofit.kotlinx.serialization)

    implementation(libs.coil.compose)
    implementation(libs.coil.core)
    implementation(libs.coil.network.okhttp)

    implementation(libs.material.kolor)
    implementation(libs.jsoup)

    implementation(libs.media3.exoplayer)
    implementation(libs.media3.exoplayer.hls)
    implementation(libs.media3.session)
    implementation(libs.media3.ui)

    implementation(libs.androidx.camera.core)
    implementation(libs.androidx.camera.camera2)
    implementation(libs.androidx.camera.lifecycle)
    implementation(libs.androidx.camera.view)
    implementation(libs.zxing.core)

    testImplementation(libs.junit)
}
